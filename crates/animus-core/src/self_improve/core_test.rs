#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command as StdCommand;
    use std::sync::Arc;

    use animus_protocol::{
        AcpConfig, AcpProviderKind, AttributionVerdict, DefectSeverity, DefectSource,
        EvolutionConfig, GeneComponent, SelfCritiqueDefect, SelfImproveRequest, SelfPrStage,
        VerificationLayerKind,
    };
    use chrono::Utc;
    use tempfile::tempdir;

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

    #[test]
    fn self_critique_scanner_aggregates_dedups_and_ranks_sources() {
        let tmp = tempdir().unwrap();
        let evo_dir = tmp.path().join("evolution");
        let engine = EvolutionEngine::open(&evo_dir, EvolutionConfig::default()).unwrap();

        // Seed RevertTelemetry breach (3/4 reverted = 75% > 15% cap).
        for i in 0..4 {
            engine
                .record_applied_outcome(format!("p-{i}"), GeneComponent::C8, i < 3, None)
                .unwrap();
        }

        // Seed IMPOSSIBLE.md newly solvable crutch.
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

        // Seed transcript.jsonl with 2 duplicate timeout errors + 1 panic error.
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

        // Seed arch-check output violation.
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
        // Top defect must be P0 (panic / revert breach / forbidden arch violation).
        assert_eq!(defects[0].severity, DefectSeverity::P0);
        // Duplicate transcript timeouts were merged into recurrence_count == 2 with file/line hint.
        let timeout_def = defects
            .iter()
            .find(|d| d.file_hint.as_deref() == Some("crates/animus-core/src/retry.rs"))
            .expect("timeout defect present");
        assert_eq!(timeout_def.recurrence_count, 2);
        assert_eq!(timeout_def.line_hint, Some(42));
        assert_eq!(timeout_def.evidence_hash.len(), 64);

        // Arch violation has exact file & line hint.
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

        // 1. Dry-run mode completes cleanly without mutating git or opening PRs.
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

        // 2. Real worktree patch + all 4 gates pass + auto_open_pr -> PR opened & AwaitingApproval.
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

        // Verify 0600 permissions on persisted self-pr-runs.json.
        let runs_path = evo_dir.join(SELF_PR_RUNS_FILENAME);
        #[cfg(unix)]
        assert_eq!(read_permissions_mode(&runs_path).unwrap(), Some(0o600));

        // 3. Hot reload -> Post-reload watchdog detects revert rate spike -> AutoReverted!
        let reloaded = orch_pass.mark_hot_reloaded(&run.run_id).unwrap();
        assert_eq!(reloaded.stage, SelfPrStage::HotReloaded);

        let wd = orch_pass
            .evaluate_post_reload_watchdog(&run.run_id, 0.25, 0.05, "dev")
            .unwrap();
        assert!(wd.auto_reverted);
        assert_eq!(wd.run.stage, SelfPrStage::AutoReverted);
        assert!(!wd.rollback_commands.is_empty());

        // 4. Any single gate failure rejects the run and NEVER opens a PR.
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

        // 5. Confounded attribution verdict rejects even if all 4 layers report passed.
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

        let clean = AcpHeadlessPatchExecutor::new(AcpConfig::default());
        let (bin, args) = clean
            .build_command_args(&defect, AcpProviderKind::Antigravity)
            .unwrap();
        assert_eq!(bin, "agy");
        assert!(args.iter().any(|a| a == "-p"));
        assert!(args.iter().any(|a| a == "json"));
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

        // Failing Layer 2 causes ShadowReplay to withhold attribution.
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
}
