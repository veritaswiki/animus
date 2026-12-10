#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use animus_protocol::{
        AcpPermissionPolicy, AcpProviderKind, Channel, ChannelSpec, GoalRunRequest, ProfileConfig,
    };
    use tempfile::tempdir;
    use tokio::sync::watch;

    use super::super::runner::build_turn_prompt;
    use super::super::verify::{
        run_verify_command, tail_utf8_bytes, VerifyCommandOutcome, MAX_VERIFY_TAIL_BYTES,
    };
    use super::super::*;

    async fn test_state_with_custom_provider(
        tmp: &tempfile::TempDir,
        script: &str,
    ) -> Arc<DaemonState> {
        let script_path = tmp.path().join("custom-provider.sh");
        tokio::fs::write(&script_path, format!("#!/bin/sh\n{script}\n"))
            .await
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
                .await
                .unwrap();
        }
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let mut cfg = ProfileConfig::default();
        cfg.acp.custom_providers =
            BTreeMap::from([("custom".to_string(), script_path.display().to_string())]);
        DaemonState::new(spec, cfg, None).unwrap()
    }

    #[tokio::test]
    async fn concurrent_goal_on_same_session_returns_conflict_without_mutating_policy() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "sleep 5").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-goal-conflict".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;
        let _ = state
            .replace_session_permission_policy(
                &sess.session_id,
                Some(AcpPermissionPolicy::ApprovalRequired),
            )
            .await;

        let (tx, _rx) = watch::channel(false);
        state
            .active_goal_cancels
            .write()
            .await
            .insert(sess.session_id.clone(), tx);

        let req = GoalRunRequest {
            goal: "run overlapping goal".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: Some(AcpPermissionPolicy::FullAccess),
        };
        let err = execute_autonomous_goal(&state, &sess.session_id, req)
            .await
            .unwrap_err();
        assert!(matches!(err, DaemonError::Conflict(_)));
        assert_eq!(
            state
                .resolve_session_permission_policy(Some(&sess.session_id))
                .await,
            AcpPermissionPolicy::ApprovalRequired
        );
    }

    #[tokio::test]
    async fn dropping_goal_future_cleans_cancel_handle_and_restores_policy() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "sleep 10").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-goal-drop".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;
        let _ = state
            .replace_session_permission_policy(
                &sess.session_id,
                Some(AcpPermissionPolicy::AutoAcceptEdits),
            )
            .await;

        let req = GoalRunRequest {
            goal: "long running task".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: Some(AcpPermissionPolicy::FullAccess),
        };

        let fut = execute_autonomous_goal(&state, &sess.session_id, req);
        let timed = tokio::time::timeout(Duration::from_millis(120), fut).await;
        assert!(timed.is_err());

        tokio::task::yield_now().await;
        assert!(!state
            .active_goal_cancels
            .read()
            .await
            .contains_key(&sess.session_id));
        assert_eq!(
            state
                .resolve_session_permission_policy(Some(&sess.session_id))
                .await,
            AcpPermissionPolicy::AutoAcceptEdits
        );
    }

    #[tokio::test]
    async fn active_concurrency_limit_blocks_excess_goals_and_ephemeral_reaps_on_completion() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "printf 'DONE'").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-eph-goal".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;

        let (tx1, _rx1) = watch::channel(false);
        let (tx2, _rx2) = watch::channel(false);
        {
            let mut cancels = state.active_goal_cancels.write().await;
            cancels.insert("other-active-1".to_string(), tx1);
            cancels.insert("other-active-2".to_string(), tx2);
        }

        let req = GoalRunRequest {
            goal: "bounded concurrency test".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: None,
        };
        let err = execute_autonomous_goal_with_lifecycle(
            &state,
            &sess.session_id,
            req.clone(),
            SessionLifecyclePolicy::ephemeral(60, Some(1)),
            2,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DaemonError::ServiceUnavailable(_)));

        state.active_goal_cancels.write().await.clear();
        let result = execute_autonomous_goal_with_lifecycle(
            &state,
            &sess.session_id,
            req,
            SessionLifecyclePolicy::ephemeral(60, Some(1)),
            2,
        )
        .await
        .unwrap();
        assert_eq!(result.status, "completed");
        assert!(!state.sessions.read().await.contains_key(&sess.session_id));
        assert!(!state
            .acp_bindings
            .read()
            .await
            .contains_key(&sess.session_id));
    }

    #[tokio::test]
    async fn cancelling_during_verify_command_exits_immediately() {
        let (tx, mut rx) = watch::channel(false);
        let started = Instant::now();
        let cancel_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = tx.send(true);
        });

        let outcome = run_verify_command("sleep 30", ".", &mut rx).await.unwrap();
        let _ = cancel_task.await;
        assert!(matches!(outcome, VerifyCommandOutcome::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn noisy_verify_command_output_is_bounded_and_preserves_exact_tail() {
        let (_tx, mut rx) = watch::channel(false);
        let cmd = "head -c 1200000 /dev/zero | tr '\\0' 'A'; printf 'TAIL_MARKER_9876543210'";
        let outcome = run_verify_command(cmd, ".", &mut rx).await.unwrap();
        match outcome {
            VerifyCommandOutcome::Completed(out) => {
                assert_eq!(out.exit_code, Some(0));
                assert_eq!(out.tail.len(), MAX_VERIFY_TAIL_BYTES);
                assert!(out.tail.ends_with("TAIL_MARKER_9876543210"));
            }
            VerifyCommandOutcome::Cancelled => panic!("expected completed verification"),
        }
    }

    #[tokio::test]
    async fn goal_loop_rejects_invalid_input_boundaries_fail_closed() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "printf 'noop'").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-boundary".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;

        let invalid_requests = [
            GoalRunRequest {
                goal: String::new(),
                verify_command: None,
                max_turns: 1,
                cwd: None,
                provider: Some(AcpProviderKind::Custom),
                model: None,
                model_tier: None,
                reasoning_effort: None,
                permission_policy: None,
            },
            GoalRunRequest {
                goal: "   \t\n  ".to_string(),
                verify_command: None,
                max_turns: 1,
                cwd: None,
                provider: Some(AcpProviderKind::Custom),
                model: None,
                model_tier: None,
                reasoning_effort: None,
                permission_policy: None,
            },
            GoalRunRequest {
                goal: "valid goal".to_string(),
                verify_command: None,
                max_turns: 0,
                cwd: None,
                provider: Some(AcpProviderKind::Custom),
                model: None,
                model_tier: None,
                reasoning_effort: None,
                permission_policy: None,
            },
            GoalRunRequest {
                goal: "valid goal".to_string(),
                verify_command: None,
                max_turns: MAX_GOAL_TURNS + 1,
                cwd: None,
                provider: Some(AcpProviderKind::Custom),
                model: None,
                model_tier: None,
                reasoning_effort: None,
                permission_policy: None,
            },
        ];

        for req in invalid_requests {
            let err = execute_autonomous_goal(&state, &sess.session_id, req).await;
            assert!(matches!(err, Err(DaemonError::BadRequest(_))));
            assert!(state.active_goal_cancels.read().await.is_empty());
        }
    }

    #[tokio::test]
    async fn goal_loop_bounded_retry_terminates_at_max_turns_without_spin() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "printf 'attempt'").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-bounded-retry".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;

        let req = GoalRunRequest {
            goal: "fix failing check".to_string(),
            verify_command: Some("printf 'still failing\\n' >&2; exit 2".to_string()),
            max_turns: 3,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: None,
        };

        let result = execute_autonomous_goal(&state, &sess.session_id, req)
            .await
            .unwrap();
        assert_eq!(result.status, "max_turns_reached");
        assert_eq!(result.turns_executed, 3);
        assert_eq!(result.turn_logs.len(), 3);
        assert!(!result.verification_passed);
        assert_eq!(result.verification_exit_code, Some(2));
        assert!(state.active_goal_cancels.read().await.is_empty());
    }

    #[tokio::test]
    async fn goal_loop_clamps_policy_turn_cap_and_transitions_retry_to_completion() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "printf 'step'").await;

        let clamped_sess = state
            .create_session_with_provider(
                Some("sess-policy-clamp".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;
        let clamped_req = GoalRunRequest {
            goal: "respect policy turn cap".to_string(),
            verify_command: Some("exit 1".to_string()),
            max_turns: 5,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: None,
        };
        let clamped = execute_autonomous_goal_with_lifecycle(
            &state,
            &clamped_sess.session_id,
            clamped_req,
            SessionLifecyclePolicy::ephemeral(60, Some(2)),
            MAX_CONCURRENT_ACTIVE_GOALS,
        )
        .await
        .unwrap();
        assert_eq!(clamped.turns_executed, 2);
        assert_eq!(clamped.status, "max_turns_reached");
        assert_eq!(clamped.turn_logs.len(), 2);
        assert!(!clamped.verification_passed);
        assert!(state.active_goal_cancels.read().await.is_empty());

        let retry_sess = state
            .create_session_with_provider(
                Some("sess-retry-complete".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;
        let counter_path = tmp.path().join("verify_counter.txt");
        let verify_cmd = format!(
            "f='{}'; n=$(cat \"$f\" 2>/dev/null || echo 0); n=$((n + 1)); printf '%s' \"$n\" > \"$f\"; if [ \"$n\" -lt 2 ]; then exit 1; fi; exit 0",
            counter_path.display()
        );
        let retry_req = GoalRunRequest {
            goal: "converge on second turn".to_string(),
            verify_command: Some(verify_cmd),
            max_turns: 4,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: None,
        };
        let recovered = execute_autonomous_goal(&state, &retry_sess.session_id, retry_req)
            .await
            .unwrap();
        assert_eq!(recovered.status, "completed");
        assert_eq!(recovered.turns_executed, 2);
        assert!(recovered.verification_passed);
        assert_eq!(recovered.verification_exit_code, Some(0));
        assert_eq!(recovered.turn_logs.len(), 2);
        assert!(!recovered.turn_logs[0].verification_passed);
        assert!(recovered.turn_logs[1].verification_passed);
        assert!(state.active_goal_cancels.read().await.is_empty());
    }

    #[test]
    fn goal_loop_tail_utf8_bytes_and_retry_prompt_preserve_utf8_boundaries() {
        let input = "aé中😀b文🚀c";
        for max_bytes in 0..=input.len() {
            let out = tail_utf8_bytes(input, max_bytes);
            assert!(out.len() <= max_bytes);
            assert!(input.ends_with(&out));
            if out.len() < input.len() {
                let prefix_end = input.len() - out.len();
                if let Some(prev_char) = input.get(..prefix_end).and_then(|s| s.chars().next_back())
                {
                    assert!(out.len() + prev_char.len_utf8() > max_bytes);
                }
            }
        }
        assert_eq!(tail_utf8_bytes(input, input.len() + 32), input);
        assert_eq!(tail_utf8_bytes("😀", 0), "");
        assert_eq!(tail_utf8_bytes("😀", 3), "");
        assert_eq!(tail_utf8_bytes("😀", 4), "😀");

        let goal = "fix-utf8-🚀-boundary";
        let initial = build_turn_prompt(goal, Some("cargo test"), 1, 3, None, None);
        assert!(initial.contains(goal));
        assert!(initial.contains("cargo test"));

        let retry = build_turn_prompt(
            goal,
            Some("cargo test"),
            2,
            3,
            Some(2),
            Some("error-💥-tail"),
        );
        assert!(retry.contains("exit code 2"));
        assert!(retry.contains("error-💥-tail"));
    }
}
