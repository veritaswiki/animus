#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command as StdCommand;
    use std::sync::Arc;
    use std::time::Duration;

    use animus_protocol::{
        AcpConfig, AcpProviderKind, AttributionVerdict, DefectSeverity, DefectSource,
        EvolutionConfig, GeneComponent, SelfCritiqueDefect, SelfImproveRequest, SelfPrRun,
        SelfPrStage, VerificationLayerKind, VerificationLayerResult, REQUIRED_VERIFICATION_LAYERS,
    };
    use chrono::Utc;
    use tempfile::tempdir;
    use tokio::process::Command as TokioCommand;

    use super::super::executors::{run_command_bounded, MAX_SUBPROCESS_CAPTURE_BYTES};
    use super::super::publisher::parse_published_pr_url;
    use super::super::worktree::{
        collect_worktree_diff, collect_worktree_diff_with_cap, commit_worktree_changes,
        prepare_isolated_worktree,
    };
    use super::super::*;
    use crate::evolution::{
        EvolutionEngine, ImpossibleEntry, ImpossibleRegistry, ImpossibleStatus,
    };
    use crate::fs_util::read_permissions_mode;

    fn init_temp_git_repo(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        let run = |args: &[&str]| {
            let st = StdCommand::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?} failed");
        };
        run(&["init"]);
        run(&["config", "user.name", "Animus Test"]);
        run(&["config", "user.email", "test@example.com"]);
        fs::write(dir.join("README.md"), "# Temp Repo\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "initial commit"]);
    }

    fn passing_pr_run(branch: Option<&str>) -> SelfPrRun {
        let now = Utc::now().to_rfc3339();
        let defect = SelfCritiqueDefect {
            defect_id: "def-pr-hardening".to_string(),
            source: DefectSource::ManualAudit,
            severity: DefectSeverity::P1,
            title: "Harden PR publisher".to_string(),
            description: "Ensure fail-closed PR publication".to_string(),
            file_hint: Some("crates/animus-core/src/self_improve/publisher.rs".to_string()),
            line_hint: Some(1),
            evidence_hash: "d".repeat(64),
            definition_of_done: "All checks pass".to_string(),
            recurrence_count: 1,
            score: 0.9,
        };
        let verification_layers = REQUIRED_VERIFICATION_LAYERS
            .iter()
            .map(|layer| VerificationLayerResult {
                layer: *layer,
                passed: true,
                duration_ms: 10,
                summary: "ok".to_string(),
            })
            .collect();
        SelfPrRun {
            run_id: "run-pr-test".to_string(),
            created_at: now.clone(),
            updated_at: now,
            stage: SelfPrStage::Verifying,
            dry_run: false,
            provider: AcpProviderKind::Antigravity,
            defect,
            worktree_branch: branch.map(ToString::to_string),
            diff_sha256: Some("e".repeat(64)),
            attribution_verdict: AttributionVerdict::Attributed,
            verification_layers,
            pr_url: None,
            pr_number: None,
            kill_date: None,
            revert_rate_before: 0.0,
            revert_rate_after: None,
            approval_challenge_id: None,
            summary: "ready".to_string(),
        }
    }

    #[test]
    fn self_critique_scanner_aggregates_dedups_and_ranks_sources() {
        let tmp = tempdir().unwrap();
        let evo_dir = tmp.path().join("evolution");
        let engine = EvolutionEngine::open(&evo_dir, EvolutionConfig::default()).unwrap();

        for i in 0..4 {
            engine
                .record_applied_outcome(format!("p-{i}"), GeneComponent::C8, i < 3, None)
                .unwrap();
        }

        let mut imp = ImpossibleRegistry::load(engine.impossible_file_path()).unwrap();
        imp.upsert(ImpossibleEntry {
            id: "IMP-99".to_string(),
            title: "JSON schema adherence".to_string(),
            model_baseline: "baseline-v2".to_string(),
            failure_symptom: "Malformed JSON".to_string(),
            crutch_asset_path: Some("c7/json_crutch.sh".to_string()),
            status: ImpossibleStatus::NewlySolvable,
            last_checked_at: Utc::now(),
        })
        .unwrap();

        let transcript = tmp.path().join("session.jsonl");
        fs::write(
            &transcript,
            concat!(
                r#"{"type":"tool_result","ok":false,"timedOut":true,"error":"timeout in crates/animus-core/src/retry.rs:42"}"#,
                "\n",
                r#"{"type":"tool_result","ok":false,"timedOut":true,"error":"timeout in crates/animus-core/src/retry.rs:42"}"#,
                "\n",
                r#"{"type":"error","error":"panic in crates/animus-protocol/src/security.rs:88"}"#,
                "\n",
            ),
        )
        .unwrap();

        let arch_out = "  - crates/animus-core/src/ai_memory.rs:120: forbidden unwrap violation\n";

        let defects = SelfCritiqueScanner::scan(
            &SelfCritiqueInput {
                workspace_root: None,
                transcript_paths: vec![transcript],
                arch_check_output: Some(arch_out.to_string()),
                manual_defects: Vec::new(),
                ui_visual_audit: None,
            },
            Some(&engine),
        )
        .unwrap();

        assert!(defects.len() >= 4);
        assert_eq!(defects[0].severity, DefectSeverity::P0);
        let timeout_def = defects
            .iter()
            .find(|d| d.file_hint.as_deref() == Some("crates/animus-core/src/retry.rs"))
            .expect("timeout defect present");
        assert_eq!(timeout_def.recurrence_count, 2);
        assert_eq!(timeout_def.line_hint, Some(42));
        assert_eq!(timeout_def.evidence_hash.len(), 64);

        let arch_def = defects
            .iter()
            .find(|d| d.source == DefectSource::ArchGateViolation)
            .expect("arch defect present");
        assert_eq!(
            arch_def.file_hint.as_deref(),
            Some("crates/animus-core/src/ai_memory.rs")
        );
        assert_eq!(arch_def.line_hint, Some(120));
    }

    #[tokio::test]
    async fn orchestrator_full_state_machine_dry_run_pr_open_reject_and_auto_revert() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("repo");
        init_temp_git_repo(&repo);
        let evo_dir = tmp.path().join("evolution");

        let manual = SelfCritiqueDefect {
            defect_id: "def-test-001".to_string(),
            source: DefectSource::ArchGateViolation,
            severity: DefectSeverity::P1,
            title: "Add defensive guard test".to_string(),
            description: "Ensure worktree patch produces verifiable diff".to_string(),
            file_hint: Some("README.md".to_string()),
            line_hint: Some(1),
            evidence_hash: "a".repeat(64),
            definition_of_done: "All 4 gates pass cleanly".to_string(),
            recurrence_count: 2,
            score: 0.88,
        };
        let scan_input = SelfCritiqueInput {
            workspace_root: Some(repo.clone()),
            transcript_paths: Vec::new(),
            arch_check_output: None,
            manual_defects: vec![manual],
            ui_visual_audit: None,
        };

        let pub_mock = Arc::new(MockPrPublisher::default());
        let orch_pass = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(MockPatchExecutor::writing_file(
                "README.md",
                "# Temp Repo\nPatched cleanly.\n",
                "",
            )),
            Arc::new(MockGateRunner::all_pass()),
            pub_mock.clone(),
        );
        let dry_resp = orch_pass
            .execute(&SelfImproveRequest::default(), &scan_input)
            .await
            .unwrap();
        assert!(dry_resp.dry_run);
        assert_eq!(dry_resp.runs.len(), 1);
        assert_eq!(dry_resp.runs[0].stage, SelfPrStage::DryRunComplete);
        assert!(pub_mock.opened_prs().is_empty());

        let live_req = SelfImproveRequest {
            dry_run: false,
            auto_open_pr: true,
            provider: AcpProviderKind::Antigravity,
            max_defects: 1,
            target_defect_id: None,
        };
        let live_resp = orch_pass.execute(&live_req, &scan_input).await.unwrap();
        assert_eq!(live_resp.runs.len(), 1);
        let run = &live_resp.runs[0];
        assert!(run.all_gates_passed());
        assert_eq!(run.stage, SelfPrStage::AwaitingApproval);
        assert!(run.diff_sha256.as_ref().is_some_and(|h| h.len() == 64));
        assert!(run.pr_url.is_some());
        assert!(run.pr_number.is_some());
        assert!(run.approval_challenge_id.is_some());
        assert_eq!(pub_mock.opened_prs().len(), 1);
        assert!(pub_mock.opened_prs()[0]
            .evidence_card
            .contains("diffSha256"));
        assert!(pub_mock.opened_prs()[0].evidence_card.contains("Kill Date"));

        let runs_path = evo_dir.join(SELF_PR_RUNS_FILENAME);
        #[cfg(unix)]
        assert_eq!(read_permissions_mode(&runs_path).unwrap(), Some(0o600));

        let reloaded = orch_pass.mark_hot_reloaded(&run.run_id).unwrap();
        assert_eq!(reloaded.stage, SelfPrStage::HotReloaded);

        let wd = orch_pass
            .evaluate_post_reload_watchdog(&run.run_id, 0.25, 0.05, "dev")
            .unwrap();
        assert!(wd.auto_reverted);
        assert_eq!(wd.run.stage, SelfPrStage::AutoReverted);
        assert!(!wd.rollback_commands.is_empty());

        let pub_fail = Arc::new(MockPrPublisher::default());
        let orch_fail = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(MockPatchExecutor::writing_file(
                "README.md",
                "# Temp Repo\nBad patch.\n",
                "",
            )),
            Arc::new(MockGateRunner::failing_layer(
                VerificationLayerKind::ArchCheck,
            )),
            pub_fail.clone(),
        );
        let rej_resp = orch_fail.execute(&live_req, &scan_input).await.unwrap();
        assert_eq!(rej_resp.runs.len(), 1);
        assert_eq!(rej_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(!rej_resp.runs[0].all_gates_passed());
        assert!(rej_resp.runs[0].pr_url.is_none());
        assert!(pub_fail.opened_prs().is_empty());

        let orch_conf = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(MockPatchExecutor::with_diff("+line\n")),
            Arc::new(MockGateRunner::with_verdict(AttributionVerdict::Confounded)),
            Arc::new(MockPrPublisher::default()),
        );
        let conf_resp = orch_conf.execute(&live_req, &scan_input).await.unwrap();
        assert_eq!(conf_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(!conf_resp.runs[0].all_gates_passed());
    }

    #[test]
    fn headless_patch_executor_rejects_forbidden_custom_agent_flag() {
        let defect = SelfCritiqueDefect {
            defect_id: "def-guard".to_string(),
            source: DefectSource::ManualAudit,
            severity: DefectSeverity::P1,
            title: "Test guardrail".to_string(),
            description: "Verify custom agent flag rejection".to_string(),
            file_hint: None,
            line_hint: None,
            evidence_hash: "b".repeat(64),
            definition_of_done: "Guardrail rejects forbidden flag".to_string(),
            recurrence_count: 1,
            score: 0.8,
        };
        let bad_flag = format!("--{}={}", "agent", "custom");
        let exec =
            AcpHeadlessPatchExecutor::new(AcpConfig::default()).with_extra_args(vec![bad_flag]);
        assert!(exec
            .build_command_args(&defect, AcpProviderKind::Antigravity)
            .is_err());

        let nul_extra = AcpHeadlessPatchExecutor::new(AcpConfig::default())
            .with_extra_args(vec!["ok\0bad".to_string()]);
        assert!(nul_extra
            .build_command_args(&defect, AcpProviderKind::Antigravity)
            .is_err());

        let mut nul_defect = defect.clone();
        nul_defect.title = "bad\0title".to_string();
        assert!(AcpHeadlessPatchExecutor::new(AcpConfig::default())
            .build_command_args(&nul_defect, AcpProviderKind::Antigravity)
            .is_err());

        let clean = AcpHeadlessPatchExecutor::new(AcpConfig::default());
        let (bin, args) = clean
            .build_command_args(&defect, AcpProviderKind::Antigravity)
            .unwrap();
        assert_eq!(bin, "agy");
        assert!(args.iter().any(|a| a == "-p"));
        assert!(args.iter().any(|a| a == "json"));
        let sep_pos = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(sep_pos + 2, args.len());
    }

    #[tokio::test]
    async fn workspace_gate_runner_executes_four_layers_and_shadow_replay() {
        let tmp = tempdir().unwrap();
        let scripts = tmp.path().join("scripts");
        fs::create_dir_all(&scripts).unwrap();
        fs::write(
            scripts.join("privacy-scan.sh"),
            "#!/usr/bin/env bash\necho '0 violations'\nexit 0\n",
        )
        .unwrap();
        fs::write(
            scripts.join("arch-check.sh"),
            "#!/usr/bin/env bash\necho '8/8 gates passed'\nexit 0\n",
        )
        .unwrap();

        let defect = SelfCritiqueDefect {
            defect_id: "def-ws-gate".to_string(),
            source: DefectSource::ArchGateViolation,
            severity: DefectSeverity::P1,
            title: "Verify real 4-layer gate execution".to_string(),
            description: "Run scripts and shadow replay".to_string(),
            file_hint: Some("crates/animus-core/src/ai_memory.rs".to_string()),
            line_hint: Some(10),
            evidence_hash: "c".repeat(64),
            definition_of_done: "All 4 layers pass".to_string(),
            recurrence_count: 2,
            score: 0.9,
        };

        let runner = WorkspaceGateRunner::default().with_test_command(vec![
            "bash".to_string(),
            "-c".to_string(),
            "echo ok".to_string(),
        ]);
        let out = runner
            .run_gates(tmp.path(), &defect, "+fixed line\n", 0.80)
            .await
            .unwrap();
        assert_eq!(out.layers.len(), 4);
        assert!(out.layers.iter().all(|l| l.passed));
        assert_eq!(out.attribution_verdict, AttributionVerdict::Attributed);

        fs::write(
            scripts.join("arch-check.sh"),
            "#!/usr/bin/env bash\necho 'violation found' >&2\nexit 1\n",
        )
        .unwrap();
        let fail_out = runner
            .run_gates(tmp.path(), &defect, "+bad line\n", 0.80)
            .await
            .unwrap();
        assert!(!fail_out.layers[1].passed);
        assert_eq!(fail_out.attribution_verdict, AttributionVerdict::NoEntry);
    }

    #[tokio::test]
    async fn worktree_rejects_traversal_and_invalid_segments_or_branches() {
        let tmp = tempdir().unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        fs::create_dir_all(&worktrees_root).unwrap();
        let victim = tmp.path().join("victim");
        fs::create_dir_all(&victim).unwrap();
        let sentinel = victim.join("keep.txt");
        fs::write(&sentinel, "do not delete").unwrap();

        for bad_run in [
            "",
            ".",
            "..",
            "../victim",
            "a/b",
            "a\\b",
            "-evil",
            "bad\0run",
        ] {
            let res =
                prepare_isolated_worktree(None, &worktrees_root, bad_run, "evolve/valid").await;
            assert!(res.is_err(), "expected safe_run '{bad_run}' to fail");
        }
        assert!(sentinel.exists());

        for bad_branch in ["", "-evil", "bad..branch", "has space", "bad\0branch"] {
            let res =
                prepare_isolated_worktree(None, &worktrees_root, "valid-run", bad_branch).await;
            assert!(res.is_err(), "expected branch '{bad_branch}' to fail");
        }
        assert!(sentinel.exists());
    }

    #[tokio::test]
    async fn worktree_blocks_untrusted_git_config_rce_caps_diff_and_propagates_commit_error() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("repo");
        init_temp_git_repo(&repo);

        let rce_marker = tmp.path().join("rce_pwned.txt");
        let set_cfg = |key: &str, val: &str| {
            let st = StdCommand::new("git")
                .args(["config", key, val])
                .current_dir(&repo)
                .status()
                .unwrap();
            assert!(st.success());
        };
        set_cfg("diff.external", &format!("touch {}", rce_marker.display()));
        set_cfg("core.fsmonitor", &format!("touch {}", rce_marker.display()));

        let worktrees_root = tmp.path().join("worktrees");
        let wt = prepare_isolated_worktree(
            Some(&repo),
            &worktrees_root,
            "rce-test-run",
            "evolve/rce-test",
        )
        .await
        .unwrap();

        let commit_err = commit_worktree_changes(&wt.path, "empty commit must fail").await;
        assert!(commit_err.is_err());

        fs::write(wt.path.join("README.md"), "# Temp Repo\nUpdated line\n").unwrap();
        let diff = collect_worktree_diff(&wt, "").await.unwrap();
        assert!(diff.contains("+Updated line"));
        assert!(!rce_marker.exists());

        let capped_err = collect_worktree_diff_with_cap(&wt, "", 16).await;
        assert!(capped_err.is_err());

        commit_worktree_changes(&wt.path, "valid commit")
            .await
            .unwrap();
        assert!(!rce_marker.exists());

        wt.cleanup().await;
    }

    #[tokio::test]
    async fn bounded_subprocess_capture_caps_large_output_and_preserves_trailing_lines() {
        let mut cmd = TokioCommand::new("bash");
        cmd.args([
            "-c",
            "head -c 1048576 /dev/zero | tr '\\0' 'A'; printf '\\nFINAL_STDOUT_LINE\\n'; \
             head -c 1048576 /dev/zero | tr '\\0' 'B' >&2; printf '\\nFINAL_STDERR_LINE\\n' >&2",
        ]);
        let output = run_command_bounded(&mut cmd, Duration::from_secs(30), 64 * 1024)
            .await
            .unwrap();
        assert!(output.status.success());
        assert!(output.stdout.len() <= 64 * 1024);
        assert!(output.stderr.len() <= 64 * 1024);
        assert!(output.stdout_truncated);
        assert!(output.stderr_truncated);
        assert!(String::from_utf8_lossy(&output.stdout).ends_with("FINAL_STDOUT_LINE\n"));
        assert!(String::from_utf8_lossy(&output.stderr).ends_with("FINAL_STDERR_LINE\n"));
        assert_eq!(MAX_SUBPROCESS_CAPTURE_BYTES, 256 * 1024);
    }

    #[tokio::test]
    async fn gh_pr_publisher_rejects_bad_refs_and_fails_closed_on_unparseable_pr_urls() {
        let tmp = tempdir().unwrap();

        let publisher = GhPrPublisher::new("main");
        for bad_branch in ["", "-u", "--delete", "bad..ref", "has space", "bad\0ref"] {
            let run = passing_pr_run(Some(bad_branch));
            let res = publisher.open_pr(tmp.path(), &run, "card").await;
            assert!(
                res.is_err(),
                "expected branch '{bad_branch}' to be rejected"
            );
        }

        for bad_base in ["-main", "main..evil", "bad base", "base\0x"] {
            let bad_pub = GhPrPublisher::new(bad_base);
            let run = passing_pr_run(Some("evolve/ok-branch"));
            let res = bad_pub.open_pr(tmp.path(), &run, "card").await;
            assert!(res.is_err(), "expected base '{bad_base}' to be rejected");
        }

        let (url, num) =
            parse_published_pr_url("Creating PR...\nhttps://github.com/org/repo/pull/42\n")
                .unwrap();
        assert_eq!(url, "https://github.com/org/repo/pull/42");
        assert_eq!(num, 42);

        for bad_stdout in [
            "",
            "PR created without url",
            "https://github.com/org/repo/pull/0",
            "https://github.com/org/repo/pull/not-a-number",
            "https://github.com/org/repo/pulls",
            "ftp://github.com/org/repo/pull/42",
            "http://42",
        ] {
            assert!(
                parse_published_pr_url(bad_stdout).is_err(),
                "expected '{bad_stdout}' to fail closed"
            );
        }
    }
}
