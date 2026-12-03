use std::path::PathBuf;

use animus_protocol::Channel;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "animus",
    version,
    about = "Animus CLI and Data-Plane `animus mcp` client"
)]
struct Cli {
    /// Explicit channel ("dev" or "stable").
    #[arg(long, global = true)]
    channel: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Print deterministic channel isolation paths, ports, and bundle identifiers.
    ChannelSpec,
    /// Data-plane MCP CLI stub (Stage 2 connects over 0600 UDS with zero API schema tax).
    Mcp {
        /// Sub-action such as `servers`, `tools`, or `call`.
        #[arg(default_value = "servers")]
        action: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let channel = match cli.channel {
        Some(raw) => Channel::parse(&raw)?,
        None => Channel::from_env()?,
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable must be set")?;
    let spec = channel.spec(home);

    match cli.command {
        Commands::ChannelSpec => {
            println!("{}", serde_json::to_string_pretty(&spec)?);
        }
        Commands::Mcp { action } => {
            println!(
                "{}",
                serde_json::json!({
                    "plane": "data_plane_uds",
                    "action": action,
                    "socket": spec.mcp_uds_socket_path,
                    "status": "skeleton_ready"
                })
            );
        }
    }

    Ok(())
}
