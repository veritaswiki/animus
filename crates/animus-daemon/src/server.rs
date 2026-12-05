//! Unified Axum Router and dual-transport server (0600 UDS with safe `peer_cred()` UID auth +
//! localhost TCP HTTP with optional per-boot `0600` Bearer token enforcement).

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use animus_core::fs_util::{ensure_private_dir, set_file_mode_0600, write_private_file};
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::{get, patch, post};
use axum::Router;
use chrono::Utc;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperAutoBuilder;
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tower::ServiceExt;

use crate::a2a::{
    get_agent_card, get_extended_agent_card_http, get_task_or_subscribe_http, get_tasks_http,
    post_a2a_jsonrpc, post_message_send_http, post_message_stream_http, post_task_action_http,
};
use crate::api::{
    cancel_session, create_approval, create_session, decide_approval, delete_session, get_artifact,
    get_health, get_healthz, get_metrics, get_ops_status, get_preferences, get_readyz, get_session,
    handle_hook, list_approvals, list_sessions, patch_preferences, post_artifact_action,
    post_ops_action, prompt_session, rollover_session, set_session_genui_mode, stream_events,
};
use crate::error::DaemonError;
use crate::goal_loop::post_session_goal;
use crate::hot_reload::post_hot_reload;
use crate::mcp::{handle_mcp_delete, handle_mcp_post};
use crate::mesh::{
    get_mesh_host_agents, get_mesh_hosts, post_mesh_dispatch, post_mesh_session_control,
};
use crate::noema::{
    get_noema_topology, post_noema_envelopes, post_noema_handshake, post_noema_loci_spawn,
    post_noema_locus_execute, post_noema_locus_promote, post_noema_locus_retire,
    post_noema_mitosis,
};
use crate::security_mw::{
    security_and_trace_middleware, UdsTransportVerified, MAX_HTTP_BODY_BYTES,
};
use crate::state::{DaemonState, OpsAuditEntry};
use crate::v02_routes::{
    get_memory_frame, get_memory_graph, get_self_improve, post_memory_decay, post_self_improve,
};
use crate::workspace_changes::get_workspace_changes;

/// Control Plane HTTP router (probes, MCP control plane, ops, approvals, hot-reload, field control).
pub fn control_plane_router() -> Router<Arc<DaemonState>> {
    Router::new()
        // Lightweight liveness & readiness probes
        .route("/healthz", get(get_healthz))
        .route("/readyz", get(get_readyz))
        // Control Plane Streamable HTTP MCP (hard capped <= 2 tools)
        .route("/mcp", post(handle_mcp_post).delete(handle_mcp_delete))
        // Desktop / Web Control Plane API
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/metrics", get(get_metrics))
        .route(
            "/api/v1/preferences",
            get(get_preferences).patch(patch_preferences),
        )
        .route(
            "/api/v1/approvals",
            get(list_approvals).post(create_approval),
        )
        .route("/api/v1/approvals/{id}", post(decide_approval))
        .route("/api/v1/approvals/{id}/decide", post(decide_approval))
        .route("/api/v1/hooks/{event}", post(handle_hook))
        .route("/api/v1/ops/status", get(get_ops_status))
        .route("/api/v1/ops/action", post(post_ops_action))
        // v0.2.0 Cross-host Agent Mesh Control Plane
        .route("/api/v1/mesh/hosts", get(get_mesh_hosts))
        .route(
            "/api/v1/mesh/hosts/{host_id}/agents",
            get(get_mesh_host_agents),
        )
        .route("/api/v1/mesh/dispatch", post(post_mesh_dispatch))
        .route(
            "/api/v1/mesh/sessions/{host_id}/{session_id}/{action}",
            post(post_mesh_session_control),
        )
        // v0.2.0 Zero-Restart Hot Reload
        .route("/api/v1/hot-reload", post(post_hot_reload))
        // Animus Polycentric Field, Living Mitosis & Sovereign Cipher Control API
        .route("/api/v1/noema/topology", get(get_noema_topology))
        .route("/api/v1/noema/loci/spawn", post(post_noema_loci_spawn))
        .route(
            "/api/v1/noema/loci/{locus_id}/promote",
            post(post_noema_locus_promote),
        )
        .route(
            "/api/v1/noema/loci/{locus_id}/retire",
            post(post_noema_locus_retire),
        )
        .route(
            "/api/v1/noema/loci/{locus_id}/execute",
            post(post_noema_locus_execute),
        )
        .route("/api/v1/noema/mitosis", post(post_noema_mitosis))
        .route("/api/v1/noema/handshake", post(post_noema_handshake))
        .route("/api/v1/noema/envelopes", post(post_noema_envelopes))
        .route("/api/v1/field/topology", get(get_noema_topology))
        .route("/api/v1/field/loci/spawn", post(post_noema_loci_spawn))
        .route(
            "/api/v1/field/loci/{locus_id}/promote",
            post(post_noema_locus_promote),
        )
        .route(
            "/api/v1/field/loci/{locus_id}/retire",
            post(post_noema_locus_retire),
        )
        .route(
            "/api/v1/field/loci/{locus_id}/execute",
            post(post_noema_locus_execute),
        )
        .route("/api/v1/field/mitosis", post(post_noema_mitosis))
        .route("/api/v1/field/handshake", post(post_noema_handshake))
        .route("/api/v1/field/envelopes", post(post_noema_envelopes))
}

/// Data Plane HTTP router (session prompts/streams, artifacts, memory, self-improve, A2A).
pub fn data_plane_router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/sessions", get(list_sessions).post(create_session))
        .route(
            "/api/v1/sessions/{id}",
            get(get_session).delete(delete_session),
        )
        .route("/api/v1/sessions/{id}/prompt", post(prompt_session))
        .route("/api/v1/sessions/{id}/cancel", post(cancel_session))
        .route("/api/v1/sessions/{id}/goal", post(post_session_goal))
        .route("/api/v1/workspace/changes", get(get_workspace_changes))
        .route(
            "/api/v1/sessions/{id}/genui-mode",
            patch(set_session_genui_mode).post(set_session_genui_mode),
        )
        .route("/api/v1/sessions/{id}/rollover", post(rollover_session))
        .route("/api/v1/events", get(stream_events))
        .route("/api/v1/artifacts/{id}", get(get_artifact))
        .route("/api/v1/artifacts/{id}/action", post(post_artifact_action))
        // v0.2.0 AI Cognitive Memory Fabric & Autonomous Self-Improve
        .route("/api/v1/memory/frame", get(get_memory_frame))
        .route("/api/v1/memory/graph", get(get_memory_graph))
        .route("/api/v1/memory/decay", post(post_memory_decay))
        .route(
            "/api/v1/evolve/self-improve",
            get(get_self_improve).post(post_self_improve),
        )
        // Google A2A v1.0.1 Discovery + JSON-RPC 2.0 + HTTP+JSON+SSE
        .route("/.well-known/agent-card.json", get(get_agent_card))
        .route("/a2a", post(post_a2a_jsonrpc))
        .route("/extendedAgentCard", get(get_extended_agent_card_http))
        .route("/message:send", post(post_message_send_http))
        .route("/message:stream", post(post_message_stream_http))
        .route("/tasks", get(get_tasks_http))
        .route(
            "/tasks/{id_or_action}",
            get(get_task_or_subscribe_http).post(post_task_action_http),
        )
}

/// Builds the complete `animus-daemon` Axum router by merging the isolated
/// [`control_plane_router`] and [`data_plane_router`].
pub fn build_router(state: Arc<DaemonState>) -> Router {
    control_plane_router()
        .merge(data_plane_router())
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            security_and_trace_middleware,
        ))
        .with_state(state)
}

/// Pure UID ownership predicate for Unix Domain Socket peer credential enforcement.
pub const fn verify_uds_peer_uid(peer_uid: u32, expected_uid: u32) -> bool {
    peer_uid == expected_uid
}

/// Resolves the effective owner UID of a daemon-owned path (e.g. freshly bound UDS socket)
/// using 100% safe Rust (`MetadataExt::uid` with Linux `/proc/self/status` fallback).
pub fn resolve_owner_uid_safe(owned_path: &Path) -> Result<u32, DaemonError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata(owned_path) {
            return Ok(meta.uid());
        }
        if let Some(uid) = read_proc_self_effective_uid() {
            return Ok(uid);
        }
        Err(DaemonError::SecurityViolation(format!(
            "unable to determine owner UID for '{}'",
            owned_path.display()
        )))
    }
    #[cfg(not(unix))]
    {
        let _ = owned_path;
        Ok(0)
    }
}

/// Parses effective UID (`Uid:\t<real>\t<effective>...`) from Linux `/proc/self/status` safely.
pub fn parse_proc_status_effective_uid(status_text: &str) -> Option<u32> {
    for line in status_text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let mut cols = rest.split_whitespace();
            let real = cols.next().and_then(|s| s.parse::<u32>().ok());
            let effective = cols.next().and_then(|s| s.parse::<u32>().ok());
            return effective.or(real);
        }
    }
    None
}

#[cfg(unix)]
fn read_proc_self_effective_uid() -> Option<u32> {
    let text = fs::read_to_string("/proc/self/status").ok()?;
    parse_proc_status_effective_uid(&text)
}

/// Verifies an incoming Unix Domain Socket stream's OS kernel peer credentials (`peer_cred()`)
/// against `expected_uid` using 100% safe Rust (`#![forbid(unsafe_code)]`).
pub fn verify_uds_stream_peer_cred(stream: &UnixStream, expected_uid: u32) -> Result<u32, String> {
    let cred = stream
        .peer_cred()
        .map_err(|err| format!("failed to query UDS peer_cred: {err}"))?;
    let peer_uid = cred.uid();
    if !verify_uds_peer_uid(peer_uid, expected_uid) {
        return Err(format!(
            "rejected UDS connection from peer uid={peer_uid} (expected owner uid={expected_uid})"
        ));
    }
    Ok(peer_uid)
}

/// Handle to a running dual-transport [`DaemonServer`] (TCP HTTP + 0600 UDS).
pub struct RunningDaemonServer {
    pub http_addr: SocketAddr,
    pub uds_path: PathBuf,
    pub token_path: PathBuf,
    state: Arc<DaemonState>,
    shutdown_tx: watch::Sender<bool>,
    tcp_task: JoinHandle<()>,
    uds_task: JoinHandle<()>,
}

impl RunningDaemonServer {
    /// Signals both TCP and UDS listeners (plus spawned NOEMA child loci) to stop gracefully
    /// and cleans up the socket and per-boot token files.
    pub async fn shutdown(self) {
        self.state.shutdown_all_acp_bindings().await;
        self.state.noema.shutdown_all().await;
        let _ = self.shutdown_tx.send(true);
        let drain = std::time::Duration::from_secs(2);
        let tcp = self.tcp_task;
        let uds = self.uds_task;
        if tokio::time::timeout(drain, tcp).await.is_err() {
            tracing::debug!("TCP graceful shutdown drain elapsed (active SSE client); closing");
        }
        if tokio::time::timeout(drain, uds).await.is_err() {
            tracing::debug!("UDS graceful shutdown drain elapsed; closing");
        }
        if self.uds_path.exists() {
            let _ = fs::remove_file(&self.uds_path);
        }
        if self.token_path.exists() {
            let _ = fs::remove_file(&self.token_path);
        }
    }
}

/// Starts both the localhost TCP HTTP server (`bind_addr`) and the channel-isolated `0600` UDS server.
pub async fn start_dual_server(
    state: Arc<DaemonState>,
    bind_addr: &str,
) -> Result<RunningDaemonServer, DaemonError> {
    let router = build_router(Arc::clone(&state));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    // 0. Ensure per-boot 0600 local Bearer token file exists in `<profile>/run/daemon.token`.
    let token_path = state.local_auth_token_path.clone();
    if let Some(parent) = token_path.parent() {
        ensure_private_dir(parent)?;
    }
    write_private_file(&token_path, &format!("{}\n", state.local_auth_token))?;

    // 1. Bind localhost HTTP listener
    let tcp_listener = TcpListener::bind(bind_addr).await?;
    let http_addr = tcp_listener.local_addr()?;

    // 2. Bind channel-isolated 0600 Unix Domain Socket + resolve safe owner UID
    let uds_path = state.spec.uds_socket_path.clone();
    if let Some(parent) = uds_path.parent() {
        ensure_private_dir(parent)?;
    }
    if uds_path.exists() {
        let _ = fs::remove_file(&uds_path);
    }
    let uds_listener = UnixListener::bind(&uds_path)?;
    set_file_mode_0600(&uds_path)?;
    let expected_uid = resolve_owner_uid_safe(&uds_path)?;

    // Update Prime locus bind_addr to the actual bound loopback socket (important when `:0`).
    let prime_id = state.noema.prime_locus_id().await;
    if let Some(prime_node) = state.noema.get_locus(&prime_id).await {
        let mut st = prime_node.state.write().await;
        st.bind_addr = Some(http_addr.to_string());
    }

    // Spawn TCP Axum server
    let tcp_router = router.clone();
    let mut tcp_shutdown = shutdown_rx.clone();
    let tcp_task = tokio::spawn(async move {
        let server = axum::serve(tcp_listener, tcp_router).with_graceful_shutdown(async move {
            let _ = tcp_shutdown.wait_for(|v| *v).await;
        });
        if let Err(err) = server.await {
            tracing::error!(error = %err, "TCP HTTP server terminated with error");
        }
    });

    // Spawn UDS Hyper/Axum server serving the exact same router over 0600 UDS with `peer_cred()` auth!
    let uds_router = router;
    let uds_state = Arc::clone(&state);
    let mut uds_shutdown = shutdown_rx;
    let uds_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = async { let _ = uds_shutdown.wait_for(|v| *v).await; } => {
                    break;
                }
                accept_res = uds_listener.accept() => {
                    match accept_res {
                        Ok((stream, _addr)) => {
                            if let Err(reason) = verify_uds_stream_peer_cred(&stream, expected_uid) {
                                tracing::warn!(
                                    channel = %uds_state.spec.channel,
                                    detail = %reason,
                                    "UDS peer_cred authentication failed; dropping connection"
                                );
                                uds_state
                                    .record_ops_audit(OpsAuditEntry {
                                        timestamp: Utc::now(),
                                        channel: uds_state.spec.channel,
                                        op: "security.uds_peer_cred_denied".to_string(),
                                        accepted: false,
                                        detail: reason,
                                    })
                                    .await;
                                drop(stream);
                                continue;
                            }

                            let svc = uds_router.clone();
                            tokio::spawn(async move {
                                let io = TokioIo::new(stream);
                                let hyper_svc = TowerToHyperService::new(
                                    svc.map_request(|req: hyper::Request<hyper::body::Incoming>| {
                                        let mut axum_req = req.map(axum::body::Body::new);
                                        axum_req.extensions_mut().insert(UdsTransportVerified);
                                        axum_req
                                    }),
                                );
                                if let Err(err) = HyperAutoBuilder::new(TokioExecutor::new())
                                    .serve_connection(io, hyper_svc)
                                    .await
                                {
                                    tracing::debug!(error = %err, "UDS connection ended");
                                }
                            });
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "UDS accept error");
                            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }
    });

    Ok(RunningDaemonServer {
        http_addr,
        uds_path,
        token_path,
        state,
        shutdown_tx,
        tcp_task,
        uds_task,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_status_effective_uid_and_checks_uid_match() {
        let sample =
            "Name:\tanimus-daemon\nUid:\t1000\t1000\t1000\t1000\nGid:\t1000\t1000\t1000\t1000\n";
        assert_eq!(parse_proc_status_effective_uid(sample), Some(1000));
        assert_eq!(parse_proc_status_effective_uid("Name:\tother\n"), None);
        assert!(verify_uds_peer_uid(1000, 1000));
        assert!(!verify_uds_peer_uid(1001, 1000));
    }
}
