use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AcpConfig, AttributionVerdict, EvolutionConfig, SelfCritiqueDefect, SelfImproveRequest,
    SelfImproveResponse, SelfPrRun, SelfPrStage,
};
use chrono::{Duration, Utc};

use super::executors::{AcpHeadlessPatchExecutor, GateRunner, PatchExecutor, WorkspaceGateRunner};
use super::publisher::{format_pr_evidence_card_with_visual_audit, GhPrPublisher, PrPublisher};
use super::run_store::SelfPrRunStore;
use super::scanner::{SelfCritiqueInput, SelfCritiqueScanner};
use super::ui_visual_gate::{
    extract_diff_changed_paths, touches_ui_surface, validate_ui_visual_audit,
};
use super::watchdog::{evaluate_post_reload_watchdog as eval_watchdog, WatchdogEvaluation};
use super::worktree::{
    collect_worktree_diff, commit_worktree_changes, prepare_isolated_worktree, IsolatedWorktree,
};
use crate::error::CoreError;
use crate::evolution::EvolutionEngine;
use crate::fs_util::sanitize_identifier;

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

pub struct SelfImproveOrchestrator {
    evolution_dir: PathBuf,
    evolution_config: EvolutionConfig,
    worktrees_root: PathBuf,
    patch_executor: Arc<dyn PatchExecutor>,
    gate_runner: Arc<dyn GateRunner>,
    pr_publisher: Arc<dyn PrPublisher>,
}

impl SelfImproveOrchestrator {
    pub fn new(
        evolution_dir: impl AsRef<Path>,
        evolution_config: EvolutionConfig,
        acp_config: AcpConfig,
    ) -> Self {
        Self::with_components(
            evolution_dir,
            evolution_config,
            Arc::new(AcpHeadlessPatchExecutor::new(acp_config)),
            Arc::new(WorkspaceGateRunner::default()),
            Arc::new(GhPrPublisher::new("main")),
        )
    }

    pub fn with_components(
        evolution_dir: impl AsRef<Path>,
        evolution_config: EvolutionConfig,
        patch_executor: Arc<dyn PatchExecutor>,
        gate_runner: Arc<dyn GateRunner>,
        pr_publisher: Arc<dyn PrPublisher>,
    ) -> Self {
        let evolution_dir = evolution_dir.as_ref().to_path_buf();
        let worktrees_root = evolution_dir.join("worktrees");
        Self {
            evolution_dir,
            evolution_config,
            worktrees_root,
            patch_executor,
            gate_runner,
            pr_publisher,
        }
    }

    pub fn list_runs(&self) -> Result<Vec<SelfPrRun>, CoreError> {
        Ok(SelfPrRunStore::open(&self.evolution_dir)?.list_runs())
    }

    pub async fn execute(
        &self,
        req: &SelfImproveRequest,
        scan_input: &SelfCritiqueInput,
    ) -> Result<SelfImproveResponse, CoreError> {
        let engine = EvolutionEngine::open(&self.evolution_dir, self.evolution_config.clone())?;
        let all_defects = SelfCritiqueScanner::scan(scan_input, Some(&engine))?;
        let diagnosed_defects = all_defects.len();
        let selected = select_defects(all_defects, req);

        let revert_rate = engine.revert_telemetry_report(20)?.revert_rate;
        let pass_rate = compute_baseline_pass_rate(revert_rate);
        let mut runs = Vec::with_capacity(selected.len());

        for defect in selected {
            let run = self
                .execute_single_defect(req, defect, scan_input, revert_rate, pass_rate)
                .await?;
            SelfPrRunStore::open(&self.evolution_dir)?.upsert_run(run.clone())?;
            runs.push(run);
        }

        Ok(SelfImproveResponse {
            runs,
            diagnosed_defects,
            dry_run: req.dry_run,
        })
    }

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
        set_stage(&mut run, SelfPrStage::HotReloaded);
        run.summary = format!(
            "Hot-reloaded run {} and armed post-reload watchdog",
            run.run_id
        );
        store.upsert_run(run.clone())?;
        Ok(run)
    }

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
        scan_input: &SelfCritiqueInput,
        revert_rate: f64,
        pass_rate: f64,
    ) -> Result<SelfPrRun, CoreError> {
        let now = Utc::now();
        let now_rfc3339 = now.to_rfc3339();
        let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
        let run_id = format!("selfpr-{}-{seq}", now.format("%Y%m%d%H%M%S"));
        let safe_run = sanitize_identifier(&run_id, "run");
        let branch = format!("evolve/auto-{safe_run}");
        let kill_days = i64::from(self.evolution_config.default_kill_date_days.max(1));

        let mut run = SelfPrRun {
            run_id,
            created_at: now_rfc3339.clone(),
            updated_at: now_rfc3339,
            stage: SelfPrStage::Diagnosing,
            dry_run: req.dry_run,
            provider: req.provider,
            summary: format!("Diagnosed defect {}", defect.defect_id),
            defect: defect.clone(),
            worktree_branch: Some(branch.clone()),
            diff_sha256: None,
            attribution_verdict: AttributionVerdict::NoEntry,
            verification_layers: Vec::new(),
            pr_url: None,
            pr_number: None,
            kill_date: Some((now + Duration::days(kill_days)).to_rfc3339()),
            revert_rate_before: revert_rate,
            revert_rate_after: None,
            approval_challenge_id: None,
        };

        if req.dry_run {
            set_stage(&mut run, SelfPrStage::DryRunComplete);
            run.summary = format!(
                "Dry-run complete for {} ({:?}, score={:.2}); planned branch '{branch}' with 4-layer gate verification",
                defect.defect_id, defect.severity, defect.score
            );
            return Ok(run);
        }

        let wt = prepare_isolated_worktree(
            scan_input.workspace_root.as_deref(),
            &self.worktrees_root,
            &safe_run,
            &branch,
        )
        .await?;
        set_stage(&mut run, SelfPrStage::Patching);

        let patch_res = match self
            .patch_executor
            .apply_patch(&wt.path, &defect, req.provider)
            .await
        {
            Ok(res) => res,
            Err(err) => return reject_run(run, &wt, format!("Patching failed: {err}")).await,
        };

        let diff = match collect_worktree_diff(&wt, &patch_res.unified_diff).await {
            Ok(diff) => diff,
            Err(err) => {
                wt.cleanup().await;
                return Err(err);
            }
        };
        if diff.trim().is_empty() {
            return reject_run(
                run,
                &wt,
                "Rejected: patch executor produced an empty diff".into(),
            )
            .await;
        }
        run.diff_sha256 = Some(sha256_hex(diff.as_bytes()));

        set_stage(&mut run, SelfPrStage::Verifying);
        let gate_out = match self
            .gate_runner
            .run_gates(&wt.path, &defect, &diff, pass_rate)
            .await
        {
            Ok(out) => out,
            Err(err) => {
                return reject_run(run, &wt, format!("Verification failed to execute: {err}"))
                    .await;
            }
        };
        run.verification_layers = gate_out.layers;
        run.attribution_verdict = gate_out.attribution_verdict;

        if !run.all_gates_passed() {
            let failed: Vec<String> = run
                .verification_layers
                .iter()
                .filter(|l| !l.passed)
                .map(|l| format!("{:?}", l.layer))
                .collect();
            let msg = format!(
                "Rejected by verification gates (failed=[{}], verdict={:?})",
                failed.join(", "),
                run.attribution_verdict
            );
            return reject_run(run, &wt, msg).await;
        }

        let touched =
            collect_touched_paths(&patch_res.changed_files, &diff, defect.file_hint.as_deref());
        let visual_audit = patch_res
            .ui_visual_audit
            .as_ref()
            .or(scan_input.ui_visual_audit.as_ref());
        if touches_ui_surface(&touched) {
            if let Err(reason) = validate_ui_visual_audit(visual_audit) {
                return reject_run(
                    run,
                    &wt,
                    format!("Rejected by fail-closed UI visual audit gate: {reason}"),
                )
                .await;
            }
        }

        run.approval_challenge_id = Some(format!("apr-{}", run.run_id));
        if wt.is_git_worktree {
            let _ = commit_worktree_changes(&wt.path, &patch_res.commit_message).await;
        }

        run.summary = if req.auto_open_pr {
            let card = format_pr_evidence_card_with_visual_audit(&run, visual_audit);
            match self.pr_publisher.open_pr(&wt.path, &run, &card).await {
                Ok(pr) => {
                    run.pr_url = Some(pr.pr_url);
                    run.pr_number = Some(pr.pr_number);
                    format!(
                        "All 4 gates passed; PR #{} opened and awaiting Guarded Diff approval ({})",
                        pr.pr_number, patch_res.summary
                    )
                }
                Err(err) => {
                    return reject_run(run, &wt, format!("PR publication failed: {err}")).await;
                }
            }
        } else {
            format!(
                "All 4 gates passed (auto_open_pr=false); awaiting Guarded Diff approval ({})",
                patch_res.summary
            )
        };
        set_stage(&mut run, SelfPrStage::AwaitingApproval);
        wt.cleanup().await;
        Ok(run)
    }
}

fn select_defects(
    all_defects: Vec<SelfCritiqueDefect>,
    req: &SelfImproveRequest,
) -> Vec<SelfCritiqueDefect> {
    let mut iter = all_defects.into_iter();
    match req.target_defect_id.as_deref() {
        Some(id) => iter.find(|d| d.defect_id == id).into_iter().collect(),
        None => iter.take(req.max_defects.max(1)).collect(),
    }
}

fn compute_baseline_pass_rate(revert_rate: f64) -> f64 {
    if revert_rate.is_finite() {
        (1.0 - revert_rate).clamp(0.5, 0.90)
    } else {
        0.90
    }
}

fn collect_touched_paths(
    changed_files: &[String],
    unified_diff: &str,
    file_hint: Option<&str>,
) -> Vec<String> {
    let mut paths = changed_files.to_vec();
    paths.extend(extract_diff_changed_paths(unified_diff));
    if paths.is_empty() {
        paths.extend(file_hint.map(str::to_owned));
    }
    paths
}

fn set_stage(run: &mut SelfPrRun, stage: SelfPrStage) {
    run.stage = stage;
    run.updated_at = Utc::now().to_rfc3339();
}

async fn reject_run(
    mut run: SelfPrRun,
    worktree: &IsolatedWorktree,
    summary: String,
) -> Result<SelfPrRun, CoreError> {
    worktree.cleanup().await;
    set_stage(&mut run, SelfPrStage::Rejected);
    run.summary = summary;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_improve::executors::{GateRunOutcome, MockGateRunner, PatchExecutionResult};
    use crate::self_improve::publisher::PublishedPr;
    use animus_protocol::{AcpProviderKind, DefectSeverity, DefectSource};
    use async_trait::async_trait;
    use tempfile::tempdir;

    fn sample_defect(id: &str, file_hint: Option<&str>) -> SelfCritiqueDefect {
        SelfCritiqueDefect {
            defect_id: id.to_string(),
            source: DefectSource::ManualAudit,
            severity: DefectSeverity::P1,
            title: format!("Defect {id}"),
            description: format!("Description for {id}"),
            file_hint: file_hint.map(ToString::to_string),
            line_hint: Some(1),
            evidence_hash: "a".repeat(64),
            definition_of_done: "All verification gates pass".to_string(),
            recurrence_count: 1,
            score: 0.85,
        }
    }

    fn sample_run(run_id: &str, stage: SelfPrStage) -> SelfPrRun {
        let now = Utc::now().to_rfc3339();
        SelfPrRun {
            run_id: run_id.to_string(),
            created_at: now.clone(),
            updated_at: now,
            stage,
            dry_run: false,
            provider: AcpProviderKind::Antigravity,
            defect: sample_defect("d1", Some("crates/animus-core/src/lib.rs")),
            worktree_branch: Some(format!("evolve/auto-{run_id}")),
            diff_sha256: Some("b".repeat(64)),
            attribution_verdict: AttributionVerdict::Attributed,
            verification_layers: Vec::new(),
            pr_url: None,
            pr_number: None,
            kill_date: None,
            revert_rate_before: 0.0,
            revert_rate_after: None,
            approval_challenge_id: None,
            summary: "initial".to_string(),
        }
    }

    fn live_request(auto_open_pr: bool) -> SelfImproveRequest {
        SelfImproveRequest {
            dry_run: false,
            auto_open_pr,
            provider: AcpProviderKind::Antigravity,
            max_defects: 1,
            target_defect_id: None,
        }
    }

    fn single_defect_input(file_hint: Option<&str>) -> SelfCritiqueInput {
        SelfCritiqueInput {
            workspace_root: None,
            transcript_paths: Vec::new(),
            arch_check_output: None,
            manual_defects: vec![sample_defect("d1", file_hint)],
            ui_visual_audit: None,
        }
    }

    struct StubPatchExecutor {
        result: Result<PatchExecutionResult, String>,
    }

    #[async_trait]
    impl PatchExecutor for StubPatchExecutor {
        async fn apply_patch(
            &self,
            _worktree_path: &Path,
            _defect: &SelfCritiqueDefect,
            _provider: AcpProviderKind,
        ) -> Result<PatchExecutionResult, CoreError> {
            self.result.clone().map_err(CoreError::MemoryError)
        }
    }

    struct FailingGateRunner {
        message: String,
    }

    #[async_trait]
    impl GateRunner for FailingGateRunner {
        async fn run_gates(
            &self,
            _worktree_path: &Path,
            _defect: &SelfCritiqueDefect,
            _unified_diff: &str,
            _baseline_pass_rate: f64,
        ) -> Result<GateRunOutcome, CoreError> {
            Err(CoreError::MemoryError(self.message.clone()))
        }
    }

    struct StubPrPublisher {
        fail: Option<String>,
    }

    #[async_trait]
    impl PrPublisher for StubPrPublisher {
        async fn open_pr(
            &self,
            _worktree_path: &Path,
            _run: &SelfPrRun,
            evidence_card: &str,
        ) -> Result<PublishedPr, CoreError> {
            if let Some(ref msg) = self.fail {
                return Err(CoreError::MemoryError(msg.clone()));
            }
            Ok(PublishedPr {
                pr_url: "https://example.invalid/pr/42".to_string(),
                pr_number: 42,
                evidence_card: evidence_card.to_string(),
            })
        }
    }

    fn patch_ok(diff: &str, changed_files: Vec<String>) -> StubPatchExecutor {
        StubPatchExecutor {
            result: Ok(PatchExecutionResult {
                unified_diff: diff.to_string(),
                changed_files,
                commit_message: "fix: test".to_string(),
                summary: "patched".to_string(),
                ui_visual_audit: None,
            }),
        }
    }

    #[test]
    fn select_defects_filters_by_target_and_clamps_max() {
        let defects = vec![
            sample_defect("d1", None),
            sample_defect("d2", None),
            sample_defect("d3", None),
        ];
        let mut req = live_request(false);
        req.max_defects = 5;
        req.target_defect_id = Some("d2".to_string());
        let picked = select_defects(defects.clone(), &req);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].defect_id, "d2");

        req.target_defect_id = Some("missing".to_string());
        assert!(select_defects(defects.clone(), &req).is_empty());

        req.target_defect_id = None;
        req.max_defects = 0;
        let clamped = select_defects(defects.clone(), &req);
        assert_eq!(clamped.len(), 1);
        assert_eq!(clamped[0].defect_id, "d1");

        req.max_defects = 2;
        let truncated = select_defects(defects, &req);
        assert_eq!(truncated.len(), 2);
        assert_eq!(truncated[1].defect_id, "d2");
    }

    #[test]
    fn compute_baseline_pass_rate_clamps_and_guards_non_finite() {
        for (input, expected) in [(0.0, 0.90), (0.2, 0.80), (0.5, 0.50), (0.9, 0.50)] {
            assert!((compute_baseline_pass_rate(input) - expected).abs() < 1e-9);
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let rate = compute_baseline_pass_rate(bad);
            assert!(rate.is_finite() && (0.5..=0.90).contains(&rate));
        }
    }

    #[test]
    fn collect_touched_paths_combines_sources_and_falls_back_to_hint() {
        let changed = vec!["crates/animus-core/src/a.rs".to_string()];
        let diff = "diff --git a/crates/animus-core/src/b.rs b/crates/animus-core/src/b.rs\n\
                    +++ b/crates/animus-core/src/b.rs\n+let x = 1;\n";
        let paths = collect_touched_paths(&changed, diff, Some("hint.rs"));
        assert!(paths.contains(&"crates/animus-core/src/a.rs".to_string()));
        assert!(paths.contains(&"crates/animus-core/src/b.rs".to_string()));
        assert!(!paths.contains(&"hint.rs".to_string()));

        assert_eq!(
            collect_touched_paths(&[], "", Some("web/app/src/App.tsx")),
            vec!["web/app/src/App.tsx".to_string()]
        );
        assert!(collect_touched_paths(&[], "", None).is_empty());
    }

    #[test]
    fn mark_hot_reloaded_enforces_stage_transitions_and_persists() {
        let tmp = tempdir().expect("tempdir");
        let evo_dir = tmp.path().join("evolution");
        let mut store = SelfPrRunStore::open(&evo_dir).expect("open store");
        for (id, stage) in [
            ("diag", SelfPrStage::Diagnosing),
            ("rej", SelfPrStage::Rejected),
            ("dry", SelfPrStage::DryRunComplete),
            ("rev", SelfPrStage::AutoReverted),
            ("await", SelfPrStage::AwaitingApproval),
            ("pr", SelfPrStage::PrOpened),
            ("hot", SelfPrStage::HotReloaded),
        ] {
            store.upsert_run(sample_run(id, stage)).expect("upsert");
        }

        let orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(patch_ok("", Vec::new())),
            Arc::new(MockGateRunner::all_pass()),
            Arc::new(StubPrPublisher { fail: None }),
        );

        assert!(matches!(
            orch.mark_hot_reloaded("unknown"),
            Err(CoreError::ProposalNotFound(_))
        ));
        for id in ["diag", "rej", "dry", "rev"] {
            assert!(matches!(
                orch.mark_hot_reloaded(id),
                Err(CoreError::ProposalBlocked { .. })
            ));
        }
        for id in ["await", "pr", "hot"] {
            let updated = orch.mark_hot_reloaded(id).expect("valid transition");
            assert_eq!(updated.stage, SelfPrStage::HotReloaded);
            let reloaded = SelfPrRunStore::open(&evo_dir).expect("reopen");
            assert_eq!(
                reloaded.get_run(id).expect("persisted").stage,
                SelfPrStage::HotReloaded
            );
        }
    }

    #[tokio::test]
    async fn execute_rejects_empty_diff_patch_error_gate_error_and_missing_ui_audit() {
        let tmp = tempdir().expect("tempdir");
        let evo_dir = tmp.path().join("evolution");
        let diff = "diff --git a/crates/animus-core/src/lib.rs b/crates/animus-core/src/lib.rs\n\
                    +++ b/crates/animus-core/src/lib.rs\n+pub const OK: bool = true;\n";

        let empty_orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(patch_ok("  \n\t ", Vec::new())),
            Arc::new(MockGateRunner::all_pass()),
            Arc::new(StubPrPublisher { fail: None }),
        );
        let empty_resp = empty_orch
            .execute(&live_request(true), &single_defect_input(Some("README.md")))
            .await
            .expect("empty diff run");
        assert_eq!(empty_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(empty_resp.runs[0].diff_sha256.is_none());

        let patch_err_orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(StubPatchExecutor {
                result: Err("boom".to_string()),
            }),
            Arc::new(MockGateRunner::all_pass()),
            Arc::new(StubPrPublisher { fail: None }),
        );
        let patch_err_resp = patch_err_orch
            .execute(&live_request(true), &single_defect_input(Some("README.md")))
            .await
            .expect("patch err run");
        assert_eq!(patch_err_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(patch_err_resp.runs[0].summary.contains("Patching failed"));

        let gate_err_orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(patch_ok(diff, vec!["crates/animus-core/src/lib.rs".into()])),
            Arc::new(FailingGateRunner {
                message: "gate crash".to_string(),
            }),
            Arc::new(StubPrPublisher { fail: None }),
        );
        let gate_err_resp = gate_err_orch
            .execute(&live_request(true), &single_defect_input(Some("README.md")))
            .await
            .expect("gate err run");
        assert_eq!(gate_err_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(gate_err_resp.runs[0]
            .summary
            .contains("Verification failed to execute"));

        let ui_orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(patch_ok(
                "diff --git a/web/app/src/App.tsx b/web/app/src/App.tsx\n+++ b/web/app/src/App.tsx\n+export const x = 1;\n",
                vec!["web/app/src/App.tsx".into()],
            )),
            Arc::new(MockGateRunner::all_pass()),
            Arc::new(StubPrPublisher { fail: None }),
        );
        let ui_resp = ui_orch
            .execute(
                &live_request(true),
                &single_defect_input(Some("web/app/src/App.tsx")),
            )
            .await
            .expect("ui reject run");
        assert_eq!(ui_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(ui_resp.runs[0].summary.contains("UI visual audit gate"));
    }

    #[tokio::test]
    async fn execute_handles_auto_open_pr_false_and_pr_publish_failure() {
        let tmp = tempdir().expect("tempdir");
        let evo_dir = tmp.path().join("evolution");
        let diff = "diff --git a/crates/animus-core/src/lib.rs b/crates/animus-core/src/lib.rs\n\
                    +++ b/crates/animus-core/src/lib.rs\n+pub const OK: bool = true;\n";

        let no_pr_orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(patch_ok(diff, vec!["crates/animus-core/src/lib.rs".into()])),
            Arc::new(MockGateRunner::all_pass()),
            Arc::new(StubPrPublisher { fail: None }),
        );
        let no_pr_resp = no_pr_orch
            .execute(
                &live_request(false),
                &single_defect_input(Some("crates/animus-core/src/lib.rs")),
            )
            .await
            .expect("auto_open_pr=false run");
        assert_eq!(no_pr_resp.runs[0].stage, SelfPrStage::AwaitingApproval);
        assert!(no_pr_resp.runs[0].pr_url.is_none());
        assert!(no_pr_resp.runs[0].approval_challenge_id.is_some());

        let fail_pr_orch = SelfImproveOrchestrator::with_components(
            &evo_dir,
            EvolutionConfig::default(),
            Arc::new(patch_ok(diff, vec!["crates/animus-core/src/lib.rs".into()])),
            Arc::new(MockGateRunner::all_pass()),
            Arc::new(StubPrPublisher {
                fail: Some("gh error".to_string()),
            }),
        );
        let fail_pr_resp = fail_pr_orch
            .execute(
                &live_request(true),
                &single_defect_input(Some("crates/animus-core/src/lib.rs")),
            )
            .await
            .expect("pr fail run");
        assert_eq!(fail_pr_resp.runs[0].stage, SelfPrStage::Rejected);
        assert!(fail_pr_resp.runs[0]
            .summary
            .contains("PR publication failed"));
    }
}
