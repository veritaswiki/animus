#![forbid(unsafe_code)]

mod cmd;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use animus_core::profile::{resolve_channel_spec, ProfileResolveOptions};
use animus_protocol::Channel;
use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};

use cmd::acp::AcpCommand;
use cmd::chat::ChatArgs;
use cmd::context::ContextCommand;
use cmd::evolve::EvolveCommand;
use cmd::gate::GateCommand;
use cmd::goal::GoalArgs;
use cmd::hot_reload::HotReloadArgs;
use cmd::mcp::McpCommand;
use cmd::memory::MemoryCommand;
use cmd::mesh::MeshCommand;
use cmd::noema::NoemaCommand;
use cmd::schema::{SchemaArgs, SearchArgs};
use cmd::task::TaskCommand;

#[derive(Debug, Parser)]
#[command(
    name = "animus",
    version,
    subcommand_precedence_over_arg = true,
    about = "Animus CLI: interactive REPL, oneshot execution, dual-channel governance, zero-schema-tax MCP, evolution & rollback"
)]
struct Cli {
    #[arg(long, global = true)]
    channel: Option<String>,

    #[arg(long, global = true)]
    profile_dir: Option<PathBuf>,

    #[arg(long, global = true)]
    json: bool,

    #[command(flatten)]
    chat: ChatArgs,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Daemon {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },

    Doctor {
        #[arg(long)]
        strict: bool,
    },

    Acp {
        #[command(subcommand)]
        action: AcpCommand,
    },

    Goal(GoalArgs),

    #[command(visible_alias = "channel-spec")]
    Channel,

    InitProfile {
        #[arg(long)]
        force: bool,
    },

    Mcp {
        #[command(subcommand)]
        action: McpCommand,
    },

    Evolve {
        #[command(subcommand)]
        action: EvolveCommand,
    },

    #[command(visible_alias = "mem")]
    Memory {
        #[command(subcommand)]
        action: MemoryCommand,
    },

    #[command(about = "Emit machine-readable JSON CLI command and argument schemas")]
    Schema(SchemaArgs),

    #[command(about = "Search CLI commands, aliases, descriptions, and flags as JSON")]
    Search(SearchArgs),

    #[command(about = "Manage stateful task claim, report, status, and list ledger")]
    Task {
        #[command(subcommand)]
        action: TaskCommand,
    },

    #[command(about = "Run deterministic contract verification gates")]
    Gate {
        #[command(subcommand)]
        action: GateCommand,
    },

    Mesh {
        #[command(subcommand)]
        action: MeshCommand,
    },

    #[command(visible_alias = "field")]
    Noema {
        #[command(subcommand)]
        action: NoemaCommand,
    },

    HotReload(HotReloadArgs),

    Context {
        #[command(subcommand)]
        action: ContextCommand,
    },

    Rollback {
        #[arg(long)]
        target: Option<String>,
        #[arg(long, conflicts_with = "genes_only")]
        config_only: bool,
        #[arg(long, conflicts_with = "config_only")]
        genes_only: bool,
    },
}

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

fn extract_direct_daemon_subcommand_args(raw_args: &[OsString]) -> Option<Vec<OsString>> {
    if raw_args.get(1).and_then(|s| s.to_str()) != Some("daemon") {
        return None;
    }
    let mut forwarded = Vec::with_capacity(raw_args.len().saturating_sub(1));
    forwarded.push(OsString::from("animus-daemon"));
    forwarded.extend(raw_args.iter().skip(2).cloned());
    Some(forwarded)
}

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
    if let Some(Commands::Daemon { args }) = cli.command {
        let daemon_args =
            build_daemon_args_from_cli(cli.channel.as_deref(), cli.profile_dir.as_deref(), args);
        return animus_daemon::run_daemon_cli_args(daemon_args).await;
    }
    if matches!(
        cli.command,
        Some(Commands::Noema {
            action: NoemaCommand::CipherSelftest
        })
    ) {
        return cmd::noema::run_local_cipher_selftest();
    }
    match cli.command {
        Some(Commands::Schema(args)) => {
            return cmd::schema::run_schema(Cli::command(), args, cli.json);
        }
        Some(Commands::Search(args)) => {
            return cmd::schema::run_search(Cli::command(), args, cli.json);
        }
        _ => {}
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
        None => cmd::chat::run(&spec, cli.chat, cli.json).await,
        Some(Commands::Daemon { .. }) => Ok(()),
        Some(Commands::Acp { action }) => cmd::acp::run(&spec, action, cli.json),
        Some(Commands::Goal(args)) => cmd::goal::run(&spec, args, cli.json).await,
        Some(Commands::Channel) => cmd::channel::run(&spec, cli.json),
        Some(Commands::InitProfile { force }) => {
            cmd::profile::run_init_profile(&spec, force, cli.json)
        }
        Some(Commands::Doctor { strict }) => cmd::doctor::run(&spec, strict, cli.json).await,
        Some(Commands::Mcp { action }) => cmd::mcp::run(&spec, action, cli.json).await,
        Some(Commands::Evolve { action }) => cmd::evolve::run(&spec, action, cli.json).await,
        Some(Commands::Memory { action }) => cmd::memory::run(&spec, action, cli.json),
        Some(Commands::Schema(_)) | Some(Commands::Search(_)) => Ok(()),
        Some(Commands::Task { action }) => cmd::task::run(&spec, action, cli.json),
        Some(Commands::Gate { action }) => cmd::gate::run(&spec, action, cli.json),
        Some(Commands::Mesh { action }) => cmd::mesh::run(&spec, action, cli.json).await,
        Some(Commands::Noema { action }) => cmd::noema::run(&spec, action, cli.json).await,
        Some(Commands::HotReload(args)) => cmd::hot_reload::run(&spec, args, cli.json).await,
        Some(Commands::Context { action }) => cmd::context::run(&spec, action, cli.json),
        Some(Commands::Rollback {
            target,
            config_only,
            genes_only,
        }) => cmd::rollback::run(&spec, target.as_deref(), config_only, genes_only, cli.json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repl_and_oneshot_chat_cli_args() {
        let repl = Cli::try_parse_from(["animus"]).unwrap();
        assert!(repl.command.is_none());
        assert!(repl.chat.resolved_prompt().is_none());

        let oneshot = Cli::try_parse_from([
            "animus",
            "-p",
            "summarize @README.md",
            "--continue",
            "--host",
            "peer-01",
            "--mode",
            "json",
            "--tier",
            "deep",
            "--thinking",
            "high",
            "--provider",
            "openai-compat",
            "--policy",
            "approval-required",
        ])
        .unwrap();
        assert!(oneshot.command.is_none());
        assert_eq!(
            oneshot.chat.resolved_prompt().as_deref(),
            Some("summarize @README.md")
        );
        assert!(oneshot.chat.continue_session);
        assert_eq!(oneshot.chat.host.as_deref(), Some("peer-01"));
        assert_eq!(oneshot.chat.mode, "json");
        assert_eq!(oneshot.chat.tier.as_deref(), Some("deep"));
        assert_eq!(oneshot.chat.thinking.as_deref(), Some("high"));
        assert_eq!(oneshot.chat.provider.as_deref(), Some("openai-compat"));
        assert_eq!(oneshot.chat.policy.as_deref(), Some("approval-required"));

        let pos = Cli::try_parse_from(["animus", "explain", "ops.rs"]).unwrap();
        assert!(pos.command.is_none());
        assert_eq!(
            pos.chat.resolved_prompt().as_deref(),
            Some("explain ops.rs")
        );
    }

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
            Some(Commands::Memory {
                action: MemoryCommand::Frame {
                    max_bytes: 2048,
                    ..
                }
            })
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
            Some(Commands::Memory {
                action: MemoryCommand::Decay { dry_run: true, .. }
            })
        ));

        let mem_skills =
            Cli::try_parse_from(["animus", "memory", "skills", "--query", "openapi"]).unwrap();
        assert!(matches!(
            mem_skills.command,
            Some(Commands::Memory {
                action: MemoryCommand::Skills { query: Some(_), .. }
            })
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
            Some(Commands::Evolve {
                action: EvolveCommand::SelfImprove(_)
            })
        ));

        let evo_runs = Cli::try_parse_from(["animus", "evolve", "runs"]).unwrap();
        assert!(matches!(
            evo_runs.command,
            Some(Commands::Evolve {
                action: EvolveCommand::Runs
            })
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
            Some(Commands::Mesh {
                action: MeshCommand::Dispatch(_)
            })
        ));

        let hr =
            Cli::try_parse_from(["animus", "hot-reload", "--reason", "apply c8 hook"]).unwrap();
        assert!(matches!(hr.command, Some(Commands::HotReload(_))));

        let daemon_cmd =
            Cli::try_parse_from(["animus", "--channel", "dev", "daemon", "--print-spec"]).unwrap();
        assert_eq!(daemon_cmd.channel.as_deref(), Some("dev"));
        assert!(matches!(daemon_cmd.command, Some(Commands::Daemon { .. })));

        let noema_topo = Cli::try_parse_from(["animus", "--json", "noema", "topology"]).unwrap();
        assert!(noema_topo.json);
        assert!(matches!(
            noema_topo.command,
            Some(Commands::Noema {
                action: NoemaCommand::Topology
            })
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
            Some(Commands::Noema {
                action: NoemaCommand::Spawn(ref args)
            }) if args.count == 8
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
            Some(Commands::Noema {
                action: NoemaCommand::Promote {
                    ref locus_id,
                    ref reason,
                }
            }) if locus_id == "locus-shadow-01" && reason.as_deref() == Some("Planned failover")
        ));

        let noema_retire =
            Cli::try_parse_from(["animus", "noema", "retire", "locus-fork-01"]).unwrap();
        assert!(matches!(
            noema_retire.command,
            Some(Commands::Noema {
                action: NoemaCommand::Retire { ref locus_id, .. }
            }) if locus_id == "locus-fork-01"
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
            Some(Commands::Noema {
                action: NoemaCommand::Mitosis(ref args)
            }) if args.target_version.as_deref() == Some("0.3.0") && args.simulate_failure
        ));

        let noema_selftest = Cli::try_parse_from(["animus", "noema", "cipher-selftest"]).unwrap();
        assert!(matches!(
            noema_selftest.command,
            Some(Commands::Noema {
                action: NoemaCommand::CipherSelftest
            })
        ));

        let field_topo = Cli::try_parse_from(["animus", "--json", "field", "topology"]).unwrap();
        assert!(field_topo.json);
        assert!(matches!(
            field_topo.command,
            Some(Commands::Noema {
                action: NoemaCommand::Topology
            })
        ));
        let field_spawn =
            Cli::try_parse_from(["animus", "field", "spawn", "--count", "4", "--role", "fork"])
                .unwrap();
        assert!(matches!(
            field_spawn.command,
            Some(Commands::Noema {
                action: NoemaCommand::Spawn(ref args)
            }) if args.count == 4 && args.role == "fork"
        ));
        let field_promote =
            Cli::try_parse_from(["animus", "field", "promote", "locus-shadow-01"]).unwrap();
        assert!(matches!(
            field_promote.command,
            Some(Commands::Noema {
                action: NoemaCommand::Promote { ref locus_id, .. }
            }) if locus_id == "locus-shadow-01"
        ));
        let field_mitosis = Cli::try_parse_from(["animus", "field", "mitosis"]).unwrap();
        assert!(matches!(
            field_mitosis.command,
            Some(Commands::Noema {
                action: NoemaCommand::Mitosis(_)
            })
        ));
        let field_selftest = Cli::try_parse_from(["animus", "field", "cipher-selftest"]).unwrap();
        assert!(matches!(
            field_selftest.command,
            Some(Commands::Noema {
                action: NoemaCommand::CipherSelftest
            })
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
