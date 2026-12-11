#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use animus_protocol::{ApprovalLane, EvolutionConfig, GeneComponent};
    use chrono::{Duration, Utc};
    use tempfile::tempdir;

    use super::super::engine::{validate_proposal_id, EvolutionEngine};
    use super::super::storage::MAX_PROPOSAL_FILE_BYTES;
    use super::super::types::{ProposalDraft, ProposalStatus, ShadowReplayComparison};
    use crate::error::CoreError;

    fn attributed_replay() -> ShadowReplayComparison {
        ShadowReplayComparison {
            baseline_pass_rate: 0.70,
            candidate_pass_rate: 0.90,
            sample_count: 10,
            external_confounders_detected: false,
            effect_reproducible: true,
        }
    }

    fn sample_draft(
        component: GeneComponent,
        requested_lane: Option<ApprovalLane>,
        kill_date_days: Option<u32>,
        replay: ShadowReplayComparison,
    ) -> ProposalDraft {
        ProposalDraft {
            component,
            title: "Refine prompt".to_string(),
            rationale: "Improve pass rate".to_string(),
            target_path: "c1/role.md".to_string(),
            unified_diff: "--- a\n+++ b\n".to_string(),
            quantified_goal: "+20% pass rate".to_string(),
            parent_cas_hash: "a".repeat(64),
            candidate_cas_hash: Some("b".repeat(64)),
            replay,
            requested_lane,
            kill_date_days,
        }
    }

    #[test]
    fn rejects_invalid_proposal_ids() {
        let tmp = tempdir().unwrap();
        let engine = EvolutionEngine::open(tmp.path().join("ev"), EvolutionConfig::default())
            .expect("open engine");
        let long_id = "a".repeat(129);
        for invalid in [
            "",
            ".",
            "..",
            "../escape",
            "a/b",
            "a\\b",
            "foo..bar",
            "bad id",
            "id@1",
            "ev-1\0.json",
            "ev-é",
            "\u{202e}ev",
            long_id.as_str(),
        ] {
            assert!(matches!(
                validate_proposal_id(invalid),
                Err(CoreError::ValidationFailed(_))
            ));
            assert!(matches!(
                engine.get_proposal(invalid),
                Err(CoreError::ValidationFailed(_))
            ));
            assert!(matches!(
                engine.approve_proposal(invalid, None, "op", None),
                Err(CoreError::ValidationFailed(_))
            ));
            assert!(matches!(
                engine.reject_proposal(invalid, "op", "reason"),
                Err(CoreError::ValidationFailed(_))
            ));
        }

        assert!(validate_proposal_id("ev-20260101000000-1").is_ok());
        assert!(validate_proposal_id("prop_1.v2-rc").is_ok());
        assert!(validate_proposal_id(&"a".repeat(128)).is_ok());
    }

    #[test]
    fn rejects_oversized_and_non_utf8_proposal_files() {
        let tmp = tempdir().unwrap();
        let engine = EvolutionEngine::open(tmp.path().join("ev"), EvolutionConfig::default())
            .expect("open engine");
        let path = engine.proposals_dir().join("oversized.json");
        fs::write(&path, vec![b'a'; MAX_PROPOSAL_FILE_BYTES + 1]).unwrap();

        match engine.get_proposal("oversized") {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData Io error, got {other:?}"),
        }

        match engine.list_proposals(None) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData Io error, got {other:?}"),
        }

        fs::remove_file(&path).unwrap();
        let bad_utf8 = engine.proposals_dir().join("badutf8.json");
        fs::write(&bad_utf8, [0xffu8, 0xfe, 0xfd]).unwrap();
        match engine.get_proposal("badutf8") {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData for non-UTF-8 file, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_proposal_file() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let engine = EvolutionEngine::open(tmp.path().join("ev"), EvolutionConfig::default())
            .expect("open engine");
        let outside = tmp.path().join("outside.json");
        fs::write(&outside, "{}").unwrap();
        let link = engine.proposals_dir().join("symlinked.json");
        symlink(&outside, &link).unwrap();

        match engine.get_proposal("symlinked") {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidInput),
            other => panic!("expected InvalidInput Io error, got {other:?}"),
        }

        let listed = engine.list_proposals(None).unwrap();
        assert!(listed.is_empty());
    }

    #[test]
    fn propose_change_enforces_lane_downgrade_and_kill_date_bounds() {
        let tmp = tempdir().unwrap();
        let engine =
            EvolutionEngine::open(tmp.path().join("ev"), EvolutionConfig::default()).unwrap();

        let rec = engine
            .propose_change(sample_draft(
                GeneComponent::C1,
                Some(ApprovalLane::Open),
                Some(0),
                attributed_replay(),
            ))
            .unwrap();
        assert_eq!(rec.proposal.lane, ApprovalLane::Guarded);
        assert!(rec.proposal.kill_date >= rec.proposal.created_at + Duration::hours(23));

        let overflow = engine.propose_change(sample_draft(
            GeneComponent::C6,
            Some(ApprovalLane::Open),
            Some(u32::MAX),
            attributed_replay(),
        ));
        assert!(matches!(overflow, Err(CoreError::ValidationFailed(_))));
    }

    #[test]
    fn approve_reject_outcome_and_prune_transitions_enforced() {
        let tmp = tempdir().unwrap();
        let engine =
            EvolutionEngine::open(tmp.path().join("ev"), EvolutionConfig::default()).unwrap();

        let closed = engine
            .propose_change(sample_draft(
                GeneComponent::C6,
                Some(ApprovalLane::Closed),
                Some(7),
                attributed_replay(),
            ))
            .unwrap();
        assert!(matches!(
            engine.approve_proposal(&closed.proposal.proposal_id, None, "op", None),
            Err(CoreError::ProposalBlocked { .. })
        ));

        let confounded = engine
            .propose_change(sample_draft(
                GeneComponent::C6,
                Some(ApprovalLane::Guarded),
                Some(7),
                ShadowReplayComparison {
                    external_confounders_detected: true,
                    ..attributed_replay()
                },
            ))
            .unwrap();
        assert!(matches!(
            engine.approve_proposal(&confounded.proposal.proposal_id, None, "op", None),
            Err(CoreError::ProposalBlocked { .. })
        ));

        let ok_rec = engine
            .propose_change(sample_draft(
                GeneComponent::C6,
                Some(ApprovalLane::Guarded),
                Some(2),
                attributed_replay(),
            ))
            .unwrap();
        assert!(matches!(
            engine.approve_proposal(&ok_rec.proposal.proposal_id, Some("wrong-sha"), "op", None,),
            Err(CoreError::ProposalBlocked { .. })
        ));

        let approved = engine
            .approve_proposal(
                &ok_rec.proposal.proposal_id,
                Some(&ok_rec.diff_sha256),
                "op",
                Some("lgtm".to_string()),
            )
            .unwrap();
        assert_eq!(approved.status, ProposalStatus::Approved);
        assert!(matches!(
            engine.approve_proposal(&ok_rec.proposal.proposal_id, None, "op", None),
            Err(CoreError::ProposalBlocked { .. })
        ));

        let rejected = engine
            .reject_proposal(&ok_rec.proposal.proposal_id, "op", "superseded")
            .unwrap();
        assert_eq!(rejected.status, ProposalStatus::Rejected);
        assert!(matches!(
            engine.reject_proposal(&ok_rec.proposal.proposal_id, "op", "again"),
            Err(CoreError::ProposalBlocked { .. })
        ));

        let _ = engine
            .record_applied_outcome("nonexistent-id", GeneComponent::C6, false, None)
            .unwrap();

        let report = engine
            .polish_and_prune(Utc::now() + Duration::days(30))
            .unwrap();
        assert!(report.pruned_ids.contains(&closed.proposal.proposal_id));
        assert!(!report.pruned_ids.contains(&ok_rec.proposal.proposal_id));
    }
}
