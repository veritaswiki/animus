#[cfg(test)]
mod tests {
    use animus_protocol::{
        Channel, ChannelSpec, DaemonStreamEvent, ProfileConfig, ToolActivityStep,
    };
    use tempfile::tempdir;

    use super::super::classify::{extract_exit_code, summarize_diff_value};
    use super::super::*;

    fn make_step(step_id: &str, category: &str) -> ToolActivityStep {
        ToolActivityStep {
            step_id: step_id.to_string(),
            category: category.to_string(),
            title: step_id.to_string(),
            target: None,
            status: "completed".to_string(),
            exit_code: None,
            diff_summary: None,
            duration_ms: 0,
        }
    }

    #[test]
    fn classifies_tool_categories_and_statuses_deterministically() {
        assert_eq!(classify_tool_category("read_file"), "read");
        assert_eq!(classify_tool_category("edit_file"), "edit");
        assert_eq!(classify_tool_category("cargo_test"), "test");
        assert_eq!(classify_tool_category("grep_search"), "search");
        assert_eq!(classify_tool_category("mesh_dispatch"), "mesh");
        assert_eq!(classify_tool_category("run_command"), "exec");

        assert_eq!(normalize_tool_status(None), "running");
        assert_eq!(normalize_tool_status(Some("in_progress")), "running");
        assert_eq!(normalize_tool_status(Some("completed")), "completed");
        assert_eq!(normalize_tool_status(Some("failed")), "failed");
        assert_eq!(
            normalize_tool_status(Some("awaiting_approval")),
            "awaiting_approval"
        );
    }

    #[test]
    fn turn_tracker_emits_thinking_and_tool_activity_group_lifecycle() {
        let tmp = tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();
        let mut rx = state.event_tx.subscribe();

        let mut tracker = TurnStreamTracker::new("sess-stream-1", 2);
        assert_eq!(tracker.turn_id(), "sess-stream-1:turn-2");

        tracker.on_thinking_chunk(
            &state,
            Some("Inspecting files".to_string()),
            "Reading daemon_api.rs ".to_string(),
        );
        tracker.on_thinking_chunk(&state, None, "and checking tests.".to_string());
        tracker.on_tool_call_started(
            &state,
            "tc-1".to_string(),
            "read_file".to_string(),
            Some("Read daemon_api.rs".to_string()),
            Some("running".to_string()),
            Some(&serde_json::json!({ "path": "crates/animus-protocol/src/daemon_api.rs" })),
        );
        tracker.on_tool_call_updated(
            &state,
            "tc-1",
            Some("completed"),
            Some(&serde_json::json!({ "exitCode": 0 })),
            Some(&serde_json::json!("+12\n-2\n")),
        );
        tracker.finish(&state);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }

        assert!(events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ThinkingDelta {
                session_id,
                turn_id,
                phase_label: Some(lbl),
                ..
            } if session_id == "sess-stream-1"
                && turn_id == "sess-stream-1:turn-2"
                && lbl == "Inspecting files"
        )));
        assert!(events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ThinkingSummary {
                summary,
                full_text_len,
                ..
            } if summary.contains("Reading daemon_api.rs") && *full_text_len > 20
        )));
        assert!(events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ToolActivityGroup {
                status,
                semantic_label,
                completed_count: 1,
                total_count: 1,
                steps,
                ..
            } if status == "completed"
                && semantic_label == "Read 1 file"
                && steps.len() == 1
                && steps[0].category == "read"
                && steps[0].exit_code == Some(0)
                && steps[0].diff_summary.as_deref() == Some("+1 -1")
        )));
    }

    #[test]
    fn turn_tracker_bounds_thinking_buffer_and_tool_steps() {
        let tmp = tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();
        let mut rx = state.event_tx.subscribe();

        let mut tracker = TurnStreamTracker::new("sess-bounded", 1);
        let chunk = "reasoning-word ".repeat(256);
        let chunks_count = 32usize;
        let expected_total_len = chunk.len() * chunks_count;
        for _ in 0..chunks_count {
            tracker.on_thinking_chunk(&state, None, chunk.clone());
        }
        assert!(tracker.thinking_buf.len() <= MAX_THINKING_BUFFER_BYTES);
        assert_eq!(tracker.thinking_total_bytes, expected_total_len);

        tracker.flush_thinking_summary(&state);

        let mut found_summary = None;
        while let Ok(ev) = rx.try_recv() {
            if let DaemonStreamEvent::ThinkingSummary {
                summary,
                full_text_len,
                ..
            } = ev
            {
                found_summary = Some((summary, full_text_len));
            }
        }
        let (summary, full_text_len) = found_summary.unwrap();
        assert_eq!(full_text_len, expected_total_len);
        assert!(summary.starts_with("reasoning-word "));
        assert!(summary.ends_with("..."));

        for idx in 0..(MAX_TURN_TOOL_STEPS + 40) {
            tracker.on_tool_call_started(
                &state,
                format!("tc-{idx}"),
                "read_file".to_string(),
                None,
                Some("running".to_string()),
                None,
            );
        }
        assert_eq!(tracker.steps.len(), MAX_TURN_TOOL_STEPS);
        assert_eq!(tracker.step_started_at.len(), MAX_TURN_TOOL_STEPS);

        tracker.on_tool_call_updated(
            &state,
            "tc-0",
            Some("completed"),
            Some(&serde_json::json!({ "exitCode": 0 })),
            None,
        );
        assert_eq!(tracker.steps[0].status, "completed");

        tracker.on_tool_call_updated(
            &state,
            "tc-untracked-over-cap",
            Some("completed"),
            None,
            None,
        );
        assert_eq!(tracker.steps.len(), MAX_TURN_TOOL_STEPS);
    }

    #[test]
    fn summarize_thinking_text_handles_empty_exact_boundary_and_multibyte_utf8() {
        assert_eq!(summarize_thinking_text(""), "Completed reasoning");
        assert_eq!(
            summarize_thinking_text("   \n\t\r  "),
            "Completed reasoning"
        );

        let exact = "a".repeat(MAX_THINKING_SUMMARY_BYTES);
        let exact_out = summarize_thinking_text(&exact);
        assert_eq!(exact_out, exact);
        assert!(!exact_out.ends_with("..."));

        let over_one = "a".repeat(MAX_THINKING_SUMMARY_BYTES + 1);
        let over_out = summarize_thinking_text(&over_one);
        assert!(over_out.ends_with("..."));
        assert_eq!(over_out.len(), MAX_THINKING_SUMMARY_BYTES + 3);

        let cjk = "推理".repeat(40);
        let cjk_out = summarize_thinking_text(&cjk);
        assert!(cjk_out.ends_with("..."));
        let cjk_prefix = cjk_out.strip_suffix("...").unwrap();
        assert!(cjk_prefix.len() <= MAX_THINKING_SUMMARY_BYTES);

        let emoji = format!("plan {}", "🚀".repeat(50));
        let emoji_out = summarize_thinking_text(&emoji);
        assert!(emoji_out.starts_with("plan "));
        assert!(emoji_out.ends_with("..."));
        let emoji_prefix = emoji_out.strip_suffix("...").unwrap();
        assert!(emoji_prefix.len() <= MAX_THINKING_SUMMARY_BYTES);
    }

    #[test]
    fn classify_tool_category_precedence_and_normalize_status_edges() {
        assert_eq!(classify_tool_category("  NOEMA_TEST_EDIT "), "mesh");
        assert_eq!(classify_tool_category("verify_search_write_read"), "test");
        assert_eq!(classify_tool_category("grep_replace_open"), "search");
        assert_eq!(classify_tool_category("patch_inspect"), "edit");
        assert_eq!(classify_tool_category("  CAT_LOG  "), "read");
        assert_eq!(classify_tool_category("   "), "exec");

        assert_eq!(normalize_tool_status(Some("   ")), "running");
        assert_eq!(normalize_tool_status(Some("cancelled")), "failed");
        assert_eq!(
            normalize_tool_status(Some("input_required")),
            "awaiting_approval"
        );
        assert_eq!(normalize_tool_status(Some("  OK  ")), "completed");
        assert_eq!(normalize_tool_status(Some("succeeded")), "completed");
        assert_eq!(normalize_tool_status(Some("queued")), "running");
    }

    #[test]
    fn extract_exit_code_enforces_i32_bounds_and_key_precedence() {
        assert_eq!(
            extract_exit_code(Some(&serde_json::json!({ "exitCode": i64::MAX }))),
            None
        );
        assert_eq!(
            extract_exit_code(Some(&serde_json::json!({ "exitCode": i64::MIN }))),
            None
        );
        assert_eq!(
            extract_exit_code(Some(&serde_json::json!({ "exitCode": i32::MAX }))),
            Some(i32::MAX)
        );
        assert_eq!(
            extract_exit_code(Some(&serde_json::json!({
                "exitCode": 1,
                "exit_code": 2,
                "code": 3
            }))),
            Some(1)
        );
        assert_eq!(
            extract_exit_code(Some(&serde_json::json!({
                "exitCode": i64::MAX,
                "exit_code": 7
            }))),
            Some(7)
        );
        assert_eq!(extract_exit_code(None), None);
    }

    #[test]
    fn summarize_diff_value_and_group_label_cover_all_categories() {
        assert_eq!(
            summarize_diff_value(Some(&serde_json::json!(
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n"
            ))),
            Some("--- a/src/lib.rs\n+++ b/src/lib.rs".to_string())
        );
        assert_eq!(
            summarize_diff_value(Some(&serde_json::json!(
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n+let x = 1;\n+let y = 2;\n-let z = 3;\n"
            ))),
            Some("+2 -1".to_string())
        );
        assert_eq!(
            summarize_diff_value(Some(&serde_json::json!({ "additions": 5, "deletions": 2 }))),
            Some("+5 -2".to_string())
        );
        assert_eq!(summarize_diff_value(Some(&serde_json::json!(42))), None);

        assert_eq!(build_tool_group_label(&[]), "No tool steps");
        let steps = vec![
            make_step("1", "read"),
            make_step("2", "search"),
            make_step("3", "search"),
            make_step("4", "edit"),
            make_step("5", "test"),
            make_step("6", "mesh"),
            make_step("7", "exec"),
        ];
        assert_eq!(
            build_tool_group_label(&steps),
            "Read 1 file, Searched 2 queries, Edited 1 file, Ran 1 check, Dispatched 1 mesh action, Ran 1 command"
        );
    }

    #[test]
    fn turn_tracker_handles_empty_chunk_duplicates_precedence_and_idempotent_finish() {
        let tmp = tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();
        let mut rx = state.event_tx.subscribe();

        let mut tracker = TurnStreamTracker::new("sess-adv", 3);
        tracker.on_thinking_chunk(&state, None, String::new());
        assert!(rx.try_recv().is_err());

        tracker.on_tool_call_started(
            &state,
            "dup-1".to_string(),
            "read_file".to_string(),
            None,
            Some("running".to_string()),
            None,
        );
        tracker.on_tool_call_started(
            &state,
            "dup-1".to_string(),
            "edit_file".to_string(),
            None,
            Some("awaiting_approval".to_string()),
            None,
        );
        assert_eq!(tracker.steps.len(), 1);
        assert_eq!(tracker.steps[0].category, "edit");

        tracker.on_tool_call_started(
            &state,
            "step-2".to_string(),
            "cargo_test".to_string(),
            None,
            Some("running".to_string()),
            None,
        );

        let mut last_status = String::new();
        while let Ok(ev) = rx.try_recv() {
            if let DaemonStreamEvent::ToolActivityGroup { status, .. } = ev {
                last_status = status;
            }
        }
        assert_eq!(last_status, "awaiting_approval");

        tracker.on_tool_call_updated(&state, "dup-1", Some("failed"), None, None);
        tracker.finish(&state);
        let mut finish_groups = 0usize;
        while let Ok(ev) = rx.try_recv() {
            if let DaemonStreamEvent::ToolActivityGroup { status, .. } = ev {
                last_status = status;
                finish_groups += 1;
            }
        }
        assert_eq!(last_status, "failed");
        assert!(finish_groups >= 1);

        tracker.finish(&state);
        assert!(rx.try_recv().is_err());
    }
}
