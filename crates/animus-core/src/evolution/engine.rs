use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::security::sha256_hex;
use animus_protocol::{ApprovalLane, EvolutionConfig, EvolutionProposal, GeneComponent};
use chrono::{DateTime, Duration, Utc};

use crate::error::CoreError;
use crate::fs_util::{
    append_jsonl_private, read_jsonl_file, set_permissions_mode, write_private_file,
    DIR_MODE_PRIVATE,
};

use super::telemetry::{RevertTelemetry, RevertTelemetryReport};
use super::types::{
    evaluate_attribution, AppliedOutcome, EvolutionTraceSample, ProposalDraft, ProposalRecord,
    ProposalStatus, PruneReport,
};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Persistent dual-speed self-evolution engine stored under `<profile_dir>/evolution/`.
#[derive(Debug, Clone)]
pub struct EvolutionEngine {
    root: PathBuf,
    config: EvolutionConfig,
}

impl EvolutionEngine {
    /// Opens or initializes an evolution store at `evolution_dir`.
    pub fn open(
        evolution_dir: impl AsRef<Path>,
        config: EvolutionConfig,
    ) -> Result<Self, CoreError> {
        let root = evolution_dir.as_ref().to_path_buf();
        let proposals_dir = root.join("proposals");
        fs::create_dir_all(&proposals_dir)?;
        set_permissions_mode(&root, DIR_MODE_PRIVATE)?;
        set_permissions_mode(&proposals_dir, DIR_MODE_PRIVATE)?;
        Ok(Self { root, config })
    }

    /// Appends a zero-rollout fast-loop trace sample.
    pub fn record_trace(&self, sample: &EvolutionTraceSample) -> Result<(), CoreError> {
        append_jsonl_private(&self.fast_traces_path(), sample)
    }

    /// Reads all captured fast-loop trace samples.
    pub fn read_traces(&self) -> Result<Vec<EvolutionTraceSample>, CoreError> {
        read_jsonl_file(&self.fast_traces_path())
    }

    /// Creates and persists a new Guarded [`EvolutionProposal`] with mandatory `Kill Date` and
    /// causal attribution verdict.
    pub fn propose_change(&self, draft: ProposalDraft) -> Result<ProposalRecord, CoreError> {
        let now = Utc::now();
        let verdict = evaluate_attribution(&draft.replay);
        let kill_days = draft
            .kill_date_days
            .unwrap_or(self.config.default_kill_date_days)
            .max(1);
        let kill_date = now + Duration::days(i64::from(kill_days));

        // Enforce blast-radius floor: always-on (c1..c4) mutations can never enter `Open`.
        let requested = draft
            .requested_lane
            .unwrap_or(self.config.default_approval_lane);
        let lane = if draft.component.is_always_on() && requested == ApprovalLane::Open {
            ApprovalLane::Guarded
        } else {
            requested
        };

        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let proposal_id = format!("ev-{}-{seq}", now.format("%Y%m%d%H%M%S"));
        let diff_sha256 = sha256_hex(draft.unified_diff.as_bytes());

        let proposal = EvolutionProposal {
            proposal_id: proposal_id.clone(),
            component: draft.component,
            title: draft.title,
            rationale: draft.rationale,
            target_path: draft.target_path,
            unified_diff: draft.unified_diff,
            lane,
            verdict,
            experimental: true,
            quantified_goal: draft.quantified_goal,
            kill_date,
            revert_rate: 0.0,
            parent_cas_hash: draft.parent_cas_hash,
            candidate_cas_hash: draft.candidate_cas_hash,
            created_at: now,
        };

        let record = ProposalRecord {
            proposal,
            status: ProposalStatus::Pending,
            diff_sha256,
            decision_note: None,
            decided_by: None,
            decided_at: None,
        };
        self.save_proposal(&record)?;
        Ok(record)
    }

    /// Loads a single proposal record by ID.
    pub fn get_proposal(&self, proposal_id: &str) -> Result<ProposalRecord, CoreError> {
        let path = self.proposal_path(proposal_id);
        if !path.exists() {
            return Err(CoreError::ProposalNotFound(proposal_id.to_string()));
        }
        let raw = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Lists proposals sorted newest-first, optionally filtered by [`ProposalStatus`].
    pub fn list_proposals(
        &self,
        filter: Option<ProposalStatus>,
    ) -> Result<Vec<ProposalRecord>, CoreError> {
        let dir = self.proposals_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut records = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let raw = fs::read_to_string(&path)?;
            let rec: ProposalRecord = serde_json::from_str(&raw)?;
            if filter.is_none() || filter == Some(rec.status) {
                records.push(rec);
            }
        }
        records.sort_by_key(|a| std::cmp::Reverse(a.proposal.created_at));
        Ok(records)
    }

    /// Approves a pending proposal after verifying blast-radius lane, causal attribution gate, and
    /// optional `expected_diff_sha256` integrity binding.
    pub fn approve_proposal(
        &self,
        proposal_id: &str,
        expected_diff_sha256: Option<&str>,
        approver: impl Into<String>,
        note: Option<String>,
    ) -> Result<ProposalRecord, CoreError> {
        let mut rec = self.get_proposal(proposal_id)?;
        if rec.status != ProposalStatus::Pending {
            return Err(CoreError::ProposalBlocked {
                proposal_id: proposal_id.to_string(),
                reason: format!("proposal status is {:?}, expected pending", rec.status),
            });
        }
        if rec.proposal.lane == ApprovalLane::Closed {
            return Err(CoreError::ProposalBlocked {
                proposal_id: proposal_id.to_string(),
                reason: "proposal is in Closed lane; automated approval is forbidden".to_string(),
            });
        }
        if !rec.proposal.is_eligible_for_memory_writeback() {
            return Err(CoreError::ProposalBlocked {
                proposal_id: proposal_id.to_string(),
                reason: format!(
                    "causal attribution verdict is {:?}; only 'attributed' proposals may be approved",
                    rec.proposal.verdict
                ),
            });
        }
        if let Some(expected) = expected_diff_sha256 {
            if rec.diff_sha256 != expected {
                return Err(CoreError::ProposalBlocked {
                    proposal_id: proposal_id.to_string(),
                    reason: format!(
                        "diff_sha256 mismatch: expected '{expected}', observed '{}'",
                        rec.diff_sha256
                    ),
                });
            }
        }

        rec.status = ProposalStatus::Approved;
        rec.decided_by = Some(approver.into());
        rec.decided_at = Some(Utc::now());
        rec.decision_note = note;
        self.save_proposal(&rec)?;
        Ok(rec)
    }

    /// Rejects a pending proposal with an explicit rationale.
    pub fn reject_proposal(
        &self,
        proposal_id: &str,
        rejector: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<ProposalRecord, CoreError> {
        let mut rec = self.get_proposal(proposal_id)?;
        if rec.status != ProposalStatus::Pending && rec.status != ProposalStatus::Approved {
            return Err(CoreError::ProposalBlocked {
                proposal_id: proposal_id.to_string(),
                reason: format!("cannot reject proposal in state {:?}", rec.status),
            });
        }
        rec.status = ProposalStatus::Rejected;
        rec.decided_by = Some(rejector.into());
        rec.decided_at = Some(Utc::now());
        rec.decision_note = Some(reason.into());
        self.save_proposal(&rec)?;
        Ok(rec)
    }

    /// Records an applied-change outcome (success or revert) and updates the proposal's observed
    /// `revert_rate` if it exists in the store.
    pub fn record_applied_outcome(
        &self,
        proposal_id: impl Into<String>,
        component: GeneComponent,
        reverted: bool,
        note: Option<String>,
    ) -> Result<RevertTelemetryReport, CoreError> {
        let proposal_id = proposal_id.into();
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let outcome = AppliedOutcome {
            outcome_id: format!("out-{}-{seq}", Utc::now().timestamp()),
            proposal_id: proposal_id.clone(),
            component,
            reverted,
            recorded_at: Utc::now(),
            note,
        };
        append_jsonl_private(&self.telemetry_path(), &outcome)?;

        if let Ok(mut rec) = self.get_proposal(&proposal_id) {
            let all = self.read_outcomes()?;
            let for_prop: Vec<&AppliedOutcome> = all
                .iter()
                .filter(|o| o.proposal_id == proposal_id)
                .collect();
            if !for_prop.is_empty() {
                let rev = for_prop.iter().filter(|o| o.reverted).count();
                rec.proposal.revert_rate = rev as f64 / for_prop.len() as f64;
                if reverted && rec.status == ProposalStatus::Applied {
                    rec.status = ProposalStatus::RolledBack;
                }
                self.save_proposal(&rec)?;
            }
        }

        self.revert_telemetry_report(20)
    }

    /// Computes a [`RevertTelemetryReport`] over the latest `window_size` applied outcomes.
    pub fn revert_telemetry_report(
        &self,
        window_size: usize,
    ) -> Result<RevertTelemetryReport, CoreError> {
        let outcomes = self.read_outcomes()?;
        let telemetry = RevertTelemetry::new(self.config.max_revert_rate, window_size, outcomes);
        Ok(telemetry.evaluate(self.config.default_approval_lane))
    }

    /// Executes `Polish & Prune`, retiring proposals whose `Kill Date` expired while still
    /// experimental or whose `revert_rate` breached `max_revert_rate`.
    pub fn polish_and_prune(&self, now: DateTime<Utc>) -> Result<PruneReport, CoreError> {
        let all = self.list_proposals(None)?;
        let mut pruned_ids = Vec::new();
        let mut retained_ids = Vec::new();
        let mut reasons = Vec::new();

        for mut rec in all {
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
                self.save_proposal(&rec)?;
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

    /// Returns the path to this profile's `IMPOSSIBLE.md` capability regression checklist.
    pub fn impossible_file_path(&self) -> PathBuf {
        self.root.join("IMPOSSIBLE.md")
    }

    fn proposals_dir(&self) -> PathBuf {
        self.root.join("proposals")
    }

    fn proposal_path(&self, proposal_id: &str) -> PathBuf {
        self.proposals_dir().join(format!("{proposal_id}.json"))
    }

    fn fast_traces_path(&self) -> PathBuf {
        self.root.join("fast_traces.jsonl")
    }

    fn telemetry_path(&self) -> PathBuf {
        self.root.join("revert_telemetry.jsonl")
    }

    fn save_proposal(&self, rec: &ProposalRecord) -> Result<(), CoreError> {
        let json = serde_json::to_string_pretty(rec)?;
        write_private_file(&self.proposal_path(&rec.proposal.proposal_id), &json)
    }

    fn read_outcomes(&self) -> Result<Vec<AppliedOutcome>, CoreError> {
        read_jsonl_file(&self.telemetry_path())
    }
}
