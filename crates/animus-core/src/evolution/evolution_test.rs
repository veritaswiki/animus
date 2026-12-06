#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::super::*;
    use crate::error::CoreError;
    use animus_protocol::{ApprovalLane, AttributionVerdict, EvolutionConfig, GeneComponent};
    use chrono::{Duration, Utc};

    #[test]
    fn attribution_gate_and_guarded_proposal_lifecycle() {
        let tmp = tempdir().unwrap();
        let engine =
            EvolutionEngine::open(tmp.path().join("evolution"), EvolutionConfig::default())
                .expect("open engine");

        // Fast-loop trace capture.
        engine
            .record_trace(&EvolutionTraceSample {
                sample_id: "tr-1".to_string(),
                session_id: "sess-1".to_string(),
                timestamp: Utc::now(),
                task_summary: "Add stop hook validator".to_string(),
                outcome: TraceOutcome::Succeeded,
                rework_rounds: 0,
                failed_gates: Vec::new(),
                user_feedback: Some("fast and clean".to_string()),
                cas_tree_hash: "a".repeat(64),
                cost_tokens: 4200,
            })
            .unwrap();
        assert_eq!(engine.read_traces().unwrap().len(), 1);

        // Confounded replay cannot be approved or written back to memory.
        let confounded = engine
            .propose_change(ProposalDraft {
                component: GeneComponent::C8,
                title: "Noisy hook tweak".to_string(),
                rationale: "Seemed faster".to_string(),
                target_path: "c8/hook.toml".to_string(),
                unified_diff: "+timeout_ms = 200".to_string(),
                quantified_goal: "Reduce timeouts".to_string(),
                parent_cas_hash: "a".repeat(64),
                candidate_cas_hash: None,
                replay: ShadowReplayComparison {
                    baseline_pass_rate: 0.70,
                    candidate_pass_rate: 0.90,
                    sample_count: 10,
                    external_confounders_detected: true,
                    effect_reproducible: true,
                },
                requested_lane: None,
                kill_date_days: Some(14),
            })
            .unwrap();
        assert_eq!(confounded.proposal.verdict, AttributionVerdict::Confounded);
        assert!(!confounded.can_writeback_memory());
        assert!(engine
            .approve_proposal(&confounded.proposal.proposal_id, None, "operator", None)
            .is_err());

        // Attributed C1 always-on proposal requesting Open lane is upgraded to Guarded.
        let attributed = engine
            .propose_change(ProposalDraft {
                component: GeneComponent::C1,
                title: "Tighten GenUI reminder".to_string(),
                rationale: "Zero missed cards across 20 runs".to_string(),
                target_path: "c1/role.md".to_string(),
                unified_diff: "+Always emit Tier 1 card".to_string(),
                quantified_goal: "100% GenUI emission".to_string(),
                parent_cas_hash: "a".repeat(64),
                candidate_cas_hash: Some("b".repeat(64)),
                replay: ShadowReplayComparison {
                    baseline_pass_rate: 0.80,
                    candidate_pass_rate: 0.98,
                    sample_count: 20,
                    external_confounders_detected: false,
                    effect_reproducible: true,
                },
                requested_lane: Some(ApprovalLane::Open),
                kill_date_days: Some(14),
            })
            .unwrap();
        assert_eq!(attributed.proposal.lane, ApprovalLane::Guarded);
        assert_eq!(attributed.proposal.verdict, AttributionVerdict::Attributed);
        assert!(attributed.can_writeback_memory());

        // Mismatched diff_sha256 is rejected.
        assert!(engine
            .approve_proposal(
                &attributed.proposal.proposal_id,
                Some("wrong-hash"),
                "operator",
                None
            )
            .is_err());

        // Matching diff_sha256 approves cleanly.
        let approved = engine
            .approve_proposal(
                &attributed.proposal.proposal_id,
                Some(&attributed.diff_sha256),
                "operator",
                Some("reviewed diff".to_string()),
            )
            .unwrap();
        assert_eq!(approved.status, ProposalStatus::Approved);

        // Polish & Prune retires proposals past Kill Date.
        let future = Utc::now() + Duration::days(30);
        let report = engine.polish_and_prune(future).unwrap();
        assert!(report.pruned_ids.contains(&attributed.proposal.proposal_id));
    }

    #[test]
    fn revert_telemetry_triggers_step_down_on_breach_and_uptick() {
        let now = Utc::now();
        let make = |i: usize, reverted: bool| AppliedOutcome {
            outcome_id: format!("o-{i}"),
            proposal_id: format!("p-{i}"),
            component: GeneComponent::C7,
            reverted,
            recorded_at: now,
            note: None,
        };

        // 10 changes: first 5 clean (0%), next 5 have 2 reverts (40%) -> overall 20% > 15% cap.
        let outcomes = vec![
            make(1, false),
            make(2, false),
            make(3, false),
            make(4, false),
            make(5, false),
            make(6, false),
            make(7, true),
            make(8, false),
            make(9, true),
            make(10, false),
        ];
        let telemetry = RevertTelemetry::new(0.15, 10, outcomes);
        let report = telemetry.evaluate(ApprovalLane::Guarded);
        assert!(report.step_down_triggered);
        assert!(report.trend_rising);
        assert_eq!(report.recommended_lane, ApprovalLane::Closed);
        assert!(report.alert.is_some());
    }

    #[test]
    fn impossible_registry_roundtrips_and_identifies_prunable_crutches() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("IMPOSSIBLE.md");
        let mut reg = ImpossibleRegistry::load(&path).unwrap();
        reg.upsert(ImpossibleEntry {
            id: "IMP-01".to_string(),
            title: "Strict JSON schema without retry scaffold".to_string(),
            model_baseline: "baseline-v1".to_string(),
            failure_symptom: "Drops nested enum tags on complex schemas".to_string(),
            crutch_asset_path: Some("c7/json_repair_crutch.sh".to_string()),
            status: ImpossibleStatus::StillImpossible,
            last_checked_at: Utc::now(),
        })
        .unwrap();

        let crutch = reg
            .mark_solvable("IMP-01", "frontier-v2")
            .unwrap()
            .expect("crutch path");
        assert_eq!(crutch, "c7/json_repair_crutch.sh");
        assert_eq!(reg.crutch_removal_candidates().len(), 1);

        // Reload from disk and verify roundtrip fidelity.
        let mut reloaded = ImpossibleRegistry::load(&path).unwrap();
        assert_eq!(reloaded.entries().len(), 1);
        assert_eq!(
            reloaded.entries()[0].status,
            ImpossibleStatus::NewlySolvable
        );

        reloaded.mark_crutch_removed("IMP-01").unwrap();
        assert!(reloaded.crutch_removal_candidates().is_empty());
    }

    #[test]
    fn closed_lane_blocks_approval_and_outcome_telemetry_persists_step_down() {
        let tmp = tempdir().unwrap();
        let engine =
            EvolutionEngine::open(tmp.path().join("evolution"), EvolutionConfig::default())
                .expect("open engine");
        let closed = engine
            .propose_change(ProposalDraft {
                component: GeneComponent::C8,
                title: "Modify signing boundary".to_string(),
                rationale: "Hardening".to_string(),
                target_path: "c8/signing.toml".to_string(),
                unified_diff: "+strict = true".to_string(),
                quantified_goal: "Zero unsigned payloads".to_string(),
                parent_cas_hash: "a".repeat(64),
                candidate_cas_hash: None,
                replay: ShadowReplayComparison {
                    baseline_pass_rate: 0.8,
                    candidate_pass_rate: 0.95,
                    sample_count: 10,
                    external_confounders_detected: false,
                    effect_reproducible: true,
                },
                requested_lane: Some(ApprovalLane::Closed),
                kill_date_days: Some(14),
            })
            .unwrap();
        assert!(matches!(
            engine.approve_proposal(&closed.proposal.proposal_id, None, "op", None),
            Err(CoreError::ProposalBlocked { .. })
        ));

        for i in 0..4 {
            let _ = engine
                .record_applied_outcome(format!("p-{i}"), GeneComponent::C7, i == 3, None)
                .unwrap();
        }
        let report = engine.revert_telemetry_report(10).unwrap();
        assert!(report.step_down_triggered);
        assert_eq!(report.recommended_lane, ApprovalLane::Closed);
    }

    #[test]
    fn attribution_gate_boundary_invariants() {
        // Confounder always dominates even with strong reproducible lift.
        assert_eq!(
            evaluate_attribution(&ShadowReplayComparison {
                baseline_pass_rate: 0.50,
                candidate_pass_rate: 0.99,
                sample_count: 100,
                external_confounders_detected: true,
                effect_reproducible: true,
            }),
            AttributionVerdict::Confounded
        );

        // Zero samples, equal pass rate, negative delta, or non-reproducible -> NoEntry.
        for cmp in [
            ShadowReplayComparison {
                baseline_pass_rate: 0.50,
                candidate_pass_rate: 0.80,
                sample_count: 0,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            ShadowReplayComparison {
                baseline_pass_rate: 0.80,
                candidate_pass_rate: 0.80,
                sample_count: 10,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            ShadowReplayComparison {
                baseline_pass_rate: 0.85,
                candidate_pass_rate: 0.80,
                sample_count: 10,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            ShadowReplayComparison {
                baseline_pass_rate: 0.70,
                candidate_pass_rate: 0.90,
                sample_count: 10,
                external_confounders_detected: false,
                effect_reproducible: false,
            },
        ] {
            assert_eq!(evaluate_attribution(&cmp), AttributionVerdict::NoEntry);
        }
    }

    #[test]
    fn always_on_proposal_never_downgrades_to_open_and_clamps_kill_date() {
        let tmp = tempdir().unwrap();
        let engine = EvolutionEngine::open(tmp.path().join("ev"), EvolutionConfig::default())
            .expect("open engine");

        for comp in [
            GeneComponent::C1,
            GeneComponent::C2,
            GeneComponent::C3,
            GeneComponent::C4,
        ] {
            let rec = engine
                .propose_change(ProposalDraft {
                    component: comp,
                    title: "always-on guard test".to_string(),
                    rationale: "verify blast-radius floor".to_string(),
                    target_path: "c1/role.md".to_string(),
                    unified_diff: "+line".to_string(),
                    quantified_goal: "delta > 0".to_string(),
                    parent_cas_hash: "a".repeat(64),
                    candidate_cas_hash: None,
                    replay: ShadowReplayComparison {
                        baseline_pass_rate: 0.70,
                        candidate_pass_rate: 0.85,
                        sample_count: 5,
                        external_confounders_detected: false,
                        effect_reproducible: true,
                    },
                    requested_lane: Some(ApprovalLane::Open),
                    kill_date_days: Some(0),
                })
                .unwrap();

            assert_eq!(rec.proposal.lane, ApprovalLane::Guarded);
            assert!(rec.proposal.kill_date > rec.proposal.created_at);
        }
    }

    #[test]
    fn impossible_registry_escapes_pipes_and_newlines_on_roundtrip() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("IMPOSSIBLE.md");
        let mut reg = ImpossibleRegistry::load(&path).unwrap();
        reg.upsert(ImpossibleEntry {
            id: "IMP-99".to_string(),
            title: "multi|pipe\ncheck".to_string(),
            model_baseline: "baseline-v1".to_string(),
            failure_symptom: "col1 | col2\nline2".to_string(),
            crutch_asset_path: Some("scripts/crutch.sh".to_string()),
            status: ImpossibleStatus::StillImpossible,
            last_checked_at: Utc::now(),
        })
        .unwrap();

        let reloaded = ImpossibleRegistry::load(&path).unwrap();
        assert_eq!(reloaded.entries().len(), 1);
        assert_eq!(reloaded.entries()[0].id, "IMP-99");
        assert!(!reloaded.entries()[0].title.contains('\n'));
        assert!(!reloaded.entries()[0].failure_symptom.contains('\n'));
    }
}
