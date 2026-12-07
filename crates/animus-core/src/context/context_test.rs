#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use animus_protocol::{ContextMeter, UiArtifactKind, UiArtifactRef};
    use chrono::Utc;
    use tempfile::tempdir;

    use crate::context::{
        perform_context_rollover, read_skill_section, scan_trusted_skills,
        spill_and_truncate_output, truncate_middle, ContextMeterTracker, DirectoryTrustGate,
        JournalAuthor, JournalEntry, JournalEntryKind, OutOfBandTraceStore, RolloverReason,
        TraceRequestRecord, WorkingContext, MAX_SKILL_FILE_BYTES,
    };
    use crate::error::CoreError;
    use crate::fs_util::{read_permissions_mode, verify_private_file_mode};

    #[test]
    fn out_of_band_trace_enforces_workspace_isolation_and_dedups_blobs() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("workspace");
        let traces = tmp.path().join("profile-traces");
        fs::create_dir_all(&workspace).unwrap();

        let bad = OutOfBandTraceStore::open_isolated(workspace.join("trace"), Some(&workspace));
        assert!(matches!(bad, Err(CoreError::ProfileInRepo { .. })));

        let store = OutOfBandTraceStore::open_isolated(&traces, Some(&workspace)).unwrap();
        let h1 = store
            .put_blob("sess-1", "text/plain", "hello world")
            .unwrap();
        let h2 = store
            .put_blob("sess-1", "text/plain", "hello world")
            .unwrap();
        assert_eq!(h1, h2);
        assert_eq!(store.read_blobs("sess-1").unwrap().len(), 1);
        assert_eq!(
            store.get_blob("sess-1", &h1).unwrap().unwrap().content,
            "hello world"
        );

        let meter = ContextMeter {
            session_id: "sess-1".to_string(),
            turn: 3,
            input_tokens: 40_000,
            output_tokens: 1_200,
            cache_read_tokens: 34_000,
            context_window_tokens: 1_000_000,
            rollover_recommended: false,
        };
        store
            .append_request(
                "sess-1",
                &TraceRequestRecord {
                    seq: 1,
                    turn: 3,
                    kind: "turn".to_string(),
                    prompt_blob_sha256: Some(h1),
                    response_blob_sha256: None,
                    ui_artifacts: vec![UiArtifactRef {
                        ui_artifact_id: "ui-1".to_string(),
                        summary: "Status KPI card".to_string(),
                        kind: Some(UiArtifactKind::CardSchema),
                        content_sha256: None,
                    }],
                    meter: Some(meter),
                    timestamp: Utc::now(),
                },
            )
            .unwrap();

        let summary = store.inspect_session("sess-1").unwrap();
        assert_eq!(summary.unique_blobs, 1);
        assert_eq!(summary.total_requests, 1);
        assert!(summary.latest_meter.is_some());
    }

    #[test]
    fn context_rollover_writes_working_context_without_pruning_human_journal() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let traces = tmp.path().join("traces");
        fs::create_dir_all(&workspace).unwrap();

        let store = OutOfBandTraceStore::open_isolated(&traces, Some(&workspace)).unwrap();
        let journal = store.journal_for("sess-old").unwrap();

        journal
            .append(&JournalEntry {
                entry_id: "jr-1".to_string(),
                session_id: "sess-old".to_string(),
                turn: 1,
                author: JournalAuthor::Human,
                kind: JournalEntryKind::Message,
                summary: "Implement FreeHand four-track context engine".to_string(),
                artifact_refs: Vec::new(),
                timestamp: Utc::now(),
            })
            .unwrap();

        let mut tracker = ContextMeterTracker::new("sess-old", 1_000_000, Some(500_000));
        let meter = tracker.record_turn(520_000, 3_500, 400_000);
        assert!(meter.rollover_recommended);
        assert_eq!(
            meter.format_meter_line(),
            "[animus-meter] turn=1 in=520000 out=3500 cache_hit=77% ctx=52% rollover=true"
        );

        let handoff = perform_context_rollover(
            &workspace,
            &journal,
            WorkingContext {
                session_id: "sess-old".to_string(),
                goal: "Finish core engine".to_string(),
                verified_facts: vec!["CAS store passes tests".to_string()],
                active_decisions: vec!["Keep always-on <= 3 KB".to_string()],
                open_questions: Vec::new(),
                next_steps: vec!["Implement DAG scheduler".to_string()],
                active_artifacts: vec![".animus/outputs/t1_c1.log".to_string()],
                updated_at: Utc::now(),
            },
            "sess-new",
            RolloverReason::FallbackTokenThreshold,
            meter,
        )
        .unwrap();

        assert!(handoff.working_context_path.exists());
        assert!(handoff.handoff_markdown.contains("sess-old -> sess-new"));
        let entries = journal.read_all().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].entry_id, "jr-1");
        assert_eq!(entries[1].kind, JournalEntryKind::Rollover);
    }

    #[test]
    fn trust_gate_progressive_skills_and_utf8_safe_spill_truncate() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let skills_dir = workspace.join("skills/rust-guide");
        fs::create_dir_all(&skills_dir).unwrap();
        let skill_file = skills_dir.join("SKILL.md");
        fs::write(
            &skill_file,
            "---\nname: rust-perf\ndescription: Latency tuning playbook\ntriggers: [latency, perf]\ntags:\n  - rust\n  - core\n---\n\n## Overview\nAlways benchmark first.\n\n## Allocation\nPrefer slices over cloning.\n",
        )
        .unwrap();

        let mut gate = DirectoryTrustGate::load(tmp.path().join("trusted_dirs.json")).unwrap();
        assert!(matches!(
            scan_trusted_skills(workspace.join("skills"), &gate),
            Err(CoreError::UntrustedDirectory { .. })
        ));

        gate.trust(&workspace).unwrap();
        let skills = scan_trusted_skills(workspace.join("skills"), &gate).unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "rust-perf");
        assert_eq!(skills[0].triggers, vec!["latency", "perf"]);
        assert_eq!(skills[0].tags, vec!["rust", "core"]);
        assert!(skills[0]
            .format_index_line()
            .contains("rust-perf: Latency tuning playbook"));

        let section = read_skill_section(&skill_file, "Allocation")
            .unwrap()
            .expect("section");
        assert!(section.contains("Prefer slices"));
        assert!(!section.contains("Always benchmark first"));

        let raw = format!("前缀开始-{}结束后缀", "数据片段".repeat(200));
        let spilled = spill_and_truncate_output(&workspace, 4, 2, &raw, 80).unwrap();
        assert!(spilled.truncated);
        assert!(spilled.artifact_path.exists());
        assert_eq!(fs::read_to_string(&spilled.artifact_path).unwrap(), raw);
        assert!(spilled.display_text.contains("前缀开始"));
        assert!(spilled.display_text.contains("结束后缀"));
        assert!(spilled.display_text.contains(".animus/outputs/t4_c2.log"));
    }

    #[test]
    fn meter_protects_short_tasks_and_flags_sustained_kv_cache_collapse() {
        let mut tracker = ContextMeterTracker::new("sess-short", 1_000_000, Some(500_000));
        for _ in 0..14 {
            let m = tracker.record_turn(100_000, 500, 10_000);
            assert!(
                !m.rollover_recommended,
                "short task turn {} should not trigger cache-collapse rollover",
                m.turn
            );
        }
        let m15 = tracker.record_turn(100_000, 500, 10_000);
        assert_eq!(m15.turn, 15);
        assert!(m15.rollover_recommended);
    }

    #[test]
    fn spill_and_truncate_output_enforces_private_permissions() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();

        let spilled =
            spill_and_truncate_output(&workspace, 2, 7, "sensitive tool output", 100).unwrap();
        verify_private_file_mode(&spilled.artifact_path).expect("spilled artifact must be 0600");

        #[cfg(unix)]
        {
            assert_eq!(
                read_permissions_mode(&spilled.artifact_path).unwrap(),
                Some(0o600)
            );
            assert_eq!(
                read_permissions_mode(&workspace.join(".animus")).unwrap(),
                Some(0o700)
            );
            assert_eq!(
                read_permissions_mode(&workspace.join(".animus/outputs")).unwrap(),
                Some(0o700)
            );
        }
    }

    #[test]
    fn max_chars_zero_truncates_non_empty_and_preserves_utf8_boundaries() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();

        let payload = "secret-token-value";
        let payload_chars = payload.chars().count();

        let (truncated_text, omitted) =
            truncate_middle(payload, 0, Some(".animus/outputs/t1_c1.log"));
        assert_eq!(omitted, payload_chars);
        assert!(!truncated_text.contains(payload));
        assert!(truncated_text.contains(&format!("truncated {payload_chars} chars")));
        assert!(truncated_text.contains(".animus/outputs/t1_c1.log"));

        let spilled = spill_and_truncate_output(&workspace, 1, 1, payload, 0).unwrap();
        assert!(spilled.truncated);
        assert_eq!(spilled.total_chars, payload_chars);
        assert_eq!(spilled.omitted_chars, payload_chars);
        assert!(!spilled.display_text.contains(payload));
        assert_eq!(fs::read_to_string(&spilled.artifact_path).unwrap(), payload);

        let (empty_text, empty_omitted) = truncate_middle("", 0, None);
        assert_eq!(empty_text, "");
        assert_eq!(empty_omitted, 0);

        let empty_spilled = spill_and_truncate_output(&workspace, 1, 2, "", 0).unwrap();
        assert!(!empty_spilled.truncated);
        assert_eq!(empty_spilled.total_chars, 0);
        assert_eq!(empty_spilled.omitted_chars, 0);
        assert_eq!(empty_spilled.display_text, "");

        let multibyte = "🚀🔥中文测试数据😀🎉";
        let (mb_out, mb_omitted) = truncate_middle(multibyte, 5, None);
        assert_eq!(mb_omitted, 5);
        assert!(mb_out.starts_with("🚀🔥"));
        assert!(mb_out.ends_with("据😀🎉"));

        let (mb_one, mb_one_omitted) = truncate_middle(multibyte, 1, None);
        assert_eq!(mb_one_omitted, 9);
        assert!(mb_one.ends_with("🎉"));

        let (mb_zero, mb_zero_omitted) = truncate_middle(multibyte, 0, None);
        assert_eq!(mb_zero_omitted, 10);
        assert!(!mb_zero.contains('🚀'));
        assert!(!mb_zero.contains('🎉'));
    }

    #[cfg(unix)]
    #[test]
    fn scan_trusted_skills_blocks_symlink_escape_outside_root() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let skills_root = workspace.join("skills");
        let legit_dir = skills_root.join("legit");
        let sneaky_dir = skills_root.join("sneaky");
        let outside_dir = tmp.path().join("outside");
        let outside_skill_dir = outside_dir.join("escaped-dir");

        fs::create_dir_all(&legit_dir).unwrap();
        fs::create_dir_all(&sneaky_dir).unwrap();
        fs::create_dir_all(&outside_skill_dir).unwrap();

        fs::write(
            legit_dir.join("SKILL.md"),
            "---\nname: legit-skill\ndescription: In-root skill\n---\n\n## Guide\nSafe content.\n",
        )
        .unwrap();
        fs::write(
            outside_skill_dir.join("SKILL.md"),
            "---\nname: escaped-dir-skill\ndescription: Outside directory skill\n---\n",
        )
        .unwrap();
        fs::write(
            outside_dir.join("secret-skill.md"),
            "---\nname: escaped-file-skill\ndescription: Outside file skill\n---\n",
        )
        .unwrap();

        symlink(&outside_skill_dir, skills_root.join("linked-outside-dir")).unwrap();
        symlink(
            outside_dir.join("secret-skill.md"),
            sneaky_dir.join("SKILL.md"),
        )
        .unwrap();
        symlink(
            outside_dir.join("nonexistent-target"),
            skills_root.join("broken-link"),
        )
        .unwrap();

        let mut gate = DirectoryTrustGate::load(tmp.path().join("trusted_dirs.json")).unwrap();
        gate.trust(&workspace).unwrap();

        let skills = scan_trusted_skills(&skills_root, &gate).unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "legit-skill");
    }

    #[test]
    fn skill_scanner_and_section_reader_enforce_max_file_bytes() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let skills_root = workspace.join("skills");
        let ok_dir = skills_root.join("ok");
        let huge_dir = skills_root.join("huge");
        fs::create_dir_all(&ok_dir).unwrap();
        fs::create_dir_all(&huge_dir).unwrap();

        let ok_path = ok_dir.join("SKILL.md");
        fs::write(
            &ok_path,
            "---\nname: ok-skill\ndescription: Normal sized skill\n---\n\n## Overview\nBounded.\n",
        )
        .unwrap();

        let huge_path = huge_dir.join("SKILL.md");
        let header = "---\nname: huge-skill\ndescription: Oversized skill\n---\n\n## Overview\n";
        let pad_len = (MAX_SKILL_FILE_BYTES as usize + 1).saturating_sub(header.len());
        let mut huge_content = String::with_capacity(header.len() + pad_len);
        huge_content.push_str(header);
        huge_content.push_str(&"x".repeat(pad_len));
        fs::write(&huge_path, &huge_content).unwrap();

        let mut gate = DirectoryTrustGate::load(tmp.path().join("trusted_dirs.json")).unwrap();
        gate.trust(&workspace).unwrap();

        let skills = scan_trusted_skills(&skills_root, &gate).unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "ok-skill");

        let err = read_skill_section(&huge_path, "Overview")
            .expect_err("oversized SKILL.md must be rejected");
        match err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }

        let exact_path = tmp.path().join("exact_limit_skill.md");
        let exact_pad = (MAX_SKILL_FILE_BYTES as usize).saturating_sub(header.len());
        let mut exact_content = String::with_capacity(MAX_SKILL_FILE_BYTES as usize);
        exact_content.push_str(header);
        exact_content.push_str(&"a".repeat(exact_pad));
        assert_eq!(exact_content.len() as u64, MAX_SKILL_FILE_BYTES);
        fs::write(&exact_path, &exact_content).unwrap();

        let section = read_skill_section(&exact_path, "Overview")
            .unwrap()
            .expect("exact-limit skill file must be readable");
        assert!(section.starts_with("## Overview"));
    }
}
