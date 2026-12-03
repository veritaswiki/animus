use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use animus_acp::{AcpProcessConfig, AcpWarmPool};
use animus_core::CoreRuntime;
use animus_daemon::{
    start_dual_server, validate_relay_url, DaemonState, RelayConnector, RelayConnectorConfig,
};
use animus_protocol::{Channel, ChannelSpec, ProfileConfig, ENV_ANIMUS_PROFILE_DIR};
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

    /// Explicit HTTP bind address override (defaults to channel port: 17421 dev / 17420 stable).
    #[arg(long)]
    bind_addr: Option<String>,

    /// Print the resolved isolated channel specification as JSON and exit.
    #[arg(long)]
    print_spec: bool,
}

fn load_profile_config(config_path: &PathBuf) -> Result<ProfileConfig> {
    if config_path.exists() {
        let raw = fs::read_to_string(config_path)
            .with_context(|| format!("failed to read config '{}'", config_path.display()))?;
        Ok(ProfileConfig::parse_toml(&raw)?)
    } else {
        Ok(ProfileConfig::default())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let channel = match args.channel {
        Some(raw) => Channel::parse(&raw)?,
        None => Channel::from_env()?,
    };

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable must be set")?;

    let spec = if let Some(explicit_dir) = args.profile_dir {
        ChannelSpec::ensure_isolated(channel, &home, explicit_dir)?
    } else if let Ok(env_dir) = std::env::var(ENV_ANIMUS_PROFILE_DIR) {
        if !env_dir.trim().is_empty() {
            ChannelSpec::ensure_isolated(channel, &home, env_dir)?
        } else {
            channel.spec(&home)
        }
    } else {
        channel.spec(&home)
    };

    let config_path = args.config.unwrap_or_else(|| spec.config_file.clone());
    let config = load_profile_config(&config_path)?;
    let _runtime = CoreRuntime::bootstrap(channel, &home, config.clone())?;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(config.daemon.log_level.clone())),
        )
        .init();

    if args.print_spec {
        println!("{}", serde_json::to_string_pretty(&spec)?);
        return Ok(());
    }

    let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &config.acp)?;
    let acp_pool = Arc::new(AcpWarmPool::new(acp_cfg)?);

    let state = DaemonState::new(spec.clone(), config.clone(), Some(Arc::clone(&acp_pool)))?;

    // Strict channel-isolated HTTP port default (`127.0.0.1:17421` dev vs `127.0.0.1:17420` stable).
    let bind_addr = args
        .bind_addr
        .unwrap_or_else(|| spec.http_bind_addr.clone());

    let running = start_dual_server(Arc::clone(&state), &bind_addr).await?;

    let (relay_shutdown_tx, relay_shutdown_rx) = watch::channel(false);
    let relay_task = if config.a2a.enabled {
        validate_relay_url(&config.a2a.relay_url)?;
        let relay_cfg = RelayConnectorConfig::from_state(&state);
        let connector = RelayConnector::new(Arc::clone(&state), relay_cfg);
        Some(tokio::spawn(async move {
            connector.run_until_shutdown(relay_shutdown_rx).await;
        }))
    } else {
        None
    };

    tracing::info!(
        channel = %spec.channel,
        http_addr = %running.http_addr,
        uds = %running.uds_path.display(),
        key_id = %state.identity.key_id(),
        a2a_relay_enabled = config.a2a.enabled,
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
