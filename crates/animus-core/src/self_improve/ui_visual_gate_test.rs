#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use animus_protocol::{
        AcpProviderKind, DefectSeverity, DefectSource, EvolutionConfig, SelfCritiqueDefect,
        SelfImproveRequest, SelfPrStage,
    };
    use tempfile::tempdir;

    use super::super::*;

    fn sample_passing_ui_audit() -> UiVisualAuditEvidence {
        UiVisualAuditEvidence {
            reviewer_model: "gemini-4-neon".to_string(),
            reviewer_reasoning_level: Some("xhigh".to_string()),
            viewports: vec![
                "1440x900".to_string(),
                "1024x768".to_string(),
                "390x844".to_string(),
            ],
            themes: vec!["dark".to_string(), "light".to_string()],
            locales: vec!["zh-CN".to_string(), "en".to_string()],
            screenshot_paths: vec![
                "artifacts/1440x900-dark.png".to_string(),
                "artifacts/390x844-light.png".to_string(),
            ],
            interactive_checks_passed: true,
            break_ui_checked: true,
            bundle_budget_passed: true,
            p0_count: 0,
            p1_count: 0,
            p2_count: 0,
            iteration_round: 2,
        }
    }

    fn sample_defect_for(file: &str) -> SelfCritiqueDefect {
        SelfCritiqueDefect {
            defect_id: format!("def-{}", file.replace(['/', '.'], "-")),
            source: DefectSource::ManualAudit,
            severity: DefectSeverity::P1,
            title: format!("Update {file}"),
            description: format!("Targeted fix in {file}"),
            file_hint: Some(file.to_string()),
            line_hint: Some(12),
            evidence_hash: "d".repeat(64),
            definition_of_done: "All verification gates pass".to_string(),
            recurrence_count: 1,
            score: 0.85,
        }
    }

    #[tokio::test]
    async fn ui_visual_gate_allows_non_ui_patch_without_visual_evidence() {
        assert!(!touches_ui_surface(&[
            "crates/animus-core/src/ai_memory.rs".to_string()
        ]));
        assert!(touches_ui_surface(&["web/app/public/app.js".to_string()]));
        assert!(touches_ui_surface(&[
            "crates/animus-ui-gpui/src/state/workbench.rs".to_string()
        ]));
        assert!(touches_ui_surface(&[
            "crates/animus-protocol/src/genui.rs".to_string()
        ]));

        let tmp = tempdir().unwrap();
        let pub_mock = Arc::new(MockPrPublisher::default());
        let orch = SelfImproveOrchestrator::with_components(
        tmp.path().join("evolution"),
        EvolutionConfig::default(),
        Arc::new(
            MockPatchExecutor::with_diff(
                "--- a/crates/animus-core/src/ai_memory.rs\n+++ b/crates/animus-core/src/ai_memory.rs\n@@ -1 +1 @@\n-a\n+b\n",
            )
            .with_changed_files(vec!["crates/animus-core/src/ai_memory.rs".to_string()]),
        ),
        Arc::new(MockGateRunner::all_pass()),
        pub_mock.clone(),
    );
        let resp = orch
            .execute(
                &SelfImproveRequest {
                    dry_run: false,
                    auto_open_pr: true,
                    provider: AcpProviderKind::Antigravity,
                    max_defects: 1,
                    target_defect_id: None,
                },
                &SelfCritiqueInput {
                    manual_defects: vec![sample_defect_for("crates/animus-core/src/ai_memory.rs")],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.runs[0].stage, SelfPrStage::AwaitingApproval);
        assert_eq!(pub_mock.opened_prs().len(), 1);
    }

    #[tokio::test]
    async fn ui_visual_gate_rejects_ui_patch_missing_evidence_fail_closed() {
        let tmp = tempdir().unwrap();
        let pub_mock = Arc::new(MockPrPublisher::default());
        let orch = SelfImproveOrchestrator::with_components(
        tmp.path().join("evolution"),
        EvolutionConfig::default(),
        Arc::new(
            MockPatchExecutor::with_diff(
                "--- a/web/app/public/app.js\n+++ b/web/app/public/app.js\n@@ -1 +1 @@\n-a\n+b\n",
            )
            .with_changed_files(vec!["web/app/public/app.js".to_string()]),
        ),
        Arc::new(MockGateRunner::all_pass()),
        pub_mock.clone(),
    );
        let resp = orch
            .execute(
                &SelfImproveRequest {
                    dry_run: false,
                    auto_open_pr: true,
                    provider: AcpProviderKind::Antigravity,
                    max_defects: 1,
                    target_defect_id: None,
                },
                &SelfCritiqueInput {
                    manual_defects: vec![sample_defect_for("web/app/public/app.js")],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(resp.runs[0].summary.contains("UI visual audit"));
        assert!(resp.runs[0].pr_url.is_none());
        assert!(pub_mock.opened_prs().is_empty());
    }

    #[tokio::test]
    async fn ui_visual_gate_rejects_ui_patch_with_p1_or_circuit_broken_round_or_retired_model() {
        let tmp = tempdir().unwrap();
        let cases = [
            {
                let mut ev = sample_passing_ui_audit();
                ev.p1_count = 1;
                ("p1 blocking defect", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.iteration_round = 4;
                ("circuit breaker > 3 rounds", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.iteration_round = 0;
                ("invalid round 0", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.reviewer_model = "deepseek-v4.1-flash".to_string();
                ("retired reviewer model", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.reviewer_model = "gemini-4-hydrogen".to_string();
                ev.reviewer_reasoning_level = Some("medium".to_string());
                ("forbidden low-tier gemini-4-hydrogen", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.reviewer_model = "gemini-4-neon".to_string();
                ev.reviewer_reasoning_level = Some("medium".to_string());
                ("sub-max gemini-4-neon medium", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.reviewer_model = "claude-opus-5-5".to_string();
                ev.reviewer_reasoning_level = Some("high".to_string());
                ("forbidden claude-opus-5-5 high", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.viewports.pop();
                ("missing mobile viewport", ev)
            },
            {
                let mut ev = sample_passing_ui_audit();
                ev.interactive_checks_passed = false;
                ("failed interactive checks", ev)
            },
        ];

        for (label, bad_evidence) in cases {
            let pub_mock = Arc::new(MockPrPublisher::default());
            let orch = SelfImproveOrchestrator::with_components(
            tmp.path().join("evolution"),
            EvolutionConfig::default(),
            Arc::new(
                MockPatchExecutor::with_diff(
                    "--- a/crates/animus-ui-gpui/src/state/snapshot.rs\n+++ b/crates/animus-ui-gpui/src/state/snapshot.rs\n@@ -1 +1 @@\n-old\n+new\n",
                )
                .with_changed_files(vec!["crates/animus-ui-gpui/src/state/snapshot.rs".to_string()])
                .with_ui_visual_audit(bad_evidence),
            ),
            Arc::new(MockGateRunner::all_pass()),
            pub_mock.clone(),
        );
            let resp = orch
                .execute(
                    &SelfImproveRequest {
                        dry_run: false,
                        auto_open_pr: true,
                        provider: AcpProviderKind::Antigravity,
                        max_defects: 1,
                        target_defect_id: None,
                    },
                    &SelfCritiqueInput {
                        manual_defects: vec![sample_defect_for(
                            "crates/animus-ui-gpui/src/state/snapshot.rs",
                        )],
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                resp.runs[0].stage,
                SelfPrStage::Rejected,
                "case '{label}' must fail closed"
            );
            assert!(
                pub_mock.opened_prs().is_empty(),
                "case '{label}' must never open PR"
            );
        }
    }

    #[tokio::test]
    async fn ui_visual_gate_passes_full_matrix_top_tier_reviewer_and_embeds_pr_evidence_card() {
        let tmp = tempdir().unwrap();
        let pub_mock = Arc::new(MockPrPublisher::default());
        let orch = SelfImproveOrchestrator::with_components(
        tmp.path().join("evolution"),
        EvolutionConfig::default(),
        Arc::new(
            MockPatchExecutor::with_diff(
                "--- a/web/app/public/index.html\n+++ b/web/app/public/index.html\n@@ -1 +1 @@\n-<div/>\n+<div>ok</div>\n",
            )
            .with_changed_files(vec!["web/app/public/index.html".to_string()])
            .with_ui_visual_audit(sample_passing_ui_audit()),
        ),
        Arc::new(MockGateRunner::all_pass()),
        pub_mock.clone(),
    );
        let resp = orch
            .execute(
                &SelfImproveRequest {
                    dry_run: false,
                    auto_open_pr: true,
                    provider: AcpProviderKind::Antigravity,
                    max_defects: 1,
                    target_defect_id: None,
                },
                &SelfCritiqueInput {
                    manual_defects: vec![sample_defect_for("web/app/public/index.html")],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.runs[0].stage, SelfPrStage::AwaitingApproval);
        assert!(resp.runs[0].pr_url.is_some());
        let prs = pub_mock.opened_prs();
        assert_eq!(prs.len(), 1);
        let card = &prs[0].evidence_card;
        assert!(card.contains("UI Visual Audit Gate (PASS)"));
        assert!(card.contains("gemini-4-neon"));
        assert!(card.contains("**Reviewer Reasoning Level**: `xhigh`"));
        assert!(card.contains("1440x900, 1024x768, 390x844"));
        assert!(card.contains("dark, light"));
        assert!(card.contains("`2/3`"));
        assert!(card.contains("P0=0 / P1=0 / P2=0"));
    }
}
