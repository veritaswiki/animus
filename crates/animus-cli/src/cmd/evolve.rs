//! `animus evolve` subcommand (local Harness² dual-speed self-evolution governance and
//! autonomous self-critique / self-PR loop).

use std::fs;
use std::path::PathBuf;

use animus_core::evolution::{EvolutionEngine, ProposalStatus};
use animus_core::gene_store::GeneStore;
use animus_core::profile::{evolution_dir_for, load_profile_or_default};
use animus_core::self_improve::SelfCritiqueInput;
use animus_core::CoreRuntime;
use animus_protocol::{
    AcpProviderKind, ChannelSpec, SelfImproveRequest, SelfImproveResponse,
    DEFAULT_SELF_IMPROVE_MAX_DEFECTS,
};
use anyhow::Result;
use chrono::{Duration as ChronoDuration, Utc};
use clap::{Args, Subcommand, ValueEnum};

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
    /// Preview diagnosis and planned branch without mutating git or opening PRs (fail-safe default).
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,
    /// Automatically push and open a pull request after all 4 verification gates pass.
    #[arg(long, default_value_t = false)]
    pub auto_pr: bool,
    /// Execute live isolated worktree patching and 4-layer gate verification without opening a PR.
    #[arg(long, default_value_t = false)]
    pub apply: bool,
    /// ACP provider used for headless patching (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`).
    #[arg(long, default_value = "antigravity")]
    pub provider: String,
    /// Maximum number of top-ranked defects to process in this cycle.
    #[arg(long, default_value_t = DEFAULT_SELF_IMPROVE_MAX_DEFECTS)]
    pub max_defects: usize,
    /// Optional explicit defect ID to target.
    #[arg(long)]
    pub target_defect: Option<String>,
    /// Optional workspace repository root (defaults to current working directory).
    #[arg(long)]
    pub workspace: Option<PathBuf>,
    /// Optional transcript.jsonl log file(s) to scan for failures and timeouts.
    #[arg(long = "transcript")]
    pub transcripts: Vec<PathBuf>,
    /// Optional path to captured `scripts/arch-check.sh` diagnostic output.
    #[arg(long)]
    pub arch_check_output: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum EvolveCommand {
    /// List self-evolution proposals and current RevertTelemetry summary.
    List {
        #[arg(long, value_enum)]
        status: Option<ProposalStatusArg>,
    },
    /// Approve a pending Guarded proposal (verifies attribution verdict and optional `diff_sha256`).
    Approve {
        proposal_id: String,
        #[arg(long)]
        diff_sha256: Option<String>,
        #[arg(long, default_value = "operator")]
        approver: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// Reject a pending proposal with an operator rationale.
    Reject {
        proposal_id: String,
        #[arg(long, default_value = "rejected by operator")]
        reason: String,
        #[arg(long, default_value = "operator")]
        by: String,
    },
    /// Execute Polish & Prune to retire expired Kill Date or high-revert-rate experimental proposals.
    Prune {
        /// Optional simulation offset in days for testing Kill Date expiration.
        #[arg(long, default_value_t = 0)]
        days_offset: i64,
    },
    /// Atomically roll back the Harness² CAS gene store to its parent or specified SHA-256 hash.
    Rollback {
        #[arg(long)]
        target: Option<String>,
    },
    /// Run autonomous self-critique -> isolated worktree patching -> 4-layer gate verification -> self-PR.
    SelfImprove(SelfImproveArgs),
    /// List persisted autonomous self-PR execution runs and verification gate summaries.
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
                Some(ref p) => Some(fs::read_to_string(p)?),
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
