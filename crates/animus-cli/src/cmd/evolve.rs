//! `animus evolve` subcommand (local Harness² dual-speed self-evolution governance).

use animus_core::evolution::{EvolutionEngine, ProposalStatus};
use animus_core::gene_store::GeneStore;
use animus_core::profile::{evolution_dir_for, load_profile_or_default};
use animus_protocol::ChannelSpec;
use anyhow::Result;
use chrono::{Duration as ChronoDuration, Utc};
use clap::{Subcommand, ValueEnum};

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
}

pub fn run(spec: &ChannelSpec, action: EvolveCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let engine = EvolutionEngine::open(evolution_dir_for(spec), loaded.config.evolution)?;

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
                    &res.previous_hash[..12],
                    &res.restored_hash[..12],
                    res.verified_blobs
                );
            }
        }
    }
    Ok(())
}
