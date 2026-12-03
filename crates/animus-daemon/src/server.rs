//! Unified Axum Router and dual-transport server (0600 Unix Domain Socket + localhost HTTP).

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use animus_core::fs_util::{ensure_private_dir, set_file_mode_0600};
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::{get, patch, post};
use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperAutoBuilder;
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tower::ServiceExt;

use crate::a2a::{
    get_agent_card, get_extended_agent_card_http, get_task_or_subscribe_http, get_tasks_http,
    post_a2a_jsonrpc, post_message_send_http, post_message_stream_http, post_task_action_http,
};
use crate::api::{
    create_approval, create_session, decide_approval, get_artifact, get_health, get_ops_status,
    get_session, handle_hook, list_approvals, list_sessions, post_artifact_action, post_ops_action,
    prompt_session, rollover_session, set_session_genui_mode, stream_events,
};
use crate::error::DaemonError;
use crate::mcp::{handle_mcp_delete, handle_mcp_post};
use crate::security_mw::{security_and_trace_middleware, MAX_HTTP_BODY_BYTES};
use crate::state::DaemonState;

/// Builds the complete `animus-daemon` Axum router combining Control Plane MCP,
/// Desktop/Web Control API, and Google A2A `v1.0.1` (JSON-RPC + HTTP+JSON+SSE).
pub fn build_router(state: Arc<DaemonState>) -> Router {
    Router::new()
        // Control Plane Streamable HTTP MCP (hard capped <= 2 tools)
        .route("/mcp", post(handle_mcp_post).delete(handle_mcp_delete))
        // Desktop / Web Control API
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/sessions", get(list_sessions).post(create_session))
        .route("/api/v1/sessions/{id}", get(get_session))
        .route("/api/v1/sessions/{id}/prompt", post(prompt_session))
        .route(
            "/api/v1/sessions/{id}/genui-mode",
            patch(set_session_genui_mode).post(set_session_genui_mode),
        )
        .route("/api/v1/sessions/{id}/rollover", post(rollover_session))
        .route("/api/v1/events", get(stream_events))
        .route("/api/v1/artifacts/{id}", get(get_artifact))
        .route("/api/v1/artifacts/{id}/action", post(post_artifact_action))
        .route(
            "/api/v1/approvals",
            get(list_approvals).post(create_approval),
        )
        .route("/api/v1/approvals/{id}", post(decide_approval))
        .route("/api/v1/approvals/{id}/decide", post(decide_approval))
        .route("/api/v1/hooks/{event}", post(handle_hook))
        .route("/api/v1/ops/status", get(get_ops_status))
        .route("/api/v1/ops/action", post(post_ops_action))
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
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn(security_and_trace_middleware))
        .with_state(state)
}

/// Handle to a running dual-transport [`DaemonServer`] (TCP HTTP + 0600 UDS).
pub struct RunningDaemonServer {
    pub http_addr: SocketAddr,
    pub uds_path: PathBuf,
    shutdown_tx: watch::Sender<bool>,
    tcp_task: JoinHandle<()>,
    uds_task: JoinHandle<()>,
}

impl RunningDaemonServer {
    /// Signals both TCP and UDS listeners to stop gracefully (bounded drain for long-lived SSE
    /// connections) and cleans up the socket file.
    pub async fn shutdown(self) {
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
    }
}

/// Starts both the localhost TCP HTTP server (`bind_addr`) and the channel-isolated `0600` UDS server.
pub async fn start_dual_server(
    state: Arc<DaemonState>,
    bind_addr: &str,
) -> Result<RunningDaemonServer, DaemonError> {
    let router = build_router(Arc::clone(&state));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    // 1. Bind localhost HTTP listener
    let tcp_listener = TcpListener::bind(bind_addr).await?;
    let http_addr = tcp_listener.local_addr()?;

    // 2. Bind channel-isolated 0600 Unix Domain Socket
    let uds_path = state.spec.uds_socket_path.clone();
    if let Some(parent) = uds_path.parent() {
        ensure_private_dir(parent)?;
    }
    if uds_path.exists() {
        let _ = fs::remove_file(&uds_path);
    }
    let uds_listener = UnixListener::bind(&uds_path)?;
    set_file_mode_0600(&uds_path)?;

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

    // Spawn UDS Hyper/Axum server serving the exact same router over 0600 UDS!
    let uds_router = router;
    let mut uds_shutdown = shutdown_rx;
    let uds_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = uds_shutdown.wait_for(|v| *v) => {
                    break;
                }
                accept_res = uds_listener.accept() => {
                    match accept_res {
                        Ok((stream, _addr)) => {
                            let svc = uds_router.clone();
                            tokio::spawn(async move {
                                let io = TokioIo::new(stream);
                                let hyper_svc = TowerToHyperService::new(
                                    svc.map_request(|req: hyper::Request<hyper::body::Incoming>| {
                                        req.map(axum::body::Body::new)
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
                        }
                    }
                }
            }
        }
    });

    Ok(RunningDaemonServer {
        http_addr,
        uds_path,
        shutdown_tx,
        tcp_task,
        uds_task,
    })
}
