//! Dual-speed self-evolution engine (Harness² + Addy Osmani governance):
//! - Fast Loop: zero-rollout trace & feedback capture (`fast_traces.jsonl`)
//! - Slow Loop proposals: Guarded [`EvolutionProposal`] generation with mandatory `Kill Date`
//! - Causal attribution gate (`attributed` | `confounded` | `no_entry`)
//! - [`RevertTelemetry`]: rolling revert-rate calculation & automatic step-down alerting
//! - `Polish & Prune`: periodic retirement of expired or high-revert assets
//! - `IMPOSSIBLE.md`: capability-boundary regression registry for safe crutch deletion

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::{
    ApprovalLane, AttributionVerdict, EvolutionConfig, EvolutionProposal, GeneComponent,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::gene_store::sha256_hex;
use crate::profile::{set_permissions_mode, write_private_file, DIR_MODE_PRIVATE};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Execution outcome captured in the zero-rollout fast loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceOutcome {
    Succeeded,
    Failed,
    Reverted,
}

/// Fast-loop trace record persisted append-only to `<evolution_dir>/fast_traces.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvolutionTraceSample {
    pub sample_id: String,
    pub session_id: String,
    pub timestamp: DateTime<Utc>,
    pub task_summary: String,
    pub outcome: TraceOutcome,
    pub rework_rounds: u8,
    #[serde(default)]
    pub failed_gates: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_feedback: Option<String>,
    pub cas_tree_hash: String,
    pub cost_tokens: u64,
}

/// Shadow-replay evaluation metrics fed into the causal attribution gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadowReplayComparison {
    pub baseline_pass_rate: f64,
    pub candidate_pass_rate: f64,
    pub sample_count: usize,
    pub external_confounders_detected: bool,
    pub effect_reproducible: bool,
}

/// Evaluates shadow-replay results into an [`AttributionVerdict`].
///
/// Strict causal attribution rules:
/// - Any detected external confounder (model drift, environment change, flaky dep) -> `Confounded`
/// - Zero samples, non-positive delta, or non-reproducible lift -> `NoEntry`
/// - Reproducible positive lift without confounders -> `Attributed`
pub fn evaluate_attribution(cmp: &ShadowReplayComparison) -> AttributionVerdict {
    if cmp.external_confounders_detected {
        return AttributionVerdict::Confounded;
    }
    if cmp.sample_count == 0
        || !cmp.effect_reproducible
        || cmp.candidate_pass_rate <= cmp.baseline_pass_rate
    {
        return AttributionVerdict::NoEntry;
    }
    AttributionVerdict::Attributed
}

/// Input draft used to generate a Guarded [`EvolutionProposal`] with mandatory `Kill Date`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalDraft {
    pub component: GeneComponent,
    pub title: String,
    pub rationale: String,
    pub target_path: String,
    pub unified_diff: String,
    pub quantified_goal: String,
    pub parent_cas_hash: String,
    pub candidate_cas_hash: Option<String>,
    pub replay: ShadowReplayComparison,
    /// Optional explicit lane request; always-on (`c1..c4`) and closed targets are upgraded safely.
    pub requested_lane: Option<ApprovalLane>,
    /// Optional explicit kill-date horizon in days (defaults to `EvolutionConfig::default_kill_date_days`).
    pub kill_date_days: Option<u32>,
}

/// Lifecycle state of an evolution proposal on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Approved,
    Rejected,
    Applied,
    Pruned,
    RolledBack,
}

/// Persistent governance record wrapping [`EvolutionProposal`] with tamper-evident `diff_sha256`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalRecord {
    pub proposal: EvolutionProposal,
    pub status: ProposalStatus,
    pub diff_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
}

impl ProposalRecord {
    /// Returns `true` only when the proposal is causally attributed and eligible for memory writeback.
    pub const fn can_writeback_memory(&self) -> bool {
        self.proposal.is_eligible_for_memory_writeback()
    }
}

/// Single applied-change outcome tracked by [`RevertTelemetry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedOutcome {
    pub outcome_id: String,
    pub proposal_id: String,
    pub component: GeneComponent,
    pub reverted: bool,
    pub recorded_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Addy Osmani primary slop-meter telemetry & automatic step-down report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevertTelemetryReport {
    pub window_size: usize,
    pub total_changes: usize,
    pub reverted_changes: usize,
    pub revert_rate: f64,
    pub threshold: f64,
    pub first_half_rate: f64,
    pub second_half_rate: f64,
    pub trend_rising: bool,
    pub step_down_triggered: bool,
    pub recommended_lane: ApprovalLane,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<String>,
}

/// Rolling revert-rate calculator with trend detection and automatic step-down alerting.
#[derive(Debug, Clone)]
pub struct RevertTelemetry {
    threshold: f64,
    window_size: usize,
    outcomes: Vec<AppliedOutcome>,
}

impl RevertTelemetry {
    /// Constructs a telemetry analyzer with `threshold` (`0.0..=1.0`) and rolling window size.
    pub fn new(threshold: f64, window_size: usize, outcomes: Vec<AppliedOutcome>) -> Self {
        Self {
            threshold,
            window_size: window_size.max(2),
            outcomes,
        }
    }

    /// Evaluates current revert rate, trend uptick, and whether to step down `current_lane`.
    pub fn evaluate(&self, current_lane: ApprovalLane) -> RevertTelemetryReport {
        let start = self.outcomes.len().saturating_sub(self.window_size);
        let slice = &self.outcomes[start..];
        let total_changes = slice.len();
        let reverted_changes = slice.iter().filter(|o| o.reverted).count();
        let revert_rate = if total_changes == 0 {
            0.0
        } else {
            reverted_changes as f64 / total_changes as f64
        };

        let (first_half_rate, second_half_rate, trend_rising) = if total_changes >= 4 {
            let mid = total_changes / 2;
            let first = &slice[..mid];
            let second = &slice[mid..];
            let r1 = first.iter().filter(|o| o.reverted).count() as f64 / first.len() as f64;
            let r2 = second.iter().filter(|o| o.reverted).count() as f64 / second.len() as f64;
            (r1, r2, r2 > r1 + 0.05)
        } else {
            (revert_rate, revert_rate, false)
        };

        let breached_cap = revert_rate > self.threshold;
        let rising_near_cap = trend_rising && revert_rate >= self.threshold * 0.75;
        let step_down_triggered = breached_cap || rising_near_cap;

        let recommended_lane = if step_down_triggered {
            step_down_lane(current_lane)
        } else {
            current_lane
        };

        let alert = if breached_cap {
            Some(format!(
                "REVERT_RATE_BREACH: {:.1}% > {:.1}% cap ({reverted_changes}/{total_changes}); stepping down lane {:?} -> {:?}",
                revert_rate * 100.0,
                self.threshold * 100.0,
                current_lane,
                recommended_lane
            ))
        } else if rising_near_cap {
            Some(format!(
                "REVERT_RATE_TREND_UPTICK: {:.1}% -> {:.1}% approaching {:.1}% cap; stepping down lane {:?} -> {:?}",
                first_half_rate * 100.0,
                second_half_rate * 100.0,
                self.threshold * 100.0,
                current_lane,
                recommended_lane
            ))
        } else {
            None
        };

        RevertTelemetryReport {
            window_size: self.window_size,
            total_changes,
            reverted_changes,
            revert_rate,
            threshold: self.threshold,
            first_half_rate,
            second_half_rate,
            trend_rising,
            step_down_triggered,
            recommended_lane,
            alert,
        }
    }
}

const fn step_down_lane(lane: ApprovalLane) -> ApprovalLane {
    match lane {
        ApprovalLane::Open => ApprovalLane::Guarded,
        ApprovalLane::Guarded | ApprovalLane::Closed => ApprovalLane::Closed,
    }
}

/// Summary produced by [`EvolutionEngine::polish_and_prune`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReport {
    pub evaluated_at: DateTime<Utc>,
    pub pruned_ids: Vec<String>,
    pub retained_ids: Vec<String>,
    pub reasons: Vec<(String, String)>,
}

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
        let path = self.fast_traces_path();
        append_jsonl(&path, sample)
    }

    /// Reads all captured fast-loop trace samples.
    pub fn read_traces(&self) -> Result<Vec<EvolutionTraceSample>, CoreError> {
        read_jsonl(&self.fast_traces_path())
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
        append_jsonl(&self.telemetry_path(), &outcome)?;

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
        read_jsonl(&self.telemetry_path())
    }
}

/// Status of an entry in `IMPOSSIBLE.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpossibleStatus {
    StillImpossible,
    NewlySolvable,
    CrutchRemoved,
}

impl ImpossibleStatus {
    fn as_tag(self) -> &'static str {
        match self {
            Self::StillImpossible => "still_impossible",
            Self::NewlySolvable => "newly_solvable",
            Self::CrutchRemoved => "crutch_removed",
        }
    }

    fn parse_tag(raw: &str) -> Self {
        match raw.trim() {
            "newly_solvable" => Self::NewlySolvable,
            "crutch_removed" => Self::CrutchRemoved,
            _ => Self::StillImpossible,
        }
    }
}

/// Single capability-boundary regression entry tracked in `IMPOSSIBLE.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpossibleEntry {
    pub id: String,
    pub title: String,
    pub model_baseline: String,
    pub failure_symptom: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crutch_asset_path: Option<String>,
    pub status: ImpossibleStatus,
    pub last_checked_at: DateTime<Utc>,
}

/// Manages `IMPOSSIBLE.md` (Addy Osmani capability-boundary regression list) so obsolete harness
/// crutches are identified and pruned whenever base models improve.
#[derive(Debug, Clone)]
pub struct ImpossibleRegistry {
    path: PathBuf,
    entries: Vec<ImpossibleEntry>,
}

impl ImpossibleRegistry {
    /// Loads `IMPOSSIBLE.md` from disk if present, or starts an empty registry bound to `path`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let path = path.as_ref().to_path_buf();
        let entries = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            parse_impossible_markdown(&raw)
        } else {
            Vec::new()
        };
        Ok(Self { path, entries })
    }

    /// Adds or replaces an entry by ID and persists `IMPOSSIBLE.md`.
    pub fn upsert(&mut self, entry: ImpossibleEntry) -> Result<(), CoreError> {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        self.save()
    }

    /// Marks a previously impossible boundary task as solvable under `new_model`, flagging any
    /// associated harness crutch as a safe-deletion candidate.
    pub fn mark_solvable(
        &mut self,
        id: &str,
        new_model: impl Into<String>,
    ) -> Result<Option<String>, CoreError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| CoreError::ProposalNotFound(format!("IMPOSSIBLE entry '{id}'")))?;
        entry.status = ImpossibleStatus::NewlySolvable;
        entry.model_baseline = new_model.into();
        entry.last_checked_at = Utc::now();
        let crutch = entry.crutch_asset_path.clone();
        self.save()?;
        Ok(crutch)
    }

    /// Records that the associated crutch asset has been safely pruned.
    pub fn mark_crutch_removed(&mut self, id: &str) -> Result<(), CoreError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| CoreError::ProposalNotFound(format!("IMPOSSIBLE entry '{id}'")))?;
        entry.status = ImpossibleStatus::CrutchRemoved;
        entry.last_checked_at = Utc::now();
        self.save()
    }

    /// Lists entries now solvable by newer models whose harness crutches can be pruned.
    pub fn crutch_removal_candidates(&self) -> Vec<&ImpossibleEntry> {
        self.entries
            .iter()
            .filter(|e| {
                e.status == ImpossibleStatus::NewlySolvable && e.crutch_asset_path.is_some()
            })
            .collect()
    }

    /// Returns all entries.
    pub fn entries(&self) -> &[ImpossibleEntry] {
        &self.entries
    }

    /// Renders and atomically saves `IMPOSSIBLE.md`.
    pub fn save(&self) -> Result<(), CoreError> {
        let md = render_impossible_markdown(&self.entries);
        write_private_file(&self.path, &md)
    }
}

fn render_impossible_markdown(entries: &[ImpossibleEntry]) -> String {
    let mut out = String::from(
        "# IMPOSSIBLE.md — Capability Boundary Regression Checklist\n\n\
         > Re-test after every base model upgrade. When an item flips to `newly_solvable`, prune its associated harness crutch.\n\n\
         | ID | Title | Model Baseline | Status | Crutch Asset | Last Checked | Failure Symptom |\n\
         |---|---|---|---|---|---|---|\n",
    );
    for e in entries {
        let crutch = e.crutch_asset_path.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            escape_cell(&e.id),
            escape_cell(&e.title),
            escape_cell(&e.model_baseline),
            e.status.as_tag(),
            escape_cell(crutch),
            e.last_checked_at.to_rfc3339(),
            escape_cell(&e.failure_symptom),
        ));
    }
    out
}

fn parse_impossible_markdown(raw: &str) -> Vec<ImpossibleEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') || trimmed.starts_with("| ID ") || trimmed.starts_with("|---")
        {
            continue;
        }
        let cols: Vec<&str> = trimmed
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.len() < 7 {
            continue;
        }
        let crutch = if cols[4] == "-" || cols[4].is_empty() {
            None
        } else {
            Some(cols[4].to_string())
        };
        let last_checked_at = DateTime::parse_from_rfc3339(cols[5])
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        entries.push(ImpossibleEntry {
            id: cols[0].to_string(),
            title: cols[1].to_string(),
            model_baseline: cols[2].to_string(),
            status: ImpossibleStatus::parse_tag(cols[3]),
            crutch_asset_path: crutch,
            last_checked_at,
            failure_symptom: cols[6].to_string(),
        });
    }
    entries
}

fn escape_cell(raw: &str) -> String {
    raw.replace('|', "/").replace('\n', " ")
}

fn append_jsonl<T: Serialize>(path: &Path, item: &T) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let line = serde_json::to_string(item)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")?;
    file.sync_all()?;
    Ok(())
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, CoreError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)?;
    let mut out = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        out.push(serde_json::from_str(line)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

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
}
