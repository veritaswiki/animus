//! `animus field` (alias `animus noema`) subcommand for Animus Polycentric Field
//! governance, Living Mitosis zero-downtime hot upgrades, and local zero-network
//! Animus Sovereign Cipher (`noema-cipher/v1`) cryptographic self-testing.

use animus_core::noema::run_cipher_selftest;
use animus_protocol::{
    ChannelSpec, LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest,
    LocusRetireResponse, LocusRole, LocusSpawnRequest, LocusSpawnResponse, MitosisUpgradeRequest,
    MitosisUpgradeRun, NoemaTopologyResponse,
};
use anyhow::{bail, Result};
use clap::{Args, Subcommand};

use crate::cmd::daemon_client::DaemonControlClient;

#[derive(Debug, Args)]
pub struct NoemaSpawnArgs {
    /// Number of parallel loci to spawn (`>= 1`).
    #[arg(long, default_value_t = 1)]
    pub count: u16,
    /// Target locus role (`fork`, `shadow`, or `standby`).
    #[arg(long, default_value = "fork")]
    pub role: String,
    /// Optional target host identifier for placement.
    #[arg(long)]
    pub host: Option<String>,
    /// Optional parent locus ID delegating lineage authority.
    #[arg(long)]
    pub parent: Option<String>,
    /// Spawn dedicated OS daemon child process(es) instead of in-process loci.
    #[arg(long)]
    pub os_process: bool,
}

#[derive(Debug, Args)]
pub struct NoemaMitosisArgs {
    /// Target Animus release version for Living Mitosis hot upgrade (e.g. `0.3.0`).
    #[arg(long)]
    pub target_version: Option<String>,
    /// Optional target host identifier for the Shadow locus.
    #[arg(long)]
    pub target_host: Option<String>,
    /// Simulate candidate primary readiness failure to verify zero-downtime rollback to Shadow.
    #[arg(long)]
    pub simulate_failure: bool,
    /// Optional audit reason recorded on the Living Mitosis upgrade run.
    #[arg(long)]
    pub reason: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum NoemaCommand {
    /// Display live Animus Polycentric Field topology, fencing epoch, and active loci.
    Topology,
    /// Spawn one or more parallel Animus loci (`fork`, `shadow`, or `standby`).
    Spawn(NoemaSpawnArgs),
    /// Promote an eligible Animus locus to active Prime sovereignty.
    Promote {
        /// Identifier of the locus to promote to Prime.
        locus_id: String,
        /// Optional audit reason for sovereignty handover.
        #[arg(long)]
        reason: Option<String>,
    },
    /// Gracefully drain and retire a non-sovereign Animus locus.
    Retire {
        /// Identifier of the locus to retire.
        locus_id: String,
        /// Optional audit reason for retiring the locus.
        #[arg(long)]
        reason: Option<String>,
    },
    /// Execute a Living Mitosis zero-downtime shadow-handover hot upgrade.
    Mitosis(NoemaMitosisArgs),
    /// Run a local zero-network Animus Sovereign Cipher (`noema-cipher/v1`) handshake,
    /// 20-round double ratchet, X25519 DH rekey, and adversarial attack-rejection self-test.
    CipherSelftest,
}

pub async fn run(spec: &ChannelSpec, action: NoemaCommand, json: bool) -> Result<()> {
    if let NoemaCommand::CipherSelftest = action {
        return run_local_cipher_selftest();
    }

    let client = DaemonControlClient::from_spec(spec)?;

    match action {
        NoemaCommand::Topology => {
            let resp: NoemaTopologyResponse = client.get_json("/api/v1/noema/topology").await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                let entity = if resp.entity_name.trim().is_empty() {
                    "Animus"
                } else {
                    resp.entity_name.as_str()
                };
                println!(
                    "{} Field {} [{}] epoch={} prime={} parallel_loci={} max_depth={}",
                    entity,
                    resp.field_root_id,
                    resp.protocol,
                    resp.current_fencing_epoch,
                    resp.prime_locus_id,
                    resp.total_parallel_loci,
                    resp.max_lineage_depth
                );
                for locus in &resp.loci {
                    println!(
                        "  {} [{}] host={} depth={} epoch={} ratchet={} sessions={} healthy={}",
                        locus.locus_id,
                        locus.role,
                        locus.host_id,
                        locus.lineage_depth,
                        locus.fencing_epoch,
                        locus.ratchet_step,
                        locus.active_sessions,
                        locus.healthy
                    );
                }
            }
        }
        NoemaCommand::Spawn(args) => {
            let role = parse_spawn_role(&args.role)?;
            let req = LocusSpawnRequest {
                count: args.count,
                role,
                target_host_id: args.host,
                parent_locus_id: args.parent,
                spawn_os_process: args.os_process,
                capabilities: None,
            };
            if let Err(err) = req.validate() {
                bail!("{err}");
            }
            let resp: LocusSpawnResponse =
                client.post_json("/api/v1/noema/loci/spawn", &req).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "Spawned {} locus/loci in field {} (epoch={}, total_active={}):",
                    resp.spawned.len(),
                    resp.field_root_id,
                    resp.fencing_epoch,
                    resp.total_active_loci
                );
                for locus in &resp.spawned {
                    println!(
                        "  {} [{}] host={} depth={}",
                        locus.locus_id, locus.role, locus.host_id, locus.lineage_depth
                    );
                }
            }
        }
        NoemaCommand::Promote { locus_id, reason } => {
            let clean_id = locus_id.trim();
            if clean_id.is_empty() {
                bail!("locus_id must not be empty");
            }
            let req = LocusPromoteRequest {
                reason,
                drain_previous_prime: true,
            };
            let path = format!("/api/v1/noema/loci/{clean_id}/promote");
            let resp: LocusPromoteResponse = client.post_json(&path, &req).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "Promoted {} to {} (lease={}, epoch={})",
                    resp.new_prime.locus_id,
                    resp.new_prime.role,
                    resp.lease.lease_id,
                    resp.lease.fencing_epoch
                );
                if let Some(ref prev) = resp.previous_prime {
                    println!("  previous_prime={} now role={}", prev.locus_id, prev.role);
                }
            }
        }
        NoemaCommand::Retire { locus_id, reason } => {
            let clean_id = locus_id.trim();
            if clean_id.is_empty() {
                bail!("locus_id must not be empty");
            }
            let req = LocusRetireRequest {
                reason,
                drain_active_sessions: true,
            };
            let path = format!("/api/v1/noema/loci/{clean_id}/retire");
            let resp: LocusRetireResponse = client.post_json(&path, &req).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "Retired {} (role={}, epoch={}, remaining_active={})",
                    resp.retired.locus_id,
                    resp.retired.role,
                    resp.fencing_epoch,
                    resp.remaining_active_loci
                );
            }
        }
        NoemaCommand::Mitosis(args) => {
            let req = MitosisUpgradeRequest {
                target_version: args.target_version,
                target_host_id: args.target_host,
                target_binary_path: None,
                simulate_candidate_failure: args.simulate_failure,
                keep_shadow_standby: true,
                reason: args.reason,
            };
            let run: MitosisUpgradeRun = client.post_json("/api/v1/noema/mitosis", &req).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&run)?);
            } else {
                println!(
                    "Mitosis {} stage={} sovereign={} epoch={}->{} dropped={} handover={}ms rolled_back={} zero_downtime={}",
                    run.run_id,
                    run.stage,
                    run.active_sovereign_locus_id,
                    run.start_epoch,
                    run.current_epoch,
                    run.dropped_requests,
                    run.handover_latency_ms,
                    run.rolled_back,
                    run.is_zero_downtime()
                );
                println!("  summary: {}", run.summary);
            }
        }
        NoemaCommand::CipherSelftest => {}
    }

    Ok(())
}

/// Runs the local zero-network Animus Sovereign Cipher (`noema-cipher/v1`) self-test and prints structured JSON.
pub fn run_local_cipher_selftest() -> Result<()> {
    let report = run_cipher_selftest()?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if !report.all_passed {
        bail!("Animus Sovereign Cipher (noema-cipher/v1) cryptographic self-test reported failure");
    }
    Ok(())
}

fn parse_spawn_role(raw: &str) -> Result<LocusRole> {
    let role = LocusRole::parse(raw)?;
    match role {
        LocusRole::Fork | LocusRole::Shadow | LocusRole::Standby => Ok(role),
        other => bail!("unsupported spawn role '{other}': expected fork, shadow, or standby"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_role_parser_accepts_fork_shadow_standby_only() {
        assert_eq!(parse_spawn_role("fork").unwrap(), LocusRole::Fork);
        assert_eq!(parse_spawn_role("shadow").unwrap(), LocusRole::Shadow);
        assert_eq!(parse_spawn_role("standby").unwrap(), LocusRole::Standby);
        assert!(parse_spawn_role("prime").is_err());
        assert!(parse_spawn_role("retired").is_err());
    }

    #[test]
    fn local_cipher_selftest_passes_and_emits_structured_json() {
        let report = run_cipher_selftest().expect("NSRP cipher selftest must pass");
        assert!(report.all_passed);
        assert_eq!(report.protocol, "noema-cipher/v1");
        assert_eq!(report.ratchet_rounds_completed, 20);
        assert!(report.dh_ratchet_rotations >= 2);
        assert_eq!(report.lineage_depth_verified, 2);
        assert_eq!(report.attacks_blocked.len(), 5);
        assert!(report.attacks_blocked.iter().all(|a| a.rejected));
        let serialized = serde_json::to_string_pretty(&report).expect("serialize report");
        let parsed: serde_json::Value = serde_json::from_str(&serialized).expect("valid JSON");
        assert_eq!(parsed["allPassed"], true);
        assert_eq!(parsed["ratchetRoundsCompleted"], 20);
    }
}
