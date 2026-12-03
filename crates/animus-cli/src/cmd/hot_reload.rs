//! `animus hot-reload` subcommand triggering zero-downtime daemon config/harness/memory reload.

use animus_protocol::{ChannelSpec, HotReloadReport, HotReloadRequest};
use anyhow::Result;
use clap::Args;

use crate::cmd::daemon_client::DaemonControlClient;

#[derive(Debug, Args)]
pub struct HotReloadArgs {
    /// Human-readable audit reason for triggering zero-downtime hot reload.
    #[arg(long)]
    pub reason: Option<String>,
    /// Skip reloading `config.toml`.
    #[arg(long, default_value_t = false)]
    pub no_config: bool,
    /// Skip reloading Harness² `c1..c8` genes and hooks.
    #[arg(long, default_value_t = false)]
    pub no_harness: bool,
    /// Skip reloading cognitive memory indexes.
    #[arg(long, default_value_t = false)]
    pub no_memory: bool,
}

pub async fn run(spec: &ChannelSpec, args: HotReloadArgs, json: bool) -> Result<()> {
    let client = DaemonControlClient::from_spec(spec)?;
    let req = HotReloadRequest {
        reason: args.reason,
        reload_config: !args.no_config,
        reload_harness: !args.no_harness,
        reload_memory: !args.no_memory,
    };
    let report: HotReloadReport = client.post_json("/api/v1/hot-reload", &req).await?;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Hot Reload {} (gen={}) | components=[{}] | genes={} rules={} | agent_card_rebuilt={}",
            report.reload_id,
            report.generation,
            report.reloaded_components.join(","),
            report.active_gene_count,
            report.active_rule_count,
            report.agent_card_rebuilt
        );
        for warning in &report.warnings {
            println!("  WARN: {warning}");
        }
    }

    Ok(())
}
