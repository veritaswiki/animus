use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use animus_core::context::{
    perform_context_rollover, ContextMeterTracker, DirectoryTrustGate, OutOfBandTraceStore,
    RolloverReason, WorkingContext,
};
use animus_core::evolution::{EvolutionEngine, ProposalStatus};
use animus_core::gene_store::GeneStore;
use animus_core::mcp_gateway::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};
#[cfg(unix)]
use animus_core::mcp_gateway::{McpUdsClient, McpUdsServer};
use animus_core::profile::{
    channel_env_snapshot, ensure_outside_repo, evolution_dir_for, init_profile,
    load_profile_or_default, mcp_servers_file_for, resolve_channel_spec, rollback_latest_config,
    trusted_dirs_file_for, verify_profile_permissions, ProfileResolveOptions,
};
use animus_protocol::{Channel, ChannelSpec, ContextMeter, ProfileConfig};
use anyhow::{bail, Context, Result};
use chrono::{Duration as ChronoDuration, Utc};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;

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

    /// Local Harness² dual-speed self-evolution governance (`list|approve|reject|prune|rollback`).
    Evolve {
        #[command(subcommand)]
        action: EvolveCommand,
    },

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

#[derive(Debug, Subcommand)]
enum McpCommand {
    /// List registered Data-Plane MCP servers without loading full tool schemas.
    List {
        /// Inspect `<profile_dir>/mcp_servers.toml` locally without connecting to UDS.
        #[arg(long)]
        local: bool,
    },
    /// Lazily fetch tool schema(s) for a specific server on demand.
    Tools {
        server: String,
        tool: Option<String>,
        #[arg(long)]
        local: bool,
    },
    /// Execute a Data-Plane MCP tool (spilling oversized outputs to `.animus/outputs/` before middle truncation).
    Call {
        server: String,
        tool: String,
        /// JSON object string passed as tool arguments.
        #[arg(long, default_value = "{}")]
        args: String,
        #[arg(long, default_value_t = 1)]
        turn: u32,
        #[arg(long, default_value_t = 1)]
        call_idx: u32,
        /// Optional workspace directory where `.animus/outputs/` spill files are stored.
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        local: bool,
    },
    /// Start the `0600` UDS Data-Plane MCP gateway daemon for the active channel.
    Serve,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProposalStatusArg {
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
enum EvolveCommand {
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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RolloverReasonArg {
    ModelAutonomous,
    Fallback,
    Pressure,
    CacheCollapse,
    Operator,
}

impl From<RolloverReasonArg> for RolloverReason {
    fn from(v: RolloverReasonArg) -> Self {
        match v {
            RolloverReasonArg::ModelAutonomous => Self::ModelAutonomous,
            RolloverReasonArg::Fallback => Self::FallbackTokenThreshold,
            RolloverReasonArg::Pressure => Self::ContextWindowPressure,
            RolloverReasonArg::CacheCollapse => Self::KvCacheCollapse,
            RolloverReasonArg::Operator => Self::OperatorRequested,
        }
    }
}

#[derive(Debug, Args)]
struct RolloverArgs {
    #[arg(long)]
    session: String,
    #[arg(long)]
    new_session: String,
    #[arg(long)]
    goal: String,
    #[arg(long)]
    workspace: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = RolloverReasonArg::Operator)]
    reason: RolloverReasonArg,
    #[arg(long = "fact")]
    facts: Vec<String>,
    #[arg(long = "decision")]
    decisions: Vec<String>,
    #[arg(long = "next-step")]
    next_steps: Vec<String>,
    #[arg(long, default_value_t = 1)]
    turn: u32,
    #[arg(long, default_value_t = 0)]
    input_tokens: u64,
    #[arg(long, default_value_t = 0)]
    output_tokens: u64,
    #[arg(long, default_value_t = 0)]
    cache_read_tokens: u64,
    #[arg(long, default_value_t = 1_000_000)]
    window_tokens: u64,
}

#[derive(Debug, Subcommand)]
enum ContextCommand {
    /// Generate `.animus/working_context.md` + Handoff and append an immutable rollover record to `journal.jsonl`.
    Rollover(RolloverArgs),
    /// Render the single-line `[animus-meter]` trailer (from explicit counters or a traced session).
    Meter {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        turn: Option<u32>,
        #[arg(long)]
        input_tokens: Option<u64>,
        #[arg(long)]
        output_tokens: Option<u64>,
        #[arg(long)]
        cache_read_tokens: Option<u64>,
        #[arg(long, default_value_t = 1_000_000)]
        window_tokens: u64,
    },
    /// Inspect out-of-band CAS trace stats, journal count, working context, and directory trust status.
    Inspect {
        #[arg(long)]
        session: String,
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
struct DoctorCheck {
    name: String,
    status: CheckStatus,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct DoctorReport {
    channel: Channel,
    profile_dir: PathBuf,
    passed: usize,
    warned: usize,
    failed: usize,
    checks: Vec<DoctorCheck>,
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
        Commands::Channel => cmd_channel(&spec, cli.json),
        Commands::InitProfile { force } => cmd_init_profile(&spec, force, cli.json),
        Commands::Doctor { strict } => cmd_doctor(&spec, strict, cli.json).await,
        Commands::Mcp { action } => cmd_mcp(&spec, action, cli.json).await,
        Commands::Evolve { action } => cmd_evolve(&spec, action, cli.json),
        Commands::Context { action } => cmd_context(&spec, action, cli.json),
        Commands::Rollback {
            target,
            config_only,
            genes_only,
        } => cmd_rollback(&spec, target.as_deref(), config_only, genes_only, cli.json),
    }
}

fn cmd_channel(spec: &ChannelSpec, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(spec)?);
        return Ok(());
    }
    let (env_ch, env_dir) = channel_env_snapshot();
    println!("Animus Channel Isolation Spec ({})", spec.channel);
    println!(
        "  ANIMUS_CHANNEL      : {}",
        env_ch.as_deref().unwrap_or("<unset -> stable>")
    );
    println!(
        "  ANIMUS_PROFILE_DIR  : {}",
        env_dir.as_deref().unwrap_or("<default>")
    );
    println!("  profile_dir         : {}", spec.profile_dir.display());
    println!("  config_file         : {}", spec.config_file.display());
    println!("  gemini_dir          : {}", spec.gemini_dir.display());
    println!("  app_data_dir        : {}", spec.app_data_dir);
    println!("  daemon_uds          : {}", spec.uds_socket_path.display());
    println!(
        "  mcp_uds             : {}",
        spec.mcp_uds_socket_path.display()
    );
    println!("  http_bind_addr      : {}", spec.http_bind_addr);
    println!("  macos_bundle_id     : {}", spec.macos_bundle_id);
    println!("  macos_app_name      : {}", spec.macos_app_name);
    println!("  systemd_service     : {}", spec.systemd_service);
    println!("  launchd_plist       : {}", spec.launchd_plist);
    println!("  daemon_binary_name  : {}", spec.daemon_binary_name);
    Ok(())
}

fn cmd_init_profile(spec: &ChannelSpec, force: bool, json: bool) -> Result<()> {
    let report = init_profile(spec, force)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Initialized isolated '{}' profile at {}",
            report.channel,
            report.profile_dir.display()
        );
        println!(
            "  config.toml : {} ({})",
            report.config_file.display(),
            if report.created_config {
                "written, mode 0600"
            } else {
                "existing preserved, mode 0600"
            }
        );
        if let Some(backup) = &report.backup_config_path {
            println!("  backup      : {}", backup.display());
        }
        println!(
            "  vault.toml  : {} (mode 0600)",
            report.vault_file.display()
        );
    }
    Ok(())
}

async fn cmd_doctor(spec: &ChannelSpec, strict: bool, json: bool) -> Result<()> {
    let mut checks = Vec::new();

    // 1. Dual-channel & out-of-repo isolation.
    match ensure_outside_repo(&spec.profile_dir, None) {
        Ok(()) => checks.push(DoctorCheck {
            name: "channel_isolation".to_string(),
            status: CheckStatus::Pass,
            detail: format!(
                "channel={} profile_dir={} port={} (isolated outside repo)",
                spec.channel,
                spec.profile_dir.display(),
                spec.http_port
            ),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "channel_isolation".to_string(),
            status: CheckStatus::Fail,
            detail: e.to_string(),
        }),
    }

    // 2. Profile config load & validation + strict `--agent` guardrail check.
    let loaded_config: Option<ProfileConfig> = if spec.config_file.exists() {
        let raw_text = std::fs::read_to_string(&spec.config_file).unwrap_or_default();
        let has_agent_flag_literal =
            animus_protocol::security::contains_forbidden_agent_flag_in_text(&raw_text).is_some();
        match load_profile_or_default(spec) {
            Ok(loaded) => {
                checks.push(DoctorCheck {
                    name: "profile_config".to_string(),
                    status: CheckStatus::Pass,
                    detail: format!("valid config.toml at {}", spec.config_file.display()),
                });
                if !loaded.config.acp.forbid_custom_agent_flag || has_agent_flag_literal {
                    checks.push(DoctorCheck {
                        name: "forbid_custom_agent_flag".to_string(),
                        status: CheckStatus::Fail,
                        detail: "config violates forbidden `--agent` quota-trap guardrail"
                            .to_string(),
                    });
                } else {
                    checks.push(DoctorCheck {
                        name: "forbid_custom_agent_flag".to_string(),
                        status: CheckStatus::Pass,
                        detail: "forbid_custom_agent_flag=true and no `--agent` flag configured"
                            .to_string(),
                    });
                }
                Some(loaded.config)
            }
            Err(e) => {
                checks.push(DoctorCheck {
                    name: "profile_config".to_string(),
                    status: CheckStatus::Fail,
                    detail: e.to_string(),
                });
                checks.push(DoctorCheck {
                    name: "forbid_custom_agent_flag".to_string(),
                    status: if has_agent_flag_literal {
                        CheckStatus::Fail
                    } else {
                        CheckStatus::Warn
                    },
                    detail: if has_agent_flag_literal {
                        "raw config.toml contains forbidden `--agent` flag".to_string()
                    } else {
                        "could not verify config.toml due to parse/validation failure".to_string()
                    },
                });
                None
            }
        }
    } else {
        checks.push(DoctorCheck {
            name: "profile_config".to_string(),
            status: CheckStatus::Warn,
            detail: format!(
                "profile not initialized at {}; run `animus init-profile --channel {}`",
                spec.config_file.display(),
                spec.channel
            ),
        });
        checks.push(DoctorCheck {
            name: "forbid_custom_agent_flag".to_string(),
            status: CheckStatus::Pass,
            detail: "default config enforces forbid_custom_agent_flag=true".to_string(),
        });
        None
    };

    // 3. Profile POSIX 0700/0600 permissions audit.
    if spec.profile_dir.exists() {
        let audit = verify_profile_permissions(spec);
        let bad: Vec<String> = audit
            .iter()
            .filter(|a| a.exists && !a.ok)
            .map(|a| {
                format!(
                    "{} (got {:04o}, expected {:04o})",
                    a.path.display(),
                    a.actual_mode.unwrap_or(0),
                    a.expected_mode
                )
            })
            .collect();
        if bad.is_empty() {
            checks.push(DoctorCheck {
                name: "profile_permissions".to_string(),
                status: CheckStatus::Pass,
                detail: "all existing profile dirs/files satisfy 0700/0600 policy".to_string(),
            });
        } else {
            checks.push(DoctorCheck {
                name: "profile_permissions".to_string(),
                status: CheckStatus::Fail,
                detail: format!("permission mismatch: {}", bad.join(", ")),
            });
        }
    } else {
        checks.push(DoctorCheck {
            name: "profile_permissions".to_string(),
            status: CheckStatus::Warn,
            detail: "profile directory does not exist yet".to_string(),
        });
    }

    // 4. `agy` ACP binary check.
    let agy_bin = loaded_config
        .as_ref()
        .map(|c| c.acp.binary.as_str())
        .unwrap_or("agy");
    checks.push(probe_binary("agy_binary", agy_bin, &["--version"], None));

    // 5. `mygo` desktop build binary check (checks PATH and $HOME/go/bin/mygo).
    let home_mygo = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("go/bin/mygo"));
    checks.push(probe_binary(
        "mygo_binary",
        "mygo",
        &["version"],
        home_mygo.as_deref(),
    ));

    // 6. Daemon health check (HTTP /api/v1/health + UDS presence).
    let bind_addr = loaded_config
        .as_ref()
        .map(|c| c.daemon.bind_addr.as_str())
        .unwrap_or(&spec.http_bind_addr);
    checks.push(probe_daemon_health(spec, bind_addr).await);

    let passed = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Pass)
        .count();
    let warned = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Warn)
        .count();
    let failed = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Fail)
        .count();

    let report = DoctorReport {
        channel: spec.channel,
        profile_dir: spec.profile_dir.clone(),
        passed,
        warned,
        failed,
        checks,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Animus Doctor ({}) — {} pass, {} warn, {} fail",
            report.channel, report.passed, report.warned, report.failed
        );
        for c in &report.checks {
            let tag = match c.status {
                CheckStatus::Pass => "PASS",
                CheckStatus::Warn => "WARN",
                CheckStatus::Fail => "FAIL",
            };
            println!("  [{tag:4}] {:26} {}", c.name, c.detail);
        }
    }

    if report.failed > 0 || (strict && report.warned > 0) {
        bail!(
            "doctor reported {} failure(s) and {} warning(s)",
            report.failed,
            report.warned
        );
    }
    Ok(())
}

fn probe_binary(
    check_name: &str,
    bin: &str,
    args: &[&str],
    fallback_path: Option<&Path>,
) -> DoctorCheck {
    let resolved = find_executable(bin, fallback_path);
    match resolved {
        Some(path) => match Command::new(&path).args(args).output() {
            Ok(out) => {
                let raw = if !out.stdout.is_empty() {
                    String::from_utf8_lossy(&out.stdout).to_string()
                } else {
                    String::from_utf8_lossy(&out.stderr).to_string()
                };
                let first_line = raw.lines().next().unwrap_or("installed").trim();
                DoctorCheck {
                    name: check_name.to_string(),
                    status: CheckStatus::Pass,
                    detail: format!("{} ({})", path.display(), first_line),
                }
            }
            Err(e) => DoctorCheck {
                name: check_name.to_string(),
                status: CheckStatus::Warn,
                detail: format!("found {} but failed to execute: {e}", path.display()),
            },
        },
        None => DoctorCheck {
            name: check_name.to_string(),
            status: CheckStatus::Warn,
            detail: format!("'{bin}' not found on PATH"),
        },
    }
}

fn find_executable(bin: &str, fallback_path: Option<&Path>) -> Option<PathBuf> {
    let direct = Path::new(bin);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(fb) = fallback_path {
        if fb.is_file() {
            return Some(fb.to_path_buf());
        }
    }
    None
}

async fn probe_daemon_health(spec: &ChannelSpec, bind_addr: &str) -> DoctorCheck {
    let uds_exists = spec.uds_socket_path.exists();
    let health_url = format!("http://{bind_addr}/api/v1/health");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(500))
        .no_proxy()
        .build();

    let http_ok = match client {
        Ok(c) => matches!(c.get(&health_url).send().await, Ok(resp) if resp.status().is_success()),
        Err(_) => false,
    };

    if http_ok {
        DoctorCheck {
            name: "daemon_health".to_string(),
            status: CheckStatus::Pass,
            detail: format!(
                "healthy at {health_url} (uds_present={uds_exists}, socket={})",
                spec.uds_socket_path.display()
            ),
        }
    } else {
        DoctorCheck {
            name: "daemon_health".to_string(),
            status: CheckStatus::Warn,
            detail: format!(
                "daemon offline at {health_url} (uds_present={uds_exists}, socket={})",
                spec.uds_socket_path.display()
            ),
        }
    }
}

async fn cmd_mcp(spec: &ChannelSpec, action: McpCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let truncate_chars = loaded.config.mcp.data_plane_truncate_chars;
    let idle_ttl_secs = loaded.config.mcp.data_plane_idle_ttl_secs;

    match action {
        McpCommand::Serve => {
            #[cfg(unix)]
            {
                let registry = Arc::new(McpGatewayRegistry::new(
                    truncate_chars,
                    idle_ttl_secs,
                    animus_core::profile::artifacts_dir_for(spec),
                ));
                let loaded_count = registry
                    .load_servers_toml(mcp_servers_file_for(spec))
                    .await?;
                let server = McpUdsServer::bind(&spec.mcp_uds_socket_path, registry)?;
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "listening",
                            "socket": spec.mcp_uds_socket_path,
                            "servers": loaded_count,
                        })
                    );
                } else {
                    println!(
                        "Data-Plane MCP gateway listening on {} (mode 0600, {} server(s))",
                        spec.mcp_uds_socket_path.display(),
                        loaded_count
                    );
                }
                let (tx, rx) = tokio::sync::watch::channel(false);
                tokio::spawn(async move {
                    let _ = tokio::signal::ctrl_c().await;
                    let _ = tx.send(true);
                });
                server.serve_until(rx).await?;
                Ok(())
            }
            #[cfg(not(unix))]
            {
                bail!("UDS Data-Plane MCP server is only supported on Unix targets");
            }
        }
        McpCommand::List { local } => {
            let resp = dispatch_mcp(
                spec,
                McpGatewayRequest::ListServers,
                local,
                truncate_chars,
                idle_ttl_secs,
            )
            .await?;
            print_mcp_response(&resp, json)
        }
        McpCommand::Tools {
            server,
            tool,
            local,
        } => {
            let resp = dispatch_mcp(
                spec,
                McpGatewayRequest::ListTools {
                    server,
                    tool_name: tool,
                },
                local,
                truncate_chars,
                idle_ttl_secs,
            )
            .await?;
            print_mcp_response(&resp, json)
        }
        McpCommand::Call {
            server,
            tool,
            args,
            turn,
            call_idx,
            workspace,
            local,
        } => {
            let arguments: serde_json::Value =
                serde_json::from_str(&args).context("--args must be valid JSON")?;
            let resp = dispatch_mcp(
                spec,
                McpGatewayRequest::CallTool {
                    server,
                    tool,
                    arguments,
                    turn,
                    call_idx,
                    workspace_dir: workspace,
                },
                local,
                truncate_chars,
                idle_ttl_secs,
            )
            .await?;
            print_mcp_response(&resp, json)
        }
    }
}

async fn dispatch_mcp(
    spec: &ChannelSpec,
    req: McpGatewayRequest,
    force_local: bool,
    truncate_chars: usize,
    idle_ttl_secs: u64,
) -> Result<McpGatewayResponse> {
    #[cfg(unix)]
    if !force_local && spec.mcp_uds_socket_path.exists() {
        let client = McpUdsClient::new(&spec.mcp_uds_socket_path);
        return Ok(client.request(&req).await?);
    }

    let registry = McpGatewayRegistry::new(
        truncate_chars,
        idle_ttl_secs,
        animus_core::profile::artifacts_dir_for(spec),
    );
    let _ = registry
        .load_servers_toml(mcp_servers_file_for(spec))
        .await?;
    Ok(registry.handle_request(req).await)
}

fn print_mcp_response(resp: &McpGatewayResponse, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(resp)?);
        if matches!(resp, McpGatewayResponse::Error { .. }) {
            bail!("MCP gateway returned an error");
        }
        return Ok(());
    }
    match resp {
        McpGatewayResponse::Health {
            registered_servers,
            truncate_chars,
            idle_ttl_secs,
        } => {
            println!(
                "MCP Gateway healthy: servers={registered_servers} truncate_chars={truncate_chars} idle_ttl={idle_ttl_secs}s"
            );
        }
        McpGatewayResponse::Servers { servers } => {
            if servers.is_empty() {
                println!("No Data-Plane MCP servers registered.");
            } else {
                for s in servers {
                    println!(
                        "  {} ({}, {} tools) — {}",
                        s.name, s.kind, s.tool_count, s.description
                    );
                }
            }
        }
        McpGatewayResponse::Tools { server, tools } => {
            println!("Tools on '{server}':");
            for t in tools {
                println!("  {} — {}", t.name, t.description);
                println!("    schema: {}", serde_json::to_string(&t.input_schema)?);
            }
        }
        McpGatewayResponse::ToolResult {
            ok,
            content,
            truncated,
            artifact_path,
            total_chars,
            ..
        } => {
            println!("{content}");
            if *truncated {
                if let Some(p) = artifact_path {
                    eprintln!(
                        "[animus-mcp] truncated from {total_chars} chars; full output saved to {}",
                        p.display()
                    );
                }
            }
            if !ok {
                bail!("tool execution returned non-zero status");
            }
        }
        McpGatewayResponse::Error { code, message } => {
            bail!("MCP error [{code}]: {message}");
        }
    }
    Ok(())
}

fn cmd_evolve(spec: &ChannelSpec, action: EvolveCommand, json: bool) -> Result<()> {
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

fn cmd_context(spec: &ChannelSpec, action: ContextCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    match action {
        ContextCommand::Rollover(args) => {
            let workspace = match args.workspace {
                Some(ws) => ws,
                None => std::env::current_dir()?,
            };
            let traces = OutOfBandTraceStore::open_isolated(&spec.traces_dir, Some(&workspace))?;
            let journal = traces.journal_for(&args.session)?;

            let mut tracker = ContextMeterTracker::new(
                &args.session,
                args.window_tokens,
                Some(loaded.config.memory.rollover_fallback_tokens),
            );
            tracker.turn = args.turn.saturating_sub(1);
            let meter = tracker.record_turn(
                args.input_tokens,
                args.output_tokens,
                args.cache_read_tokens,
            );

            let working_ctx = WorkingContext {
                session_id: args.session,
                goal: args.goal,
                verified_facts: args.facts,
                active_decisions: args.decisions,
                open_questions: Vec::new(),
                next_steps: args.next_steps,
                active_artifacts: Vec::new(),
                updated_at: Utc::now(),
            };

            let handoff = perform_context_rollover(
                &workspace,
                &journal,
                working_ctx,
                args.new_session,
                args.reason.into(),
                meter,
            )?;

            if json {
                println!("{}", serde_json::to_string_pretty(&handoff)?);
            } else {
                println!("{}", handoff.handoff_markdown);
            }
        }
        ContextCommand::Meter {
            session,
            turn,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            window_tokens,
        } => {
            let meter = if let (Some(sid), None) = (&session, input_tokens) {
                let traces = OutOfBandTraceStore::open_isolated(&spec.traces_dir, None)?;
                let summary = traces.inspect_session(sid)?;
                summary.latest_meter.unwrap_or(ContextMeter {
                    session_id: sid.clone(),
                    turn: turn.unwrap_or(0),
                    input_tokens: 0,
                    output_tokens: output_tokens.unwrap_or(0),
                    cache_read_tokens: cache_read_tokens.unwrap_or(0),
                    context_window_tokens: window_tokens,
                    rollover_recommended: false,
                })
            } else {
                let mut tracker = ContextMeterTracker::new(
                    session.unwrap_or_else(|| "active".to_string()),
                    window_tokens,
                    Some(loaded.config.memory.rollover_fallback_tokens),
                );
                let target_turn = turn.unwrap_or(1);
                tracker.turn = target_turn.saturating_sub(1);
                tracker.record_turn(
                    input_tokens.unwrap_or(0),
                    output_tokens.unwrap_or(0),
                    cache_read_tokens.unwrap_or(0),
                )
            };

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "meter": meter,
                        "line": meter.format_meter_line(),
                    }))?
                );
            } else {
                println!("{}", meter.format_meter_line());
            }
        }
        ContextCommand::Inspect { session, workspace } => {
            let traces =
                OutOfBandTraceStore::open_isolated(&spec.traces_dir, workspace.as_deref())?;
            let summary = traces.inspect_session(&session)?;
            let trust_gate = DirectoryTrustGate::load(trusted_dirs_file_for(spec))?;
            let workspace_trusted = workspace.as_ref().map(|w| trust_gate.is_trusted(w));
            let working_context_exists = workspace
                .as_ref()
                .map(|w| WorkingContext::file_path(w).exists());

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "trace": summary,
                        "workspace_trusted": workspace_trusted,
                        "working_context_exists": working_context_exists,
                    }))?
                );
            } else {
                println!("Context Inspection (session: {})", summary.session_id);
                println!("  trace_dir              : {}", summary.trace_dir.display());
                println!("  unique_blobs           : {}", summary.unique_blobs);
                println!("  total_requests         : {}", summary.total_requests);
                println!("  journal_entries        : {}", summary.journal_entries);
                if let Some(m) = &summary.latest_meter {
                    println!("  latest_meter           : {}", m.format_meter_line());
                }
                if let Some(t) = workspace_trusted {
                    println!("  workspace_trusted      : {t}");
                }
                if let Some(wc) = working_context_exists {
                    println!("  working_context_exists : {wc}");
                }
            }
        }
    }
    Ok(())
}

fn cmd_rollback(
    spec: &ChannelSpec,
    target_hash: Option<&str>,
    config_only: bool,
    genes_only: bool,
    json: bool,
) -> Result<()> {
    let want_genes = !config_only;
    let want_config = !genes_only;

    let mut gene_result = None;
    let mut gene_error = None;
    if want_genes {
        let store = GeneStore::open(&spec.cas_dir)?;
        match store.rollback(target_hash) {
            Ok(res) => gene_result = Some(res),
            Err(e) => {
                if genes_only || target_hash.is_some() {
                    return Err(e.into());
                }
                gene_error = Some(e.to_string());
            }
        }
    }

    let mut config_restored = None;
    let mut config_error = None;
    if want_config {
        match rollback_latest_config(spec) {
            Ok(path) => config_restored = Some(path),
            Err(e) => {
                if config_only {
                    return Err(e.into());
                }
                config_error = Some(e.to_string());
            }
        }
    }

    if gene_result.is_none() && config_restored.is_none() {
        bail!(
            "rollback failed (genes: {}; config: {})",
            gene_error.unwrap_or_else(|| "skipped".to_string()),
            config_error.unwrap_or_else(|| "skipped".to_string())
        );
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "channel": spec.channel,
                "gene_rollback": gene_result,
                "gene_skipped_reason": gene_error,
                "config_restored_from": config_restored,
                "config_skipped_reason": config_error,
            }))?
        );
    } else {
        println!("Rollback complete for channel '{}':", spec.channel);
        if let Some(g) = &gene_result {
            println!(
                "  genes  : {} -> {} ({} verified blobs)",
                &g.previous_hash[..12],
                &g.restored_hash[..12],
                g.verified_blobs
            );
        } else if let Some(msg) = &gene_error {
            println!("  genes  : skipped ({msg})");
        }
        if let Some(cfg) = &config_restored {
            println!("  config : restored from {}", cfg.display());
        } else if let Some(msg) = &config_error {
            println!("  config : skipped ({msg})");
        }
    }

    Ok(())
}
