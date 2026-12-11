use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::security::sha256_hex;
use animus_protocol::sidecar::EvolutionDraft;
use animus_protocol::{ApprovalLane, EvolutionConfig, EvolutionProposal, GeneComponent};
use chrono::{DateTime, Duration, Utc};

use crate::error::CoreError;
use crate::fs_util::{
    append_jsonl_private, read_jsonl_file, set_permissions_mode, DIR_MODE_PRIVATE,
};

#[cfg(test)]
pub(crate) use super::storage::validate_proposal_id;
use super::storage::{list_proposals, load_proposal, save_proposal};
use super::telemetry::{RevertTelemetry, RevertTelemetryReport};
use super::types::{
    evaluate_attribution, AppliedOutcome, EvolutionTraceSample, ProposalDraft, ProposalRecord,
    ProposalStatus, PruneReport, ShadowReplayComparison,
};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

macro_rules! block_if {
    ($cond:expr, $id:expr, $($arg:tt)+) => {
        if $cond {
            return Err(CoreError::ProposalBlocked {
                proposal_id: $id.to_string(),
                reason: format!($($arg)+),
            });
        }
    };
}

#[derive(Debug, Clone)]
pub struct EvolutionEngine {
    root: PathBuf,
    config: EvolutionConfig,
}

impl EvolutionEngine {
    pub fn open(
        evolution_dir: impl AsRef<Path>,
        config: EvolutionConfig,
    ) -> Result<Self, CoreError> {
        let root = evolution_dir.as_ref().to_path_buf();
        for dir in [&root, &root.join("proposals")] {
            fs::create_dir_all(dir)?;
            set_permissions_mode(dir, DIR_MODE_PRIVATE)?;
        }
        Ok(Self { root, config })
    }

    pub fn record_trace(&self, sample: &EvolutionTraceSample) -> Result<(), CoreError> {
        append_jsonl_private(&self.root.join("fast_traces.jsonl"), sample)
    }

    pub fn read_traces(&self) -> Result<Vec<EvolutionTraceSample>, CoreError> {
        read_jsonl_file(&self.root.join("fast_traces.jsonl"))
    }

    pub fn propose_change(&self, draft: ProposalDraft) -> Result<ProposalRecord, CoreError> {
        let now = Utc::now();
        let kill_days = draft
            .kill_date_days
            .unwrap_or(self.config.default_kill_date_days)
            .max(1);
        let kill_date = now
            .checked_add_signed(Duration::days(i64::from(kill_days)))
            .ok_or_else(|| {
                CoreError::ValidationFailed(vec![format!(
                    "kill_date_days {kill_days} overflows timestamp range"
                )])
            })?;
        let requested = draft
            .requested_lane
            .unwrap_or(self.config.default_approval_lane);
        let lane = if draft.component.is_always_on() && requested == ApprovalLane::Open {
            ApprovalLane::Guarded
        } else {
            requested
        };
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let record = ProposalRecord {
            diff_sha256: sha256_hex(draft.unified_diff.as_bytes()),
            proposal: EvolutionProposal {
                proposal_id: format!("ev-{}-{seq}", now.format("%Y%m%d%H%M%S")),
                component: draft.component,
                title: draft.title,
                rationale: draft.rationale,
                target_path: draft.target_path,
                unified_diff: draft.unified_diff,
                lane,
                verdict: evaluate_attribution(&draft.replay),
                experimental: true,
                quantified_goal: draft.quantified_goal,
                kill_date,
                revert_rate: 0.0,
                parent_cas_hash: draft.parent_cas_hash,
                candidate_cas_hash: draft.candidate_cas_hash,
                created_at: now,
            },
            status: ProposalStatus::Pending,
            decision_note: None,
            decided_by: None,
            decided_at: None,
        };
        save_proposal(&self.root, &record)?;
        Ok(record)
    }

    pub fn get_proposal(&self, proposal_id: &str) -> Result<ProposalRecord, CoreError> {
        load_proposal(&self.root, proposal_id)
    }

    pub fn list_proposals(
        &self,
        filter: Option<ProposalStatus>,
    ) -> Result<Vec<ProposalRecord>, CoreError> {
        list_proposals(&self.root, filter)
    }

    pub fn approve_proposal(
        &self,
        proposal_id: &str,
        expected_diff_sha256: Option<&str>,
        approver: impl Into<String>,
        note: Option<String>,
    ) -> Result<ProposalRecord, CoreError> {
        let rec = self.get_proposal(proposal_id)?;
        block_if!(
            rec.status != ProposalStatus::Pending,
            proposal_id,
            "proposal status is {:?}, expected pending",
            rec.status
        );
        block_if!(
            rec.proposal.lane == ApprovalLane::Closed,
            proposal_id,
            "proposal is in Closed lane; automated approval is forbidden"
        );
        block_if!(
            !rec.proposal.is_eligible_for_memory_writeback(),
            proposal_id,
            "causal attribution verdict is {:?}; only 'attributed' proposals may be approved",
            rec.proposal.verdict
        );
        if let Some(expected) = expected_diff_sha256 {
            block_if!(
                rec.diff_sha256 != expected,
                proposal_id,
                "diff_sha256 mismatch: expected '{expected}', observed '{}'",
                rec.diff_sha256
            );
        }
        self.record_decision(rec, ProposalStatus::Approved, approver.into(), note)
    }

    pub fn reject_proposal(
        &self,
        proposal_id: &str,
        rejector: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<ProposalRecord, CoreError> {
        let rec = self.get_proposal(proposal_id)?;
        block_if!(
            !matches!(
                rec.status,
                ProposalStatus::Pending | ProposalStatus::Approved
            ),
            proposal_id,
            "cannot reject proposal in state {:?}",
            rec.status
        );
        self.record_decision(
            rec,
            ProposalStatus::Rejected,
            rejector.into(),
            Some(reason.into()),
        )
    }

    pub fn record_applied_outcome(
        &self,
        proposal_id: impl Into<String>,
        component: GeneComponent,
        reverted: bool,
        note: Option<String>,
    ) -> Result<RevertTelemetryReport, CoreError> {
        let proposal_id = proposal_id.into();
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let telemetry_path = self.root.join("revert_telemetry.jsonl");
        append_jsonl_private(
            &telemetry_path,
            &AppliedOutcome {
                outcome_id: format!("out-{}-{seq}", Utc::now().timestamp()),
                proposal_id: proposal_id.clone(),
                component,
                reverted,
                recorded_at: Utc::now(),
                note,
            },
        )?;

        if let Ok(mut rec) = self.get_proposal(&proposal_id) {
            let all: Vec<AppliedOutcome> = read_jsonl_file(&telemetry_path)?;
            let (total, rev) = all
                .iter()
                .filter(|o| o.proposal_id == proposal_id)
                .fold((0usize, 0usize), |(t, r), o| {
                    (t + 1, r + usize::from(o.reverted))
                });
            if total > 0 {
                rec.proposal.revert_rate = rev as f64 / total as f64;
                if reverted && rec.status == ProposalStatus::Applied {
                    rec.status = ProposalStatus::RolledBack;
                }
                save_proposal(&self.root, &rec)?;
            }
        }
        self.revert_telemetry_report(20)
    }

    pub fn revert_telemetry_report(
        &self,
        window_size: usize,
    ) -> Result<RevertTelemetryReport, CoreError> {
        let outcomes = read_jsonl_file(&self.root.join("revert_telemetry.jsonl"))?;
        Ok(
            RevertTelemetry::new(self.config.max_revert_rate, window_size, outcomes)
                .evaluate(self.config.default_approval_lane),
        )
    }

    pub fn polish_and_prune(&self, now: DateTime<Utc>) -> Result<PruneReport, CoreError> {
        let (mut pruned_ids, mut retained_ids, mut reasons) = (Vec::new(), Vec::new(), Vec::new());

        for mut rec in self.list_proposals(None)? {
            if matches!(
                rec.status,
                ProposalStatus::Pruned | ProposalStatus::Rejected
            ) {
                continue;
            }
            if rec
                .proposal
                .requires_prune(now, self.config.max_revert_rate)
            {
                let reason = if rec.proposal.revert_rate > self.config.max_revert_rate {
                    format!(
                        "revert_rate {:.2} > max {:.2}",
                        rec.proposal.revert_rate, self.config.max_revert_rate
                    )
                } else {
                    format!(
                        "kill_date {} expired while experimental",
                        rec.proposal.kill_date
                    )
                };
                rec.status = ProposalStatus::Pruned;
                rec.decision_note = Some(reason.clone());
                rec.decided_at = Some(now);
                save_proposal(&self.root, &rec)?;
                reasons.push((rec.proposal.proposal_id.clone(), reason));
                pruned_ids.push(rec.proposal.proposal_id);
            } else {
                retained_ids.push(rec.proposal.proposal_id);
            }
        }

        Ok(PruneReport {
            evaluated_at: now,
            pruned_ids,
            retained_ids,
            reasons,
        })
    }

    pub fn impossible_file_path(&self) -> PathBuf {
        self.root.join("IMPOSSIBLE.md")
    }

    pub fn promote_friction_draft(
        &self,
        draft: &EvolutionDraft,
    ) -> Result<ProposalRecord, CoreError> {
        let ttl_ms = draft.kill_date_ms.saturating_sub(draft.created_at_ms);
        let kill_days = ((ttl_ms / 86_400_000) as u32).max(1);
        let lane = if draft.lane == ApprovalLane::Open {
            ApprovalLane::Guarded
        } else {
            draft.lane
        };
        let proposal_draft = ProposalDraft {
            component: draft.component,
            title: draft.title.clone(),
            rationale: draft.rationale.clone(),
            target_path: draft.target_path.clone(),
            unified_diff: draft.deterministic_rule.clone(),
            quantified_goal: format!(
                "eliminate repeated friction '{}' ({} occurrences)",
                draft.friction_key, draft.occurrence_count
            ),
            parent_cas_hash: draft.rule_sha256.clone(),
            candidate_cas_hash: Some(draft.rule_sha256.clone()),
            replay: ShadowReplayComparison {
                baseline_pass_rate: 0.0,
                candidate_pass_rate: 1.0,
                sample_count: draft.occurrence_count as usize,
                external_confounders_detected: false,
                effect_reproducible: draft.occurrence_count >= 2,
            },
            requested_lane: Some(lane),
            kill_date_days: Some(kill_days),
        };
        self.propose_change(proposal_draft)
    }

    #[cfg(test)]
    pub(super) fn proposals_dir(&self) -> PathBuf {
        self.root.join("proposals")
    }

    fn record_decision(
        &self,
        mut rec: ProposalRecord,
        status: ProposalStatus,
        actor: String,
        note: Option<String>,
    ) -> Result<ProposalRecord, CoreError> {
        rec.status = status;
        rec.decided_by = Some(actor);
        rec.decided_at = Some(Utc::now());
        rec.decision_note = note;
        save_proposal(&self.root, &rec)?;
        Ok(rec)
    }
}
