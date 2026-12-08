use std::path::{Path, PathBuf};

use animus_core::evolution::{EvolutionEngine, ProposalStatus};
use animus_core::gene_store::GeneStore;
use animus_core::profile::{evolution_dir_for, load_profile_or_default};
use animus_core::self_improve::SelfCritiqueInput;
use animus_core::CoreRuntime;
use animus_protocol::{
    AcpProviderKind, ChannelSpec, SelfImproveRequest, SelfImproveResponse,
    DEFAULT_SELF_IMPROVE_MAX_DEFECTS,
};
use anyhow::{bail, Context, Result};
use chrono::{Duration as ChronoDuration, Utc};
use clap::{Args, Subcommand, ValueEnum};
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

pub async fn run(spec: &ChannelSpec, action: EvolveCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let engine = EvolutionEngine::open(evolution_dir_for(spec), loaded.config.evolution.clone())?;
    let runtime = CoreRuntime::from_parts(loaded.spec, loaded.config)?;

    match action {
        EvolveCommand::List { status } => {
            let proposals = engine.list_proposals(status.map(Into::into))?;
            let telemetry = engine.revert_telemetry_report(20)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "proposals": proposals,
                        "revert_telemetry": telemetry,
                    }))?
                );
            } else {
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
                for rec in proposals {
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
            }
        }
        EvolveCommand::Approve {
            proposal_id,
            diff_sha256,
            approver,
            note,
        } => {
            let rec =
                engine.approve_proposal(&proposal_id, diff_sha256.as_deref(), approver, note)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!(
                    "Approved proposal {} (diff_sha256={})",
                    rec.proposal.proposal_id, rec.diff_sha256
                );
            }
        }
        EvolveCommand::Reject {
            proposal_id,
            reason,
            by,
        } => {
            let rec = engine.reject_proposal(&proposal_id, by, reason)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!("Rejected proposal {}", rec.proposal.proposal_id);
            }
        }
        EvolveCommand::Prune { days_offset } => {
            let eval_time = Utc::now() + ChronoDuration::days(days_offset);
            let report = engine.polish_and_prune(eval_time)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Polish & Prune complete: pruned={} retained={}",
                    report.pruned_ids.len(),
                    report.retained_ids.len()
                );
                for (id, reason) in &report.reasons {
                    println!("  pruned {id}: {reason}");
                }
            }
        }
        EvolveCommand::Rollback { target } => {
            let store = GeneStore::open(&spec.cas_dir)?;
            let res = store.rollback(target.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Gene store rolled back: {} -> {} ({} verified blobs)",
                    super::safe_prefix(&res.previous_hash, 12),
                    super::safe_prefix(&res.restored_hash, 12),
                    res.verified_blobs
                );
            }
        }
        EvolveCommand::SelfImprove(args) => {
            let provider = AcpProviderKind::parse(&args.provider)?;
            let effective_dry_run = if args.dry_run {
                true
            } else {
                !(args.auto_pr || args.apply)
            };
            let req = SelfImproveRequest {
                dry_run: effective_dry_run,
                auto_open_pr: args.auto_pr && !effective_dry_run,
                provider,
                max_defects: args.max_defects.max(1),
                target_defect_id: args.target_defect,
            };
            let arch_output = match args.arch_check_output {
                Some(ref p) => {
                    Some(read_regular_text_bounded(p, MAX_ARCH_CHECK_OUTPUT_BYTES).await?)
                }
                None => None,
            };
            let workspace_root = match args.workspace {
                Some(ws) => Some(ws),
                None => std::env::current_dir().ok(),
            };
            let scan_input = SelfCritiqueInput {
                workspace_root,
                transcript_paths: args.transcripts,
                arch_check_output: arch_output,
                manual_defects: Vec::new(),
                ui_visual_audit: None,
            };
            let resp = runtime.run_self_improve(&req, &scan_input).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "Self-Improve ({}) | diagnosed_defects={} | runs={}",
                    if resp.dry_run { "dry-run" } else { "live" },
                    resp.diagnosed_defects,
                    resp.runs.len()
                );
                for run in &resp.runs {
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
            }
        }
        EvolveCommand::Runs => {
            let runs = runtime.list_self_improve_runs()?;
            let resp = SelfImproveResponse {
                diagnosed_defects: runs.len(),
                dry_run: runs.first().map(|r| r.dry_run).unwrap_or(true),
                runs,
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else if resp.runs.is_empty() {
                println!("No autonomous self-improve runs recorded.");
            } else {
                println!("Self-Improve Runs ({}):", resp.runs.len());
                for run in &resp.runs {
                    let gates_ok = run.all_gates_passed();
                    let pr = run.pr_url.as_deref().unwrap_or("-");
                    println!(
                        "  {} [{:?}] gates_ok={} dry_run={} provider={} pr={} — {}",
                        run.run_id,
                        run.stage,
                        gates_ok,
                        run.dry_run,
                        run.provider,
                        pr,
                        run.defect.title
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
