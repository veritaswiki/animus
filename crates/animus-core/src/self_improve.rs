//! Autonomous self-critique -> isolated git worktree patching -> 4-layer verification gates ->
//! self-PR & post-reload watchdog loop.
//!
//! All execution runs persist atomically with `0600` permissions to
//! `<profile>/evolution/self-pr-runs.json`.

mod executors;
mod publisher;
mod scanner;
mod ui_visual_gate;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AcpConfig, AttributionVerdict, EvolutionConfig, SelfCritiqueDefect, SelfImproveRequest,
    SelfImproveResponse, SelfPrRun, SelfPrStage,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::CoreError;
use crate::evolution::EvolutionEngine;
use crate::fs_util::{ensure_private_dir, sanitize_identifier, write_private_file};

pub use executors::{
    AcpHeadlessPatchExecutor, GateRunOutcome, GateRunner, MockGateRunner, MockPatchExecutor,
    PatchExecutionResult, PatchExecutor, WorkspaceGateRunner,
};
pub use publisher::{
    format_pr_evidence_card, format_pr_evidence_card_with_visual_audit, GhPrPublisher,
    MockPrPublisher, PrPublisher, PublishedPr,
};
pub use scanner::{SelfCritiqueInput, SelfCritiqueScanner};
pub use ui_visual_gate::{
    extract_diff_changed_paths, format_ui_visual_audit_section, touches_ui_surface,
    validate_ui_visual_audit, validate_ui_visual_audit_v2, UiVisualAuditEvidence,
    APPROVED_TOP_TIER_REVIEWER_MODELS, MAX_UI_VISUAL_AUDIT_ROUNDS, REQUIRED_UI_LOCALES,
    REQUIRED_UI_THEMES, REQUIRED_UI_VIEWPORTS,
};

/// Filename for persisted autonomous self-PR execution runs inside `<profile>/evolution/`.
pub const SELF_PR_RUNS_FILENAME: &str = "self-pr-runs.json";

/// Default post-reload revert-rate regression delta triggering automatic rollback (`+5.0%`).
pub const DEFAULT_WATCHDOG_REVERT_THRESHOLD: f64 = 0.05;

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelfPrRunsFile {
    version: u32,
    #[serde(default)]
    runs: Vec<SelfPrRun>,
}

/// Persistent `0600` store of [`SelfPrRun`] records under `<profile>/evolution/self-pr-runs.json`.
#[derive(Debug, Clone)]
pub struct SelfPrRunStore {
    path: PathBuf,
    runs: Vec<SelfPrRun>,
}

impl SelfPrRunStore {
    /// Opens or initializes the self-PR runs store under `evolution_dir`.
    pub fn open(evolution_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let dir = evolution_dir.as_ref();
        ensure_private_dir(dir)?;
        let path = dir.join(SELF_PR_RUNS_FILENAME);
        let runs = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            if raw.trim().is_empty() {
                Vec::new()
            } else if let Ok(file) = serde_json::from_str::<SelfPrRunsFile>(&raw) {
                file.runs
            } else {
                serde_json::from_str::<Vec<SelfPrRun>>(&raw)?
            }
        } else {
            Vec::new()
        };
        Ok(Self { path, runs })
    }

    /// Backing JSON file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lists all persisted runs sorted newest-first.
    pub fn list_runs(&self) -> Vec<SelfPrRun> {
        let mut out = self.runs.clone();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.run_id.cmp(&a.run_id))
        });
        out
    }

    /// Fetches a single run by `run_id`.
    pub fn get_run(&self, run_id: &str) -> Option<&SelfPrRun> {
        self.runs.iter().find(|r| r.run_id == run_id)
    }

    /// Inserts or updates a [`SelfPrRun`] and saves atomically (`0600`).
    pub fn upsert_run(&mut self, run: SelfPrRun) -> Result<(), CoreError> {
        if let Some(existing) = self.runs.iter_mut().find(|r| r.run_id == run.run_id) {
            *existing = run;
        } else {
            self.runs.push(run);
        }
        self.save()
    }

    /// Atomically persists runs with `0600` permissions.
    pub fn save(&self) -> Result<(), CoreError> {
        let payload = SelfPrRunsFile {
            version: 1,
            runs: self.runs.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)?;
        write_private_file(&self.path, &json)
    }
}

/// Result returned by [`SelfImproveOrchestrator::evaluate_post_reload_watchdog`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchdogEvaluation {
    pub run: SelfPrRun,
    pub auto_reverted: bool,
    pub threshold: f64,
    pub revert_rate_before: f64,
    pub revert_rate_after: f64,
    #[serde(default)]
    pub rollback_commands: Vec<String>,
}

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
        if !revert_rate_after.is_finite() || !(0.0..=1.0).contains(&revert_rate_after) {
            return Err(CoreError::MemoryError(
                "revert_rate_after must be within 0.0..=1.0".to_string(),
            ));
        }
        if !threshold.is_finite() || threshold < 0.0 {
            return Err(CoreError::MemoryError(
                "watchdog threshold must be a finite non-negative number".to_string(),
            ));
        }

        let mut store = SelfPrRunStore::open(&self.evolution_dir)?;
        let mut run = store
            .get_run(run_id)
            .ok_or_else(|| CoreError::ProposalNotFound(format!("self-PR run '{run_id}'")))?
            .clone();

        if !matches!(
            run.stage,
            SelfPrStage::AwaitingApproval
                | SelfPrStage::PrOpened
                | SelfPrStage::HotReloaded
                | SelfPrStage::AutoReverted
        ) {
            return Err(CoreError::ProposalBlocked {
                proposal_id: run.run_id.clone(),
                reason: format!(
                    "post-reload watchdog cannot evaluate run in stage {:?}",
                    run.stage
                ),
            });
        }

        run.revert_rate_after = Some(revert_rate_after);
        run.updated_at = Utc::now().to_rfc3339();

        let auto_reverted = revert_rate_after > run.revert_rate_before + threshold;
        let mut rollback_commands = Vec::new();

        if auto_reverted {
            run.stage = SelfPrStage::AutoReverted;
            rollback_commands.push(format!("animus rollback --channel {channel_name}"));
            if let Some(ref branch) = run.worktree_branch {
                rollback_commands.push(format!("git revert --no-edit {branch}"));
            }
            rollback_commands.push(format!(
                "animus hot-reload --channel {channel_name} --reason \"auto-revert {}\"",
                run.run_id
            ));
            run.summary = format!(
                "WATCHDOG AUTO-REVERT: revert_rate {:.1}% > baseline {:.1}% + {:.1}% threshold",
                revert_rate_after * 100.0,
                run.revert_rate_before * 100.0,
                threshold * 100.0
            );
        } else {
            if matches!(
                run.stage,
                SelfPrStage::AwaitingApproval | SelfPrStage::PrOpened
            ) {
                run.stage = SelfPrStage::HotReloaded;
            }
            run.summary = format!(
                "Watchdog healthy: revert_rate {:.1}% <= baseline {:.1}% + {:.1}% threshold",
                revert_rate_after * 100.0,
                run.revert_rate_before * 100.0,
                threshold * 100.0
            );
        }

        store.upsert_run(run.clone())?;
        Ok(WatchdogEvaluation {
            revert_rate_before: run.revert_rate_before,
            revert_rate_after,
            auto_reverted,
            threshold,
            rollback_commands,
            run,
        })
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
                    run.stage = SelfPrStage::PrOpened;
                    run.updated_at = Utc::now().to_rfc3339();
                    // Transition from PrOpened into Guarded Diff AwaitingApproval.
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

struct IsolatedWorktree {
    repo_root: Option<PathBuf>,
    path: PathBuf,
    is_git_worktree: bool,
}

impl IsolatedWorktree {
    async fn cleanup(&self) {
        if self.is_git_worktree {
            if let Some(ref repo) = self.repo_root {
                let _ = Command::new("git")
                    .args([
                        "-C",
                        &repo.display().to_string(),
                        "worktree",
                        "remove",
                        "--force",
                        &self.path.display().to_string(),
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        }
        if self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

async fn prepare_isolated_worktree(
    workspace_root: Option<&Path>,
    worktrees_root: &Path,
    safe_run: &str,
    branch: &str,
) -> Result<IsolatedWorktree, CoreError> {
    ensure_private_dir(worktrees_root)?;
    let wt_path = worktrees_root.join(safe_run);
    if wt_path.exists() {
        fs::remove_dir_all(&wt_path)?;
    }

    if let Some(repo) = workspace_root {
        if repo.join(".git").exists() {
            let status = Command::new("git")
                .args([
                    "-C",
                    &repo.display().to_string(),
                    "worktree",
                    "add",
                    "-b",
                    branch,
                    &wt_path.display().to_string(),
                    "HEAD",
                ])
                .stdin(Stdio::null())
                .output()
                .await?;
            if !status.status.success() {
                return Err(CoreError::MemoryError(format!(
                    "failed to create isolated git worktree '{}': {}",
                    wt_path.display(),
                    String::from_utf8_lossy(&status.stderr).trim()
                )));
            }
            return Ok(IsolatedWorktree {
                repo_root: Some(repo.to_path_buf()),
                path: wt_path,
                is_git_worktree: true,
            });
        }
    }

    ensure_private_dir(&wt_path)?;
    Ok(IsolatedWorktree {
        repo_root: workspace_root.map(Path::to_path_buf),
        path: wt_path,
        is_git_worktree: false,
    })
}

async fn collect_worktree_diff(
    worktree: &IsolatedWorktree,
    executor_diff: &str,
) -> Result<String, CoreError> {
    if worktree.is_git_worktree {
        let _ = Command::new("git")
            .args(["add", "-A"])
            .current_dir(&worktree.path)
            .stdin(Stdio::null())
            .output()
            .await?;
        let diff_out = Command::new("git")
            .args(["diff", "--cached"])
            .current_dir(&worktree.path)
            .stdin(Stdio::null())
            .output()
            .await?;
        let git_diff = String::from_utf8_lossy(&diff_out.stdout).to_string();
        if !git_diff.trim().is_empty() {
            return Ok(git_diff);
        }
    }
    Ok(executor_diff.to_string())
}

async fn commit_worktree_changes(worktree_path: &Path, message: &str) -> Result<(), CoreError> {
    let _ = Command::new("git")
        .args([
            "-c",
            "user.name=Animus Self-Improve",
            "-c",
            "user.email=evolve@example.com",
            "commit",
            "-m",
            message,
        ])
        .current_dir(worktree_path)
        .stdin(Stdio::null())
        .output()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::process::Command as StdCommand;

    use animus_protocol::{
        AcpProviderKind, DefectSeverity, DefectSource, GeneComponent, VerificationLayerKind,
    };
    use tempfile::tempdir;

    use super::*;
    use crate::evolution::{ImpossibleEntry, ImpossibleRegistry, ImpossibleStatus};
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
            "desktop/internal/uiapp/canvas.go".to_string()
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
                        "--- a/desktop/internal/uiapp/cards.go\n+++ b/desktop/internal/uiapp/cards.go\n@@ -1 +1 @@\n-old\n+new\n",
                    )
                    .with_changed_files(vec!["desktop/internal/uiapp/cards.go".to_string()])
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
                        manual_defects: vec![sample_defect_for("desktop/internal/uiapp/cards.go")],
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
