#![forbid(unsafe_code)]

mod cmd;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use animus_core::profile::{resolve_channel_spec, ProfileResolveOptions};
use animus_protocol::Channel;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use cmd::acp::AcpCommand;
use cmd::context::ContextCommand;
use cmd::evolve::EvolveCommand;
use cmd::goal::GoalArgs;
use cmd::hot_reload::HotReloadArgs;
use cmd::mcp::McpCommand;
use cmd::memory::MemoryCommand;
use cmd::mesh::MeshCommand;
use cmd::noema::NoemaCommand;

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
    /// Run the persistent Animus core daemon (Route A Multicall entrypoint; equivalent to `animus-daemon`).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Daemon {
        /// Arguments forwarded directly to `animus-daemon` (e.g. `--channel`, `--profile-dir`, `--bind-addr`, `--print-spec`, `--help`).
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },

    /// Audit dual-channel isolation, profile 0700/0600 permissions, `agy`, `mygo`, daemon health, and `--agent` guardrail.
    Doctor {
        /// Treat warnings (e.g. offline daemon or missing optional binary) as non-zero exit failures.
        #[arg(long)]
        strict: bool,
    },

    /// Official Antigravity ACP login & isolated channel status (`login|status`).
    Acp {
        #[command(subcommand)]
        action: AcpCommand,
    },

    /// Execute an autonomous multi-turn ACP engineering goal with optional verification loop.
    Goal(GoalArgs),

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

    /// Animus Polycentric Field governance, Living Mitosis upgrades, and Sovereign Cipher self-test.
    #[command(visible_alias = "field")]
    Noema {
        #[command(subcommand)]
        action: NoemaCommand,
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

/// Returns `true` when `argv[0]` basename indicates Route A Multicall daemon invocation
/// (e.g. `animus-daemon`, `animus-daemon-dev`, `/usr/local/bin/animus-daemon`, or `.exe`).
fn is_daemon_argv0(argv0: Option<&OsStr>) -> bool {
    let Some(raw) = argv0 else {
        return false;
    };
    let Some(name) = Path::new(raw).file_name().and_then(OsStr::to_str) else {
        return false;
    };
    let normalized = name.strip_suffix(".exe").unwrap_or(name);
    matches!(normalized, "animus-daemon" | "animus-daemon-dev")
}

/// Extracts direct `animus daemon [args...]` invocation into `["animus-daemon", args...]`
/// before `Cli::parse()`, preventing global CLI flag conflicts with daemon flags such as
/// `--help`, `--version`, `--channel`, or `--profile-dir`.
fn extract_direct_daemon_subcommand_args(raw_args: &[OsString]) -> Option<Vec<OsString>> {
    if raw_args.get(1).and_then(|s| s.to_str()) != Some("daemon") {
        return None;
    }
    let mut forwarded = Vec::with_capacity(raw_args.len().saturating_sub(1));
    forwarded.push(OsString::from("animus-daemon"));
    forwarded.extend(raw_args.iter().skip(2).cloned());
    Some(forwarded)
}

/// Rebuilds `animus-daemon` argv when global flags were passed before the `daemon` subcommand
/// (e.g. `animus --channel dev --profile-dir /tmp/p daemon --print-spec`).
fn build_daemon_args_from_cli(
    channel: Option<&str>,
    profile_dir: Option<&Path>,
    trailing_args: Vec<OsString>,
) -> Vec<OsString> {
    let has_flag = |flag: &str| {
        trailing_args.iter().any(|arg| {
            arg.to_str()
                .is_some_and(|s| s == flag || s.starts_with(&format!("{flag}=")))
        })
    };

    let mut out = Vec::with_capacity(trailing_args.len() + 5);
    out.push(OsString::from("animus-daemon"));
    if let Some(ch) = channel {
        if !has_flag("--channel") {
            out.push(OsString::from("--channel"));
            out.push(OsString::from(ch));
        }
    }
    if let Some(dir) = profile_dir {
        if !has_flag("--profile-dir") {
            out.push(OsString::from("--profile-dir"));
            out.push(dir.as_os_str().to_os_string());
        }
    }
    out.extend(trailing_args);
    out
}

#[tokio::main]
async fn main() -> Result<()> {
    let raw_args: Vec<OsString> = std::env::args_os().collect();
    if is_daemon_argv0(raw_args.first().map(OsString::as_os_str)) {
        return animus_daemon::run_daemon_cli_args(raw_args).await;
    }
    if let Some(daemon_args) = extract_direct_daemon_subcommand_args(&raw_args) {
        return animus_daemon::run_daemon_cli_args(daemon_args).await;
    }

    let cli = Cli::parse_from(raw_args);
    if let Commands::Daemon { args } = cli.command {
        let daemon_args =
            build_daemon_args_from_cli(cli.channel.as_deref(), cli.profile_dir.as_deref(), args);
        return animus_daemon::run_daemon_cli_args(daemon_args).await;
    }
    if matches!(
        cli.command,
        Commands::Noema {
            action: NoemaCommand::CipherSelftest
        }
    ) {
        return cmd::noema::run_local_cipher_selftest();
    }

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
        Commands::Daemon { .. } => Ok(()),
        Commands::Acp { action } => cmd::acp::run(&spec, action, cli.json),
        Commands::Goal(args) => cmd::goal::run(&spec, args, cli.json).await,
        Commands::Channel => cmd::channel::run(&spec, cli.json),
        Commands::InitProfile { force } => cmd::profile::run_init_profile(&spec, force, cli.json),
        Commands::Doctor { strict } => cmd::doctor::run(&spec, strict, cli.json).await,
        Commands::Mcp { action } => cmd::mcp::run(&spec, action, cli.json).await,
        Commands::Evolve { action } => cmd::evolve::run(&spec, action, cli.json).await,
        Commands::Memory { action } => cmd::memory::run(&spec, action, cli.json),
        Commands::Mesh { action } => cmd::mesh::run(&spec, action, cli.json).await,
        Commands::Noema { action } => cmd::noema::run(&spec, action, cli.json).await,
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

        let daemon_cmd =
            Cli::try_parse_from(["animus", "--channel", "dev", "daemon", "--print-spec"]).unwrap();
        assert_eq!(daemon_cmd.channel.as_deref(), Some("dev"));
        assert!(matches!(daemon_cmd.command, Commands::Daemon { .. }));

        let noema_topo = Cli::try_parse_from(["animus", "--json", "noema", "topology"]).unwrap();
        assert!(noema_topo.json);
        assert!(matches!(
            noema_topo.command,
            Commands::Noema {
                action: NoemaCommand::Topology
            }
        ));

        let noema_spawn = Cli::try_parse_from([
            "animus",
            "noema",
            "spawn",
            "--count",
            "8",
            "--role",
            "shadow",
            "--host",
            "shadow-01.example.com",
            "--os-process",
        ])
        .unwrap();
        assert!(matches!(
            noema_spawn.command,
            Commands::Noema {
                action: NoemaCommand::Spawn(ref args)
            } if args.count == 8
                && args.role == "shadow"
                && args.host.as_deref() == Some("shadow-01.example.com")
                && args.os_process
        ));

        let noema_promote = Cli::try_parse_from([
            "animus",
            "noema",
            "promote",
            "locus-shadow-01",
            "--reason",
            "Planned failover",
        ])
        .unwrap();
        assert!(matches!(
            noema_promote.command,
            Commands::Noema {
                action: NoemaCommand::Promote {
                    ref locus_id,
                    ref reason,
                }
            } if locus_id == "locus-shadow-01" && reason.as_deref() == Some("Planned failover")
        ));

        let noema_retire =
            Cli::try_parse_from(["animus", "noema", "retire", "locus-fork-01"]).unwrap();
        assert!(matches!(
            noema_retire.command,
            Commands::Noema {
                action: NoemaCommand::Retire { ref locus_id, .. }
            } if locus_id == "locus-fork-01"
        ));

        let noema_mitosis = Cli::try_parse_from([
            "animus",
            "noema",
            "mitosis",
            "--target-version",
            "0.3.0",
            "--simulate-failure",
        ])
        .unwrap();
        assert!(matches!(
            noema_mitosis.command,
            Commands::Noema {
                action: NoemaCommand::Mitosis(ref args)
            } if args.target_version.as_deref() == Some("0.3.0") && args.simulate_failure
        ));

        let noema_selftest = Cli::try_parse_from(["animus", "noema", "cipher-selftest"]).unwrap();
        assert!(matches!(
            noema_selftest.command,
            Commands::Noema {
                action: NoemaCommand::CipherSelftest
            }
        ));

        // Verify `animus field ...` visible alias parity across every subcommand.
        let field_topo = Cli::try_parse_from(["animus", "--json", "field", "topology"]).unwrap();
        assert!(field_topo.json);
        assert!(matches!(
            field_topo.command,
            Commands::Noema {
                action: NoemaCommand::Topology
            }
        ));
        let field_spawn =
            Cli::try_parse_from(["animus", "field", "spawn", "--count", "4", "--role", "fork"])
                .unwrap();
        assert!(matches!(
            field_spawn.command,
            Commands::Noema {
                action: NoemaCommand::Spawn(ref args)
            } if args.count == 4 && args.role == "fork"
        ));
        let field_promote =
            Cli::try_parse_from(["animus", "field", "promote", "locus-shadow-01"]).unwrap();
        assert!(matches!(
            field_promote.command,
            Commands::Noema {
                action: NoemaCommand::Promote { ref locus_id, .. }
            } if locus_id == "locus-shadow-01"
        ));
        let field_mitosis = Cli::try_parse_from(["animus", "field", "mitosis"]).unwrap();
        assert!(matches!(
            field_mitosis.command,
            Commands::Noema {
                action: NoemaCommand::Mitosis(_)
            }
        ));
        let field_selftest = Cli::try_parse_from(["animus", "field", "cipher-selftest"]).unwrap();
        assert!(matches!(
            field_selftest.command,
            Commands::Noema {
                action: NoemaCommand::CipherSelftest
            }
        ));
    }

    #[test]
    fn route_a_multicall_argv0_and_subcommand_dispatch_helpers() {
        assert!(is_daemon_argv0(Some(OsStr::new("animus-daemon"))));
        assert!(is_daemon_argv0(Some(OsStr::new("animus-daemon-dev"))));
        assert!(is_daemon_argv0(Some(OsStr::new("/tmp/animus-daemon"))));
        assert!(is_daemon_argv0(Some(OsStr::new(
            "/usr/local/bin/animus-daemon-dev"
        ))));
        assert!(is_daemon_argv0(Some(OsStr::new(
            "/usr/local/bin/animus-daemon"
        ))));
        assert!(is_daemon_argv0(Some(OsStr::new("animus-daemon.exe"))));
        assert!(is_daemon_argv0(Some(OsStr::new("animus-daemon-dev.exe"))));
        assert!(!is_daemon_argv0(Some(OsStr::new("animus"))));
        assert!(!is_daemon_argv0(Some(OsStr::new("/usr/local/bin/animus"))));
        assert!(!is_daemon_argv0(Some(OsStr::new("my-animus-daemon"))));
        assert!(!is_daemon_argv0(None));

        let direct = extract_direct_daemon_subcommand_args(&[
            OsString::from("animus"),
            OsString::from("daemon"),
            OsString::from("--help"),
        ])
        .unwrap();
        assert_eq!(
            direct,
            vec![OsString::from("animus-daemon"), OsString::from("--help")]
        );
        assert!(extract_direct_daemon_subcommand_args(&[
            OsString::from("animus"),
            OsString::from("--help"),
        ])
        .is_none());

        let rebuilt = build_daemon_args_from_cli(
            Some("dev"),
            Some(Path::new("/tmp/animus-profile")),
            vec![OsString::from("--print-spec")],
        );
        assert_eq!(
            rebuilt,
            vec![
                OsString::from("animus-daemon"),
                OsString::from("--channel"),
                OsString::from("dev"),
                OsString::from("--profile-dir"),
                OsString::from("/tmp/animus-profile"),
                OsString::from("--print-spec"),
            ]
        );
    }

    #[tokio::test]
    async fn route_a_multicall_daemon_help_exits_cleanly() {
        let args = extract_direct_daemon_subcommand_args(&[
            OsString::from("animus"),
            OsString::from("daemon"),
            OsString::from("--help"),
        ])
        .unwrap();
        animus_daemon::run_daemon_cli_args(args)
            .await
            .expect("animus daemon --help must return Ok(())");
    }
}
