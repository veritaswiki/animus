//! End-to-end self-improvement orchestrator state machine.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AcpConfig, AttributionVerdict, EvolutionConfig, SelfCritiqueDefect, SelfImproveRequest,
    SelfImproveResponse, SelfPrRun, SelfPrStage,
};
use chrono::{Duration, Utc};

use super::executors::{
    AcpHeadlessPatchExecutor, GateRunner, PatchExecutor, WorkspaceGateRunner,
};
use super::publisher::{format_pr_evidence_card_with_visual_audit, GhPrPublisher, PrPublisher};
use super::run_store::SelfPrRunStore;
use super::scanner::{SelfCritiqueInput, SelfCritiqueScanner};
use super::ui_visual_gate::{
    extract_diff_changed_paths, touches_ui_surface, validate_ui_visual_audit,
    UiVisualAuditEvidence,
};
use super::watchdog::{evaluate_post_reload_watchdog as eval_watchdog, WatchdogEvaluation};
use super::worktree::{
    collect_worktree_diff, commit_worktree_changes, prepare_isolated_worktree,
};
use crate::error::CoreError;
use crate::evolution::EvolutionEngine;
use crate::fs_util::sanitize_identifier;

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Orchestrates the end-to-end self-improvement state machine:
/// `Diagnosing -> WorktreeCreated -> Patching -> Verifying ->
/// (PrOpened -> AwaitingApproval -> HotReloaded | AutoReverted) | DryRunComplete | Rejected`.
pub struct SelfImproveOrchestrator {
    evolution_dir: PathBuf,
    evolution_config: EvolutionConfig,
    worktrees_root: PathBuf,
    patch_executor: Arc<dyn PatchExecutor>,
    gate_runner: Arc<dyn GateRunner>,
    pr_publisher: Arc<dyn PrPublisher>,
}

impl SelfImproveOrchestrator {
    /// Creates a production orchestrator using [`AcpHeadlessPatchExecutor`],
    /// [`WorkspaceGateRunner`], and [`GhPrPublisher`].
    pub fn new(
        evolution_dir: impl AsRef<Path>,
        evolution_config: EvolutionConfig,
        acp_config: AcpConfig,
    ) -> Self {
        let evo_dir = evolution_dir.as_ref().to_path_buf();
        let worktrees_root = evo_dir.join("worktrees");
        Self {
            evolution_dir: evo_dir,
            evolution_config,
            worktrees_root,
            patch_executor: Arc::new(AcpHeadlessPatchExecutor::new(acp_config)),
            gate_runner: Arc::new(WorkspaceGateRunner::default()),
            pr_publisher: Arc::new(GhPrPublisher::new("main")),
        }
    }

    /// Creates an orchestrator with pluggable executors for testing or custom pipelines.
    pub fn with_components(
        evolution_dir: impl AsRef<Path>,
        evolution_config: EvolutionConfig,
        patch_executor: Arc<dyn PatchExecutor>,
        gate_runner: Arc<dyn GateRunner>,
        pr_publisher: Arc<dyn PrPublisher>,
    ) -> Self {
        let evo_dir = evolution_dir.as_ref().to_path_buf();
        let worktrees_root = evo_dir.join("worktrees");
        Self {
            evolution_dir: evo_dir,
            evolution_config,
            worktrees_root,
            patch_executor,
            gate_runner,
            pr_publisher,
        }
    }

    /// Lists all persisted runs from `<profile>/evolution/self-pr-runs.json`.
    pub fn list_runs(&self) -> Result<Vec<SelfPrRun>, CoreError> {
        Ok(SelfPrRunStore::open(&self.evolution_dir)?.list_runs())
    }

    /// Runs the autonomous self-critique, isolated worktree patch, 4-layer gate verification,
    /// and optional PR publication state machine.
    pub async fn execute(
        &self,
        req: &SelfImproveRequest,
        scan_input: &SelfCritiqueInput,
    ) -> Result<SelfImproveResponse, CoreError> {
        let engine = EvolutionEngine::open(&self.evolution_dir, self.evolution_config.clone())?;
        let all_defects = SelfCritiqueScanner::scan(scan_input, Some(&engine))?;
        let diagnosed_defects = all_defects.len();

        let selected: Vec<SelfCritiqueDefect> = if let Some(ref target_id) = req.target_defect_id {
            all_defects
                .into_iter()
                .filter(|d| d.defect_id == *target_id)
                .take(1)
                .collect()
        } else {
            all_defects
                .into_iter()
                .take(req.max_defects.max(1))
                .collect()
        };

        let telemetry = engine.revert_telemetry_report(20)?;
        let baseline_revert_rate = telemetry.revert_rate;
        let baseline_pass_rate = (1.0 - baseline_revert_rate).clamp(0.5, 0.90);

        let mut completed_runs = Vec::with_capacity(selected.len());

        for defect in selected {
            let run = self
                .execute_single_defect(
                    req,
                    defect,
                    scan_input.workspace_root.as_deref(),
                    scan_input.ui_visual_audit.as_ref(),
                    baseline_revert_rate,
                    baseline_pass_rate,
                )
                .await?;
            // Re-open store immediately before writing so snapshots are never held across `.await`.
            let mut store = SelfPrRunStore::open(&self.evolution_dir)?;
            store.upsert_run(run.clone())?;
            completed_runs.push(run);
        }

        Ok(SelfImproveResponse {
            runs: completed_runs,
            diagnosed_defects,
            dry_run: req.dry_run,
        })
    }

    /// Transitions an approved/PR-opened run to [`SelfPrStage::HotReloaded`].
    pub fn mark_hot_reloaded(&self, run_id: &str) -> Result<SelfPrRun, CoreError> {
        let mut store = SelfPrRunStore::open(&self.evolution_dir)?;
        let mut run = store
            .get_run(run_id)
            .ok_or_else(|| CoreError::ProposalNotFound(format!("self-PR run '{run_id}'")))?
            .clone();
        if !matches!(
            run.stage,
            SelfPrStage::PrOpened | SelfPrStage::AwaitingApproval | SelfPrStage::HotReloaded
        ) {
            return Err(CoreError::ProposalBlocked {
                proposal_id: run_id.to_string(),
                reason: format!("cannot mark run hot_reloaded from stage {:?}", run.stage),
            });
        }
        run.stage = SelfPrStage::HotReloaded;
        run.updated_at = Utc::now().to_rfc3339();
        run.summary = format!(
            "Hot-reloaded run {} and armed post-reload watchdog",
            run.run_id
        );
        store.upsert_run(run.clone())?;
        Ok(run)
    }

    /// Evaluates post-reload revert telemetry against `revert_rate_before + threshold`.
    ///
    /// When `revert_rate_after > revert_rate_before + threshold`, automatically transitions
    /// the run to [`SelfPrStage::AutoReverted`], persists the update (`0600`), and emits
    /// deterministic rollback instructions.
    pub fn evaluate_post_reload_watchdog(
        &self,
        run_id: &str,
        revert_rate_after: f64,
        threshold: f64,
        channel_name: &str,
    ) -> Result<WatchdogEvaluation, CoreError> {
        eval_watchdog(
            &self.evolution_dir,
            run_id,
            revert_rate_after,
            threshold,
            channel_name,
        )
    }

    async fn execute_single_defect(
        &self,
        req: &SelfImproveRequest,
        defect: SelfCritiqueDefect,
        workspace_root: Option<&Path>,
        input_visual_audit: Option<&UiVisualAuditEvidence>,
        baseline_revert_rate: f64,
        baseline_pass_rate: f64,
    ) -> Result<SelfPrRun, CoreError> {
        let now = Utc::now();
        let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
        let run_id = format!("selfpr-{}-{seq}", now.format("%Y%m%d%H%M%S"));
        let safe_run = sanitize_identifier(&run_id, "run");
        let branch = format!("evolve/auto-{safe_run}");
        let kill_days = i64::from(self.evolution_config.default_kill_date_days.max(1));
        let kill_date = (now + Duration::days(kill_days)).to_rfc3339();

        let mut run = SelfPrRun {
            run_id: run_id.clone(),
            created_at: now.to_rfc3339(),
            updated_at: now.to_rfc3339(),
            stage: SelfPrStage::Diagnosing,
            dry_run: req.dry_run,
            provider: req.provider,
            defect: defect.clone(),
            worktree_branch: Some(branch.clone()),
            diff_sha256: None,
            attribution_verdict: AttributionVerdict::NoEntry,
            verification_layers: Vec::new(),
            pr_url: None,
            pr_number: None,
            kill_date: Some(kill_date),
            revert_rate_before: baseline_revert_rate,
            revert_rate_after: None,
            approval_challenge_id: None,
            summary: format!("Diagnosed defect {}", defect.defect_id),
        };

        if req.dry_run {
            run.stage = SelfPrStage::DryRunComplete;
            run.updated_at = Utc::now().to_rfc3339();
            run.summary = format!(
                "Dry-run complete for {} ({:?}, score={:.2}); planned branch '{branch}' with 4-layer gate verification",
                defect.defect_id, defect.severity, defect.score
            );
            return Ok(run);
        }

        // Prepare isolated git worktree (or isolated scratch directory when workspace is non-git).
        let worktree =
            prepare_isolated_worktree(workspace_root, &self.worktrees_root, &safe_run, &branch)
                .await?;
        run.stage = SelfPrStage::WorktreeCreated;
        run.updated_at = Utc::now().to_rfc3339();

        // Stage: Patching.
        run.stage = SelfPrStage::Patching;
        run.updated_at = Utc::now().to_rfc3339();
        let patch_res = match self
            .patch_executor
            .apply_patch(&worktree.path, &defect, req.provider)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                worktree.cleanup().await;
                run.stage = SelfPrStage::Rejected;
                run.updated_at = Utc::now().to_rfc3339();
                run.summary = format!("Patching failed: {err}");
                return Ok(run);
            }
        };

        let unified_diff = collect_worktree_diff(&worktree, &patch_res.unified_diff).await?;
        if unified_diff.trim().is_empty() {
            worktree.cleanup().await;
            run.stage = SelfPrStage::Rejected;
            run.updated_at = Utc::now().to_rfc3339();
            run.summary = "Rejected: patch executor produced an empty diff".to_string();
            return Ok(run);
        }
        run.diff_sha256 = Some(sha256_hex(unified_diff.as_bytes()));

        // Stage: Verifying (all 4 mandatory layers).
        run.stage = SelfPrStage::Verifying;
        run.updated_at = Utc::now().to_rfc3339();
        let gate_out = match self
            .gate_runner
            .run_gates(&worktree.path, &defect, &unified_diff, baseline_pass_rate)
            .await
        {
            Ok(out) => out,
            Err(err) => {
                worktree.cleanup().await;
                run.stage = SelfPrStage::Rejected;
                run.updated_at = Utc::now().to_rfc3339();
                run.summary = format!("Verification failed to execute: {err}");
                return Ok(run);
            }
        };
        run.verification_layers = gate_out.layers;
        run.attribution_verdict = gate_out.attribution_verdict;

        if !run.all_gates_passed() {
            let failed_names: Vec<String> = run
                .verification_layers
                .iter()
                .filter(|l| !l.passed)
                .map(|l| format!("{:?}", l.layer))
                .collect();
            worktree.cleanup().await;
            run.stage = SelfPrStage::Rejected;
            run.updated_at = Utc::now().to_rfc3339();
            run.summary = format!(
                "Rejected by verification gates (failed=[{}], verdict={:?})",
                failed_names.join(", "),
                run.attribution_verdict
            );
            return Ok(run);
        }

        // Permanent fail-closed UI/UX visual audit gate when patch touches UI surfaces.
        let mut touched_paths = patch_res.changed_files.clone();
        touched_paths.extend(extract_diff_changed_paths(&unified_diff));
        if touched_paths.is_empty() {
            if let Some(ref hint) = defect.file_hint {
                touched_paths.push(hint.clone());
            }
        }
        let visual_audit = patch_res.ui_visual_audit.as_ref().or(input_visual_audit);
        if touches_ui_surface(&touched_paths) {
            if let Err(reason) = validate_ui_visual_audit(visual_audit) {
                worktree.cleanup().await;
                run.stage = SelfPrStage::Rejected;
                run.updated_at = Utc::now().to_rfc3339();
                run.summary = format!("Rejected by fail-closed UI visual audit gate: {reason}");
                return Ok(run);
            }
        }

        // All 4 gates (plus UI visual gate when applicable) passed AND verdict == Attributed!
        run.approval_challenge_id = Some(format!("apr-{}", run.run_id));

        if worktree.is_git_worktree {
            let _ = commit_worktree_changes(&worktree.path, &patch_res.commit_message).await;
        }

        if req.auto_open_pr {
            let evidence_card = format_pr_evidence_card_with_visual_audit(&run, visual_audit);
            match self
                .pr_publisher
                .open_pr(&worktree.path, &run, &evidence_card)
                .await
            {
                Ok(published) => {
                    run.pr_url = Some(published.pr_url);
                    run.pr_number = Some(published.pr_number);
                    run.updated_at = Utc::now().to_rfc3339();
                    // Transition directly into Guarded Diff AwaitingApproval once PR is opened.
                    run.stage = SelfPrStage::AwaitingApproval;
                    run.summary = format!(
                        "All 4 gates passed; PR #{} opened and awaiting Guarded Diff approval ({})",
                        published.pr_number, patch_res.summary
                    );
                }
                Err(err) => {
                    worktree.cleanup().await;
                    run.stage = SelfPrStage::Rejected;
                    run.updated_at = Utc::now().to_rfc3339();
                    run.summary = format!("PR publication failed: {err}");
                    return Ok(run);
                }
            }
        } else {
            run.stage = SelfPrStage::AwaitingApproval;
            run.updated_at = Utc::now().to_rfc3339();
            run.summary = format!(
                "All 4 gates passed (auto_open_pr=false); awaiting Guarded Diff approval ({})",
                patch_res.summary
            );
        }

        worktree.cleanup().await;
        Ok(run)
    }
}
