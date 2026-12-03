use std::path::PathBuf;

use animus_acp::build_acp_launch_spec;
use animus_core::CoreRuntime;
use animus_protocol::{Channel, ProfileConfig};
use anyhow::{Context, Result};
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "animus-daemon",
    version,
    about = "Animus persistent core daemon (UDS / HTTP2+SSE / ACP / A2A Relay)"
)]
struct Args {
    /// Explicit channel override ("dev" or "stable"). Falls back to ANIMUS_CHANNEL or "stable".
    #[arg(long)]
    channel: Option<String>,

    /// Print the resolved isolated channel specification as JSON and exit.
    #[arg(long)]
    print_spec: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let channel = match args.channel {
        Some(raw) => Channel::parse(&raw)?,
        None => Channel::from_env()?,
    };

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable must be set")?;

    let runtime = CoreRuntime::bootstrap(channel, &home, ProfileConfig::default())?;
    let launch = build_acp_launch_spec(&runtime.spec, &runtime.config.acp)?;

    if args.print_spec {
        println!("{}", serde_json::to_string_pretty(&runtime.spec)?);
        return Ok(());
    }

    tracing::info!(
        channel = %runtime.spec.channel,
        bind_addr = %runtime.spec.http_bind_addr,
        uds = %runtime.spec.uds_socket_path.display(),
        acp_binary = %launch.binary,
        "animus-daemon skeleton initialized (Stage 2 will start UDS/HTTP2+SSE & A2A Relay loops)"
    );

    Ok(())
}
