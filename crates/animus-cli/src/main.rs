#![forbid(unsafe_code)]

mod cmd;

use std::path::PathBuf;

use animus_core::profile::{resolve_channel_spec, ProfileResolveOptions};
use animus_protocol::Channel;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use cmd::context::ContextCommand;
use cmd::evolve::EvolveCommand;
use cmd::hot_reload::HotReloadArgs;
use cmd::mcp::McpCommand;
use cmd::memory::MemoryCommand;
use cmd::mesh::MeshCommand;

#[derive(Debug, Parser)]
#[command(
    name = "animus",
    version,
    about = "Animus CLI: dual-channel profile governance, zero-schema-tax MCP data-plane, self-evolution, context rollover & rollback"
)]
struct Cli {
    /// Explicit channel ("dev" or "stable"). Falls back to ANIMUS_CHANNEL or "stable".
    #[arg(long, global = true)]
    channel: Option<String>,

    /// Explicit out-of-repo profile directory override (overrides ANIMUS_PROFILE_DIR).
    #[arg(long, global = true)]
    profile_dir: Option<PathBuf>,

    /// Emit machine-readable JSON output.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Audit dual-channel isolation, profile 0700/0600 permissions, `agy`, `mygo`, daemon health, and `--agent` guardrail.
    Doctor {
        /// Treat warnings (e.g. offline daemon or missing optional binary) as non-zero exit failures.
        #[arg(long)]
        strict: bool,
    },

    /// Display deterministic isolation paths, ports, sockets, service units, and macOS bundle identifiers.
    #[command(visible_alias = "channel-spec")]
    Channel,

    /// Initialize an isolated out-of-repo profile directory (`~/.animus-dev/` or `~/.animus/`) with 0700/0600 permissions.
    InitProfile {
        /// Back up and regenerate `config.toml` if it already exists.
        #[arg(long)]
        force: bool,
    },

    /// Zero-schema-tax Data-Plane MCP CLI over `0600` UDS (`animus mcp list|tools|call|serve`).
    Mcp {
        #[command(subcommand)]
        action: McpCommand,
    },

    /// Local Harness² dual-speed self-evolution governance (`list|approve|reject|prune|rollback|self-improve|runs`).
    Evolve {
        #[command(subcommand)]
        action: EvolveCommand,
    },

    /// AI-native 4-layer cognitive memory fabric (`frame|graph|recall|decay|skills`).
    Memory {
        #[command(subcommand)]
        action: MemoryCommand,
    },

    /// Cross-host multi-ACP Agent Mesh discovery and dispatch (`hosts|agents|dispatch`).
    Mesh {
        #[command(subcommand)]
        action: MeshCommand,
    },

    /// Trigger zero-downtime daemon hot reload for config, Harness² genes, and memory indexes.
    HotReload(HotReloadArgs),

    /// FreeHand four-track context commands (`rollover|meter|inspect`).
    Context {
        #[command(subcommand)]
        action: ContextCommand,
    },

    /// One-click atomic rollback for Harness² CAS gene store and/or profile `config.toml`.
    Rollback {
        /// Optional explicit SHA-256 CAS gene tree hash to restore (defaults to HEAD parent).
        #[arg(long)]
        target: Option<String>,
        /// Roll back only `config.toml` from `<profile_dir>/backups/`.
        #[arg(long, conflicts_with = "genes_only")]
        config_only: bool,
        /// Roll back only the Harness² CAS gene store.
        #[arg(long, conflicts_with = "config_only")]
        genes_only: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable must be set")?;

    let channel_override = match cli.channel {
        Some(ref raw) => Some(Channel::parse(raw)?),
        None => None,
    };

    let opts = ProfileResolveOptions {
        channel_override,
        profile_dir_override: cli.profile_dir.clone(),
        repo_root_guard: None,
    };
    let spec = resolve_channel_spec(&home, &opts)?;

    match cli.command {
        Commands::Channel => cmd::channel::run(&spec, cli.json),
        Commands::InitProfile { force } => cmd::profile::run_init_profile(&spec, force, cli.json),
        Commands::Doctor { strict } => cmd::doctor::run(&spec, strict, cli.json).await,
        Commands::Mcp { action } => cmd::mcp::run(&spec, action, cli.json).await,
        Commands::Evolve { action } => cmd::evolve::run(&spec, action, cli.json).await,
        Commands::Memory { action } => cmd::memory::run(&spec, action, cli.json),
        Commands::Mesh { action } => cmd::mesh::run(&spec, action, cli.json).await,
        Commands::HotReload(args) => cmd::hot_reload::run(&spec, args, cli.json).await,
        Commands::Context { action } => cmd::context::run(&spec, action, cli.json),
        Commands::Rollback {
            target,
            config_only,
            genes_only,
        } => cmd::rollback::run(&spec, target.as_deref(), config_only, genes_only, cli.json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v02_memory_evolve_mesh_and_hot_reload_cli_args() {
        let mem_frame = Cli::try_parse_from([
            "animus",
            "--channel",
            "dev",
            "--json",
            "memory",
            "frame",
            "--max-bytes",
            "2048",
            "--goal",
            "Ship v0.2",
        ])
        .unwrap();
        assert!(mem_frame.json);
        assert!(matches!(
            mem_frame.command,
            Commands::Memory {
                action: MemoryCommand::Frame {
                    max_bytes: 2048,
                    ..
                }
            }
        ));

        let mem_decay = Cli::try_parse_from([
            "animus",
            "memory",
            "decay",
            "--half-life",
            "14",
            "--dry-run",
        ])
        .unwrap();
        assert!(matches!(
            mem_decay.command,
            Commands::Memory {
                action: MemoryCommand::Decay { dry_run: true, .. }
            }
        ));

        let mem_skills =
            Cli::try_parse_from(["animus", "memory", "skills", "--query", "openapi"]).unwrap();
        assert!(matches!(
            mem_skills.command,
            Commands::Memory {
                action: MemoryCommand::Skills { query: Some(_), .. }
            }
        ));

        let evo_si = Cli::try_parse_from([
            "animus",
            "evolve",
            "self-improve",
            "--dry-run",
            "--provider",
            "antigravity",
            "--max-defects",
            "2",
        ])
        .unwrap();
        assert!(matches!(
            evo_si.command,
            Commands::Evolve {
                action: EvolveCommand::SelfImprove(_)
            }
        ));

        let evo_runs = Cli::try_parse_from(["animus", "evolve", "runs"]).unwrap();
        assert!(matches!(
            evo_runs.command,
            Commands::Evolve {
                action: EvolveCommand::Runs
            }
        ));

        let mesh_dispatch = Cli::try_parse_from([
            "animus",
            "mesh",
            "dispatch",
            "--host",
            "host-01",
            "--provider",
            "claude-code",
            "--action",
            "steer",
            "--prompt",
            "Keep budget under 3KB",
            "--session",
            "sess-42",
        ])
        .unwrap();
        assert!(matches!(
            mesh_dispatch.command,
            Commands::Mesh {
                action: MeshCommand::Dispatch(_)
            }
        ));

        let hr =
            Cli::try_parse_from(["animus", "hot-reload", "--reason", "apply c8 hook"]).unwrap();
        assert!(matches!(hr.command, Commands::HotReload(_)));
    }
}
