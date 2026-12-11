#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;

    use animus_protocol::{ContextMeter, DaemonStreamEvent, RolloverReason};
    use chrono::{DateTime, Utc};
    use tempfile::tempdir;

    use super::super::{
        perform_context_rollover, HumanJournal, JournalAuthor, JournalEntryKind, WorkingContext,
        MAX_WORKING_CONTEXT_BYTES,
    };
    use crate::error::CoreError;

    fn sample_context(session_id: &str) -> WorkingContext {
        let ts = DateTime::parse_from_rfc3339("2026-01-15T12:00:00Z")
            .expect("parse timestamp")
            .with_timezone(&Utc);
        WorkingContext {
            session_id: session_id.to_string(),
            goal: "Verify symlink and bounded read guards".to_string(),
            verified_facts: vec!["bounded reader active".to_string()],
            active_decisions: vec!["reject symlinks".to_string()],
            open_questions: Vec::new(),
            next_steps: vec!["run regression tests".to_string()],
            active_artifacts: Vec::new(),
            updated_at: ts,
        }
    }

    fn assert_invalid_data(err: CoreError, needle: &str) {
        match err {
            CoreError::Io(io_err) => {
                assert_eq!(io_err.kind(), ErrorKind::InvalidData);
                assert!(
                    io_err.to_string().contains(needle),
                    "expected '{needle}' in '{io_err}'"
                );
            }
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }
    }

    #[test]
    fn read_raw_returns_none_when_working_context_missing() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();
        assert_eq!(WorkingContext::read_raw(&workspace).unwrap(), None);
    }

    #[test]
    fn save_and_read_raw_roundtrip_succeeds() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();

        let ctx = sample_context("sess-hardening");
        let saved_path = ctx.save_to_workspace(&workspace).unwrap();
        assert_eq!(saved_path, WorkingContext::file_path(&workspace));

        let raw = WorkingContext::read_raw(&workspace)
            .unwrap()
            .expect("saved working context must be readable");
        assert_eq!(raw, ctx.render_markdown());
    }

    #[test]
    fn read_raw_enforces_size_limit_utf8_and_regular_file() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let animus_dir = workspace.join(".animus");
        fs::create_dir_all(&animus_dir).unwrap();

        let path = WorkingContext::file_path(&workspace);
        fs::write(&path, "").unwrap();
        assert_eq!(
            WorkingContext::read_raw(&workspace).unwrap(),
            Some(String::new())
        );

        let exact = "a".repeat(MAX_WORKING_CONTEXT_BYTES as usize);
        fs::write(&path, &exact).unwrap();
        let exact_read = WorkingContext::read_raw(&workspace).unwrap().unwrap();
        assert_eq!(exact_read.len() as u64, MAX_WORKING_CONTEXT_BYTES);

        let oversized = "b".repeat(MAX_WORKING_CONTEXT_BYTES as usize + 1);
        fs::write(&path, &oversized).unwrap();
        assert_invalid_data(
            WorkingContext::read_raw(&workspace).unwrap_err(),
            "exceeds maximum size",
        );

        fs::write(&path, [0xff_u8, 0xfe, 0xfd]).unwrap();
        assert_invalid_data(
            WorkingContext::read_raw(&workspace).unwrap_err(),
            "not valid UTF-8",
        );

        fs::remove_file(&path).unwrap();
        fs::create_dir_all(&path).unwrap();
        assert_invalid_data(
            WorkingContext::read_raw(&workspace).unwrap_err(),
            "non-regular",
        );
    }

    #[test]
    fn render_markdown_trims_whitespace_and_formats_sections_deterministically() {
        let ts = DateTime::parse_from_rfc3339("2026-01-15T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let ctx = WorkingContext {
            session_id: "sess-det".to_string(),
            goal: "  Keep output deterministic \n ".to_string(),
            verified_facts: vec!["  fact one  ".to_string(), "\tfact two\n".to_string()],
            active_decisions: Vec::new(),
            open_questions: vec!["  why?  ".to_string()],
            next_steps: Vec::new(),
            active_artifacts: vec!["  artifact.rs  ".to_string()],
            updated_at: ts,
        };
        let rendered = ctx.render_markdown();
        assert!(rendered.contains("## Goal\nKeep output deterministic\n\n"));
        assert!(rendered.contains("## Verified Facts\n- fact one\n- fact two\n\n"));
        assert!(rendered.contains("## Active Decisions\n- (none)\n\n"));
        assert_eq!(rendered, ctx.render_markdown());
    }

    #[test]
    fn perform_context_rollover_writes_context_appends_unique_journal_and_matches_stream_event() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();
        let journal = HumanJournal::new(tmp.path().join("journal.jsonl"));
        let meter = |sid: &str| ContextMeter {
            session_id: sid.to_string(),
            turn: 1,
            input_tokens: 1000,
            output_tokens: 200,
            cache_read_tokens: 500,
            context_window_tokens: 1_000_000,
            rollover_recommended: false,
        };

        let h1 = perform_context_rollover(
            &workspace,
            &journal,
            sample_context("sess-old"),
            "sess-new",
            RolloverReason::FallbackTokenThreshold,
            meter("sess-old"),
        )
        .unwrap();
        let _h2 = perform_context_rollover(
            &workspace,
            &journal,
            sample_context("sess-new"),
            "sess-next",
            RolloverReason::FallbackTokenThreshold,
            meter("sess-new"),
        )
        .unwrap();

        assert_eq!(h1.old_session_id, "sess-old");
        assert_eq!(h1.new_session_id, "sess-new");
        assert_eq!(
            h1.working_context_path,
            WorkingContext::file_path(&workspace)
        );
        let persisted = WorkingContext::read_raw(&workspace).unwrap().unwrap();
        assert!(persisted.contains("- **Session**: `sess-next`"));

        let entries = journal.read_all().unwrap();
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].entry_id, entries[1].entry_id);
        assert_eq!(entries[0].session_id, "sess-old");
        assert_eq!(entries[0].author, JournalAuthor::System);
        assert_eq!(entries[0].kind, JournalEntryKind::Rollover);

        match h1.to_stream_event() {
            DaemonStreamEvent::SessionRollover {
                old_session_id,
                new_session_id,
                handoff_summary,
            } => {
                assert_eq!(old_session_id, "sess-old");
                assert_eq!(new_session_id, "sess-new");
                assert_eq!(handoff_summary, h1.handoff_markdown);
            }
            other => panic!("unexpected stream event: {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn read_raw_save_and_rollover_reject_symlinks() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let animus_dir = workspace.join(".animus");
        let outside_file = tmp.path().join("outside.md");
        fs::create_dir_all(&animus_dir).unwrap();
        fs::write(&outside_file, "outside-secret").unwrap();

        let link_path = WorkingContext::file_path(&workspace);
        symlink(&outside_file, &link_path).unwrap();
        assert_invalid_data(
            WorkingContext::read_raw(&workspace).unwrap_err(),
            "non-regular",
        );
        assert_invalid_data(
            sample_context("s")
                .save_to_workspace(&workspace)
                .unwrap_err(),
            "symlink",
        );
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "outside-secret");

        let ws2 = tmp.path().join("ws2");
        let outside_dir = tmp.path().join("outside-animus");
        fs::create_dir_all(&ws2).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("working_context.md"), "outside-context").unwrap();
        symlink(&outside_dir, ws2.join(".animus")).unwrap();

        assert_invalid_data(WorkingContext::read_raw(&ws2).unwrap_err(), "symlink");
        assert_invalid_data(
            sample_context("s").save_to_workspace(&ws2).unwrap_err(),
            "symlink",
        );
        let journal = HumanJournal::new(tmp.path().join("journal2.jsonl"));
        assert_invalid_data(
            perform_context_rollover(
                &ws2,
                &journal,
                sample_context("s1"),
                "s2",
                RolloverReason::FallbackTokenThreshold,
                ContextMeter {
                    session_id: "s1".to_string(),
                    turn: 1,
                    input_tokens: 1000,
                    output_tokens: 200,
                    cache_read_tokens: 500,
                    context_window_tokens: 1_000_000,
                    rollover_recommended: false,
                },
            )
            .unwrap_err(),
            "symlink",
        );
        assert_eq!(
            fs::read_to_string(outside_dir.join("working_context.md")).unwrap(),
            "outside-context"
        );
    }
}
