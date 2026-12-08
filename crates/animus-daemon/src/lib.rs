//! Persistent Rust daemon for Animus:
#![forbid(unsafe_code)]
//! - Dual-channel isolation (`dev` vs `stable`, `0600` UDS with `peer_cred()` + localhost HTTP with per-boot Bearer token)
//! - Control Plane Streamable HTTP MCP Server (`/mcp`, `<= 2` tools, `< 900 tokens`)
//! - Desktop/Web Control API (`/api/v1/...`, SSE events, CSP-hardened artifacts, `diffSha256` approvals, 6 Antigravity hooks, channel-isolated ops)
//! - Cross-host Multi-ACP Agent Mesh (`/api/v1/mesh/...`), Zero-Restart Hot Reload (`/api/v1/hot-reload`), and v0.2 Memory/Self-Improve routes
//! - Google A2A `v1.0.1` Server + Client (`/.well-known/agent-card.json`, JSON-RPC 2.0 PascalCase, HTTP+JSON+SSE)
//! - Cloudflare Workers/DO Outbound WebSocket Relay Connector (`wss://app.animus.wiki/relay/v1/connect`, zero exposed inbound ports)

pub mod a2a;
pub mod a2a_client;
mod acp_external;
pub(crate) mod acp_permission_parse;
pub mod acp_permissions;
pub mod acp_session;
pub mod api;
pub mod crypto;
pub mod error;
pub mod goal_loop;
pub mod hot_reload;
pub mod mcp;
pub mod mesh;
mod mesh_dispatch;
mod mesh_transport;
pub mod noema;
pub mod openai_compat;
pub mod ops;
pub mod preferences;
pub mod relay;
pub mod security_mw;
pub mod server;
pub mod state;
pub mod v02_routes;
pub mod web_ui;
pub mod workspace_changes;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

pub use animus_acp::{inspect_gemini_auth_state, resolve_provider_binary};
use animus_acp::{AcpProcessConfig, AcpWarmPool};
use animus_core::profile::ProfileResolveOptions;
use animus_core::CoreRuntime;
use animus_protocol::Channel;
use anyhow::Context;
use clap::Parser;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

pub use a2a::{build_agent_card, dispatch_a2a_operation, validate_a2a_version};
pub use a2a_client::A2aClient;
pub use acp_permissions::{build_daemon_permission_handler, evaluate_acp_permission};
pub use acp_session::{
    execute_external_provider_prompt, execute_live_acp_turn, LiveAcpTurnOutcome, SessionAcpBinding,
};
pub use crypto::{
    canonicalize_json_jcs, decode_verifying_key_b64url, verify_agent_card_signature,
    verify_hub_approval_attestation, verify_relay_challenge_signature, DeviceIdentity,
    HubApprovalAttestation, HubApprovalAttestationPayload,
};
pub use error::DaemonError;
pub use goal_loop::{execute_autonomous_goal, post_session_goal, MAX_GOAL_TURNS};
pub use hot_reload::{execute_hot_reload, rebuild_agent_card_cache};
pub use mcp::{
    control_plane_tools, estimate_schema_tokens, ControlPlaneToolDescriptor,
    MAX_CONTROL_PLANE_SCHEMA_TOKENS,
};
pub use mesh::{dispatch_local_mesh, dispatch_mesh_request, MeshRegistry, MAX_MESH_REMOTE_HOSTS};
pub use noema::{MitosisHotUpgradeOrchestrator, NoemaFieldSupervisor};
pub use openai_compat::{execute_openai_compat_turn, OpenAiCompatTurnOptions};
pub use ops::{
    build_ops_status, execute_ops_action, is_strict_semver_release_tag,
    validate_stable_signed_release, OpsActionRequest, OpsActionResponse, OpsStatusResponse,
};
pub use preferences::{
    load_preferences, patch_preferences, preferences_path, save_preferences, PREFERENCES_FILENAME,
};
pub use relay::{
    compute_reconnect_backoff_ms, validate_relay_url, DisconnectReason, RelayConnector,
    RelayConnectorConfig,
};
pub use security_mw::{
    constant_time_eq, is_local_auth_exempt_path, is_local_auth_required_env,
    parse_local_auth_required_value, verify_bearer_token, ENV_ANIMUS_LOCAL_AUTH_REQUIRED,
};
pub use server::{
    build_router, resolve_owner_uid_safe, start_dual_server, verify_uds_peer_uid,
    verify_uds_stream_peer_cred, RunningDaemonServer,
};
pub use state::{ApprovalRecord, ApprovalStatus, ArtifactStore, DaemonState, SessionState};

#[derive(Debug, Parser)]
#[command(
    name = "animus-daemon",
    version,
    about = "Animus persistent core daemon (0600 UDS / HTTP+SSE / Control Plane MCP / Multi-ACP Mesh / A2A v1.0.1 / Cloudflare Relay)"
)]
struct DaemonCliArgs {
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

/// Route A Multicall library entrypoint allowing both standalone `animus-daemon` and a unified
/// `animus daemon ...` multicall binary to invoke the full daemon lifecycle directly.
pub async fn run_daemon_cli_args<I, T>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let parsed = match DaemonCliArgs::try_parse_from(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            if err.use_stderr() {
                return Err(anyhow::Error::new(err));
            }
            print!("{err}");
            return Ok(());
        }
    };

    let channel_override = match parsed.channel.as_deref() {
        Some(raw) => Some(Channel::parse(raw)?),
        None => None,
    };

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable must be set")?;

    let opts = ProfileResolveOptions {
        channel_override,
        profile_dir_override: parsed.profile_dir,
        repo_root_guard: None,
    };
    let runtime = CoreRuntime::load_with_config_path(&home, &opts, parsed.config.as_deref())?;

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(runtime.config.daemon.log_level.clone())),
        )
        .try_init();

    if parsed.print_spec {
        println!("{}", serde_json::to_string_pretty(&runtime.spec)?);
        return Ok(());
    }

    let acp_cfg = AcpProcessConfig::from_channel_spec(&runtime.spec, &runtime.config.acp)?;
    let acp_pool = Arc::new(AcpWarmPool::new(acp_cfg)?);

    let state = DaemonState::from_runtime(runtime, Some(Arc::clone(&acp_pool)), parsed.bind_addr)?;
    let running = start_dual_server(Arc::clone(&state), &state.bind_addr).await?;

    let (relay_shutdown_tx, relay_shutdown_rx) = watch::channel(false);
    let live_cfg = state.current_config();
    let relay_task = if live_cfg.a2a.enabled {
        validate_relay_url(&live_cfg.a2a.relay_url)?;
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
        local_auth_required = state.is_local_auth_required(),
        a2a_relay_enabled = live_cfg.a2a.enabled,
        "animus-daemon started"
    );

    let signal_name = wait_for_shutdown_signal().await?;

    tracing::info!(signal = signal_name, "shutting down animus-daemon");
    let _ = relay_shutdown_tx.send(true);
    if let Some(task) = relay_task {
        let _ = task.await;
    }
    state.shutdown_all_acp_bindings().await;
    state.noema.shutdown_all().await;
    acp_pool.shutdown().await;
    running.shutdown().await;
    Ok(())
}

async fn wait_for_shutdown_signal() -> anyhow::Result<&'static str> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm =
            signal(SignalKind::terminate()).context("failed to register SIGTERM handler")?;
        tokio::select! {
            res = tokio::signal::ctrl_c() => {
                res.context("failed to listen for SIGINT/ctrl_c signal")?;
                Ok("SIGINT")
            }
            _ = sigterm.recv() => Ok("SIGTERM"),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c()
            .await
            .context("failed to listen for shutdown signal")?;
        Ok("SIGINT")
    }
}
