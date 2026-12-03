#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;

use animus_acp::{AcpProcessConfig, AcpWarmPool};
use animus_core::profile::ProfileResolveOptions;
use animus_core::CoreRuntime;
use animus_daemon::{
    start_dual_server, validate_relay_url, DaemonState, RelayConnector, RelayConnectorConfig,
};
use animus_protocol::Channel;
use anyhow::{Context, Result};
use clap::Parser;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "animus-daemon",
    version,
    about = "Animus persistent core daemon (0600 UDS / HTTP+SSE / Control Plane MCP / ACP / A2A v1.0.1 / Cloudflare Relay)"
)]
struct Args {
    /// Explicit channel override ("dev" or "stable"). Falls back to ANIMUS_CHANNEL or "stable".
    #[arg(long)]
    channel: Option<String>,

    /// Explicit out-of-repo profile directory override (must not collide with opposite channel).
    #[arg(long)]
    profile_dir: Option<PathBuf>,

    /// Explicit TOML config file override (defaults to `<profile_dir>/config.toml`).
    #[arg(long)]
    config: Option<PathBuf>,

    /// Explicit HTTP bind address override (defaults to `config.daemon.bind_addr` / channel port).
    #[arg(long)]
    bind_addr: Option<String>,

    /// Print the resolved isolated channel specification as JSON and exit.
    #[arg(long)]
    print_spec: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let channel_override = match args.channel.as_deref() {
        Some(raw) => Some(Channel::parse(raw)?),
        None => None,
    };

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable must be set")?;

    let opts = ProfileResolveOptions {
        channel_override,
        profile_dir_override: args.profile_dir,
        repo_root_guard: None,
    };
    let runtime = CoreRuntime::load_with_config_path(&home, &opts, args.config.as_deref())?;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(runtime.config.daemon.log_level.clone())),
        )
        .init();

    if args.print_spec {
        println!("{}", serde_json::to_string_pretty(&runtime.spec)?);
        return Ok(());
    }

    let acp_cfg = AcpProcessConfig::from_channel_spec(&runtime.spec, &runtime.config.acp)?;
    let acp_pool = Arc::new(AcpWarmPool::new(acp_cfg)?);

    let state = DaemonState::from_runtime(runtime, Some(Arc::clone(&acp_pool)), args.bind_addr)?;

    let running = start_dual_server(Arc::clone(&state), &state.bind_addr).await?;

    let (relay_shutdown_tx, relay_shutdown_rx) = watch::channel(false);
    let relay_task = if state.config.a2a.enabled {
        validate_relay_url(&state.config.a2a.relay_url)?;
        let relay_cfg = RelayConnectorConfig::from_state(&state);
        let connector = RelayConnector::new(Arc::clone(&state), relay_cfg);
        Some(tokio::spawn(async move {
            connector.run_until_shutdown(relay_shutdown_rx).await;
        }))
    } else {
        None
    };

    tracing::info!(
        channel = %state.spec.channel,
        http_addr = %running.http_addr,
        uds = %running.uds_path.display(),
        key_id = %state.identity.key_id(),
        a2a_relay_enabled = state.config.a2a.enabled,
        "animus-daemon started"
    );

    tokio::signal::ctrl_c()
        .await
        .context("failed to listen for shutdown signal")?;

    tracing::info!("shutting down animus-daemon");
    let _ = relay_shutdown_tx.send(true);
    if let Some(task) = relay_task {
        let _ = task.await;
    }
    acp_pool.shutdown().await;
    running.shutdown().await;
    Ok(())
}
