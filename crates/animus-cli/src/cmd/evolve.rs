use std::path::{Path, PathBuf};

use animus_core::evolution::{EvolutionEngine, ProposalStatus};
use animus_core::gene_store::GeneStore;
use animus_core::profile::{evolution_dir_for, load_profile_or_default};
use animus_core::self_improve::SelfCritiqueInput;
use animus_core::CoreRuntime;
use animus_protocol::{
    AcpProviderKind, ChannelSpec, SelfImproveRequest, SelfImproveResponse, SelfPrRun,
    DEFAULT_SELF_IMPROVE_MAX_DEFECTS,
};
use anyhow::{bail, Context, Result};
use chrono::{Duration as ChronoDuration, Utc};
use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;
use tokio::io::AsyncReadExt;

pub const MAX_ARCH_CHECK_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

async fn read_regular_text_bounded(path: &Path, max_bytes: usize) -> Result<String> {
    let link_meta = tokio::fs::symlink_metadata(path)
        .await
        .with_context(|| format!("failed to inspect metadata for {}", path.display()))?;
    let link_type = link_meta.file_type();
    if link_type.is_symlink() {
        bail!("refusing to read symlinked file: {}", path.display());
    }
    if !link_type.is_file() {
        bail!("refusing to read non-regular file: {}", path.display());
    }

    let file = tokio::fs::File::open(path)
        .await
        .with_context(|| format!("failed to open file {}", path.display()))?;
    let open_meta = file
        .metadata()
        .await
        .with_context(|| format!("failed to inspect open file handle {}", path.display()))?;
    if !open_meta.file_type().is_file() {
        bail!(
            "refusing to read non-regular open file handle: {}",
            path.display()
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (link_meta.dev(), link_meta.ino()) != (open_meta.dev(), open_meta.ino()) {
            bail!(
                "file identity changed during open (TOCTOU detected): {}",
                path.display()
            );
        }
    }

    let limit = (max_bytes as u64).saturating_add(1);
    let mut buf = Vec::new();
    file.take(limit)
        .read_to_end(&mut buf)
        .await
        .with_context(|| format!("failed to read file {}", path.display()))?;
    if buf.len() > max_bytes {
        bail!(
            "file {} exceeds maximum allowed size of {} bytes",
            path.display(),
            max_bytes
        );
    }

    String::from_utf8(buf).with_context(|| format!("file {} is not valid UTF-8", path.display()))
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ProposalStatusArg {
    Pending,
    Approved,
    Rejected,
    Applied,
    Pruned,
    RolledBack,
}

impl From<ProposalStatusArg> for ProposalStatus {
    fn from(v: ProposalStatusArg) -> Self {
        match v {
            ProposalStatusArg::Pending => Self::Pending,
            ProposalStatusArg::Approved => Self::Approved,
            ProposalStatusArg::Rejected => Self::Rejected,
            ProposalStatusArg::Applied => Self::Applied,
            ProposalStatusArg::Pruned => Self::Pruned,
            ProposalStatusArg::RolledBack => Self::RolledBack,
        }
    }
}

#[derive(Debug, Args)]
pub struct SelfImproveArgs {
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,
    #[arg(long, default_value_t = false)]
    pub auto_pr: bool,
    #[arg(long, default_value_t = false)]
    pub apply: bool,
    #[arg(long, default_value = "antigravity")]
    pub provider: String,
    #[arg(long, default_value_t = DEFAULT_SELF_IMPROVE_MAX_DEFECTS)]
    pub max_defects: usize,
    #[arg(long)]
    pub target_defect: Option<String>,
    #[arg(long)]
    pub workspace: Option<PathBuf>,
    #[arg(long = "transcript")]
    pub transcripts: Vec<PathBuf>,
    #[arg(long)]
    pub arch_check_output: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum EvolveCommand {
    List {
        #[arg(long, value_enum)]
        status: Option<ProposalStatusArg>,
    },
    Approve {
        proposal_id: String,
        #[arg(long)]
        diff_sha256: Option<String>,
        #[arg(long, default_value = "operator")]
        approver: String,
        #[arg(long)]
        note: Option<String>,
    },
    Reject {
        proposal_id: String,
        #[arg(long, default_value = "rejected by operator")]
        reason: String,
        #[arg(long, default_value = "operator")]
        by: String,
    },
    Prune {
        #[arg(long, default_value_t = 0)]
        days_offset: i64,
    },
    Rollback {
        #[arg(long)]
        target: Option<String>,
    },
    SelfImprove(SelfImproveArgs),
    Runs,
}

fn emit_output<T: Serialize>(value: &T, json: bool, render_human: impl FnOnce(&T)) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        render_human(value);
    }
    Ok(())
}

fn build_self_improve_request(args: &SelfImproveArgs) -> Result<SelfImproveRequest> {
    let provider = AcpProviderKind::parse(&args.provider)?;
    let dry_run = args.dry_run || !(args.auto_pr || args.apply);
    Ok(SelfImproveRequest {
        dry_run,
        auto_open_pr: args.auto_pr && !dry_run,
        provider,
        max_defects: args.max_defects.max(1),
        target_defect_id: args.target_defect.clone(),
    })
}

fn build_runs_response(runs: Vec<SelfPrRun>) -> SelfImproveResponse {
    SelfImproveResponse {
        diagnosed_defects: runs.len(),
        dry_run: runs.first().map_or(true, |r| r.dry_run),
        runs,
    }
}

pub async fn run(spec: &ChannelSpec, action: EvolveCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let engine = EvolutionEngine::open(evolution_dir_for(spec), loaded.config.evolution.clone())?;
    let runtime = CoreRuntime::from_parts(loaded.spec, loaded.config)?;

    match action {
        EvolveCommand::List { status } => {
            let proposals = engine.list_proposals(status.map(Into::into))?;
            let telemetry = engine.revert_telemetry_report(20)?;
            let payload = serde_json::json!({
                "proposals": &proposals,
                "revert_telemetry": &telemetry,
            });
            emit_output(&payload, json, |_| {
                println!(
                    "Evolution Proposals ({}) | revert_rate={:.1}% (cap {:.1}%, step_down={})",
                    proposals.len(),
                    telemetry.revert_rate * 100.0,
                    telemetry.threshold * 100.0,
                    telemetry.step_down_triggered
                );
                if let Some(alert) = &telemetry.alert {
                    println!("  ALERT: {alert}");
                }
                for rec in &proposals {
                    println!(
                        "  {} [{:?}] {:?} lane={:?} verdict={:?} kill_date={} — {}",
                        rec.proposal.proposal_id,
                        rec.status,
                        rec.proposal.component,
                        rec.proposal.lane,
                        rec.proposal.verdict,
                        rec.proposal.kill_date.format("%Y-%m-%d"),
                        rec.proposal.title
                    );
                }
            })
        }
        EvolveCommand::Approve {
            proposal_id,
            diff_sha256,
            approver,
            note,
        } => {
            let rec =
                engine.approve_proposal(&proposal_id, diff_sha256.as_deref(), approver, note)?;
            emit_output(&rec, json, |r| {
                println!(
                    "Approved proposal {} (diff_sha256={})",
                    r.proposal.proposal_id, r.diff_sha256
                );
            })
        }
        EvolveCommand::Reject {
            proposal_id,
            reason,
            by,
        } => {
            let rec = engine.reject_proposal(&proposal_id, by, reason)?;
            emit_output(&rec, json, |r| {
                println!("Rejected proposal {}", r.proposal.proposal_id);
            })
        }
        EvolveCommand::Prune { days_offset } => {
            let report = engine.polish_and_prune(Utc::now() + ChronoDuration::days(days_offset))?;
            emit_output(&report, json, |r| {
                println!(
                    "Polish & Prune complete: pruned={} retained={}",
                    r.pruned_ids.len(),
                    r.retained_ids.len()
                );
                for (id, reason) in &r.reasons {
                    println!("  pruned {id}: {reason}");
                }
            })
        }
        EvolveCommand::Rollback { target } => {
            let res = GeneStore::open(&spec.cas_dir)?.rollback(target.as_deref())?;
            emit_output(&res, json, |r| {
                println!(
                    "Gene store rolled back: {} -> {} ({} verified blobs)",
                    super::safe_prefix(&r.previous_hash, 12),
                    super::safe_prefix(&r.restored_hash, 12),
                    r.verified_blobs
                );
            })
        }
        EvolveCommand::SelfImprove(args) => {
            let req = build_self_improve_request(&args)?;
            let arch_check_output = match args.arch_check_output.as_deref() {
                Some(p) => Some(read_regular_text_bounded(p, MAX_ARCH_CHECK_OUTPUT_BYTES).await?),
                None => None,
            };
            let scan_input = SelfCritiqueInput {
                workspace_root: args.workspace.or_else(|| std::env::current_dir().ok()),
                transcript_paths: args.transcripts,
                arch_check_output,
                manual_defects: Vec::new(),
                ui_visual_audit: None,
            };
            let resp = runtime.run_self_improve(&req, &scan_input).await?;
            emit_output(&resp, json, |r| {
                println!(
                    "Self-Improve ({}) | diagnosed_defects={} | runs={}",
                    if r.dry_run { "dry-run" } else { "live" },
                    r.diagnosed_defects,
                    r.runs.len()
                );
                for run in &r.runs {
                    println!(
                        "  {} [{:?}] {:?} {} ({}) — {}",
                        run.run_id,
                        run.stage,
                        run.defect.severity,
                        run.defect.defect_id,
                        run.provider,
                        run.summary
                    );
                }
            })
        }
        EvolveCommand::Runs => {
            let resp = build_runs_response(runtime.list_self_improve_runs()?);
            emit_output(&resp, json, |r| {
                if r.runs.is_empty() {
                    println!("No autonomous self-improve runs recorded.");
                    return;
                }
                println!("Self-Improve Runs ({}):", r.runs.len());
                for run in &r.runs {
                    println!(
                        "  {} [{:?}] gates_ok={} dry_run={} provider={} pr={} — {}",
                        run.run_id,
                        run.stage,
                        run.all_gates_passed(),
                        run.dry_run,
                        run.provider,
                        run.pr_url.as_deref().unwrap_or("-"),
                        run.defect.title
                    );
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::{
        AttributionVerdict, DefectSeverity, DefectSource, SelfCritiqueDefect, SelfPrStage,
    };

    fn sample_args() -> SelfImproveArgs {
        SelfImproveArgs {
            dry_run: false,
            auto_pr: false,
            apply: false,
            provider: "antigravity".to_string(),
            max_defects: DEFAULT_SELF_IMPROVE_MAX_DEFECTS,
            target_defect: None,
            workspace: None,
            transcripts: Vec::new(),
            arch_check_output: None,
        }
    }

    fn sample_run(dry_run: bool) -> SelfPrRun {
        let now = Utc::now().to_rfc3339();
        SelfPrRun {
            run_id: "selfpr-1".to_string(),
            created_at: now.clone(),
            updated_at: now,
            stage: SelfPrStage::DryRunComplete,
            dry_run,
            provider: AcpProviderKind::Antigravity,
            defect: SelfCritiqueDefect {
                defect_id: "d-1".to_string(),
                source: DefectSource::ManualAudit,
                severity: DefectSeverity::P1,
                title: "test defect".to_string(),
                description: "desc".to_string(),
                file_hint: None,
                line_hint: None,
                evidence_hash: "a".repeat(64),
                definition_of_done: "pass".to_string(),
                recurrence_count: 1,
                score: 0.5,
            },
            worktree_branch: None,
            diff_sha256: None,
            attribution_verdict: AttributionVerdict::NoEntry,
            verification_layers: Vec::new(),
            pr_url: None,
            pr_number: None,
            kill_date: None,
            revert_rate_before: 0.0,
            revert_rate_after: None,
            approval_challenge_id: None,
            summary: "ok".to_string(),
        }
    }

    #[tokio::test]
    async fn read_regular_text_bounded_reads_valid_small_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file_path = dir.path().join("arch-check.txt");
        tokio::fs::write(&file_path, "gate 1 ok\ngate 2 ok\n").await?;

        let content = read_regular_text_bounded(&file_path, 128).await?;
        assert_eq!(content, "gate 1 ok\ngate 2 ok\n");
        Ok(())
    }

    #[tokio::test]
    async fn read_regular_text_bounded_handles_empty_file_and_exact_boundary() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let empty = dir.path().join("empty.txt");
        let exact = dir.path().join("exact.txt");
        tokio::fs::write(&empty, b"").await?;
        tokio::fs::write(&exact, b"abcde").await?;

        assert_eq!(read_regular_text_bounded(&empty, 0).await?, "");
        assert_eq!(read_regular_text_bounded(&empty, 64).await?, "");
        assert_eq!(read_regular_text_bounded(&exact, 5).await?, "abcde");

        let err = read_regular_text_bounded(&exact, 0)
            .await
            .err()
            .context("expected non-empty file to exceed zero limit")?;
        assert!(err.to_string().contains("exceeds maximum allowed size"));
        Ok(())
    }

    #[tokio::test]
    async fn read_regular_text_bounded_rejects_oversized_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file_path = dir.path().join("oversized.txt");
        tokio::fs::write(&file_path, vec![b'a'; 65]).await?;

        let err = read_regular_text_bounded(&file_path, 64)
            .await
            .err()
            .context("expected oversized file to be rejected")?;
        assert!(err.to_string().contains("exceeds maximum allowed size"));
        Ok(())
    }

    #[tokio::test]
    async fn read_regular_text_bounded_rejects_invalid_utf8_directory_and_missing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bad_utf8 = dir.path().join("bad.bin");
        tokio::fs::write(&bad_utf8, [0xff, 0xfe, 0x80]).await?;
        let utf8_err = read_regular_text_bounded(&bad_utf8, 64)
            .await
            .err()
            .context("expected invalid UTF-8 to be rejected")?;
        assert!(utf8_err.to_string().contains("not valid UTF-8"));

        let subdir = dir.path().join("nested");
        tokio::fs::create_dir(&subdir).await?;
        let dir_err = read_regular_text_bounded(&subdir, 64)
            .await
            .err()
            .context("expected directory to be rejected")?;
        assert!(dir_err.to_string().contains("non-regular"));

        let missing = dir.path().join("missing.txt");
        assert!(read_regular_text_bounded(&missing, 64).await.is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_regular_text_bounded_rejects_symlink() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target_path = dir.path().join("target.txt");
        let link_path = dir.path().join("link.txt");
        tokio::fs::write(&target_path, "secret").await?;
        tokio::fs::symlink(&target_path, &link_path).await?;

        let err = read_regular_text_bounded(&link_path, 64)
            .await
            .err()
            .context("expected symlink to be rejected")?;
        assert!(err.to_string().contains("symlink"));
        Ok(())
    }

    #[test]
    fn proposal_status_arg_maps_all_variants() {
        let cases = [
            (ProposalStatusArg::Pending, ProposalStatus::Pending),
            (ProposalStatusArg::Approved, ProposalStatus::Approved),
            (ProposalStatusArg::Rejected, ProposalStatus::Rejected),
            (ProposalStatusArg::Applied, ProposalStatus::Applied),
            (ProposalStatusArg::Pruned, ProposalStatus::Pruned),
            (ProposalStatusArg::RolledBack, ProposalStatus::RolledBack),
        ];
        for (arg, expected) in cases {
            assert_eq!(ProposalStatus::from(arg), expected);
        }
    }

    #[test]
    fn build_self_improve_request_enforces_dry_run_precedence_and_clamps_defects() -> Result<()> {
        let default_req = build_self_improve_request(&sample_args())?;
        assert!(default_req.dry_run);
        assert!(!default_req.auto_open_pr);

        let mut explicit_dry = sample_args();
        explicit_dry.dry_run = true;
        explicit_dry.auto_pr = true;
        explicit_dry.apply = true;
        explicit_dry.max_defects = 0;
        let dry_req = build_self_improve_request(&explicit_dry)?;
        assert!(dry_req.dry_run);
        assert!(!dry_req.auto_open_pr);
        assert_eq!(dry_req.max_defects, 1);

        let mut apply_only = sample_args();
        apply_only.apply = true;
        let apply_req = build_self_improve_request(&apply_only)?;
        assert!(!apply_req.dry_run);
        assert!(!apply_req.auto_open_pr);

        let mut auto_pr = sample_args();
        auto_pr.auto_pr = true;
        let pr_req = build_self_improve_request(&auto_pr)?;
        assert!(!pr_req.dry_run);
        assert!(pr_req.auto_open_pr);

        let mut invalid_provider = sample_args();
        invalid_provider.provider = "unknown-provider-xyz".to_string();
        assert!(build_self_improve_request(&invalid_provider).is_err());
        Ok(())
    }

    #[test]
    fn build_runs_response_handles_empty_and_non_empty() {
        let empty = build_runs_response(Vec::new());
        assert_eq!(empty.diagnosed_defects, 0);
        assert!(empty.dry_run);
        assert!(empty.runs.is_empty());

        let live = build_runs_response(vec![sample_run(false)]);
        assert_eq!(live.diagnosed_defects, 1);
        assert!(!live.dry_run);
    }
}
