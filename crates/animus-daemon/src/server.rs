use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use animus_core::fs_util::{ensure_private_dir, set_file_mode_0600, write_private_file};
use animus_protocol::config::decode_ed25519_pubkey_b64;
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::{get, patch, post};
use axum::{Extension, Router};
use chrono::Utc;
use ed25519_dalek::VerifyingKey;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder as HyperAutoBuilder;
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, UnixListener, UnixStream};
use tokio::sync::{watch, Mutex as AsyncMutex, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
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
use crate::crypto::{BoundedJtiReplayCache, MAX_JWT_REPLAY_JTI_ENTRIES};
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
    security_and_trace_middleware, PeerDirectSecurityConfig, PeerListenerVerified,
    UdsTransportVerified, MAX_HTTP_BODY_BYTES,
};
use crate::state::{DaemonState, OpsAuditEntry};
use crate::v02_routes::{
    get_memory_frame, get_memory_graph, get_self_improve, post_memory_decay, post_self_improve,
};
use crate::web_ui::web_ui_router;
use crate::workspace_changes::get_workspace_changes;

pub const MAX_CONCURRENT_UDS_CONNECTIONS: usize = 128;

pub fn control_plane_router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/healthz", get(get_healthz))
        .route("/readyz", get(get_readyz))
        .route("/mcp", post(handle_mcp_post).delete(handle_mcp_delete))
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
        .route("/api/v1/hot-reload", post(post_hot_reload))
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
        .route("/api/v1/memory/frame", get(get_memory_frame))
        .route("/api/v1/memory/graph", get(get_memory_graph))
        .route("/api/v1/memory/decay", post(post_memory_decay))
        .route(
            "/api/v1/evolve/self-improve",
            get(get_self_improve).post(post_self_improve),
        )
        .route("/.well-known/agent-card.json", get(get_agent_card))
        .route("/.well-known/agent.json", get(get_agent_card))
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

pub fn build_router(state: Arc<DaemonState>) -> Router {
    control_plane_router()
        .merge(data_plane_router())
        .merge(web_ui_router())
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            security_and_trace_middleware,
        ))
        .with_state(state)
}

pub const fn verify_uds_peer_uid(peer_uid: u32, expected_uid: u32) -> bool {
    peer_uid == expected_uid
}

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

fn build_peer_direct_security_config(
    state: &DaemonState,
    peer_addr: SocketAddr,
) -> Arc<PeerDirectSecurityConfig> {
    let live_cfg = state.current_config();
    let mut trusted_peers = HashMap::new();
    for peer in &live_cfg.peers {
        let peer_id = peer.id.trim();
        if peer_id.is_empty() {
            continue;
        }
        if let Ok(raw_key) = decode_ed25519_pubkey_b64(&peer.pubkey_b64) {
            if let Ok(vk) = VerifyingKey::from_bytes(&raw_key) {
                trusted_peers.insert(peer_id.to_string(), vk);
            }
        }
    }
    Arc::new(PeerDirectSecurityConfig {
        peer_bind_addr: Some(peer_addr.to_string()),
        trusted_peers,
        expected_audience: None,
        replay_cache: Arc::new(AsyncMutex::new(BoundedJtiReplayCache::new(
            MAX_JWT_REPLAY_JTI_ENTRIES,
        ))),
    })
}

pub struct RunningDaemonServer {
    pub http_addr: SocketAddr,
    pub peer_http_addr: Option<SocketAddr>,
    pub uds_path: PathBuf,
    pub token_path: PathBuf,
    state: Arc<DaemonState>,
    shutdown_tx: watch::Sender<bool>,
    tcp_task: JoinHandle<()>,
    peer_tcp_task: Option<JoinHandle<()>>,
    uds_task: JoinHandle<()>,
}

impl RunningDaemonServer {
    pub async fn shutdown(self) {
        self.state.shutdown_all_acp_bindings().await;
        self.state.noema.shutdown_all().await;
        let _ = self.shutdown_tx.send(true);
        let drain = Duration::from_secs(2);
        let mut tcp = self.tcp_task;
        let mut peer_tcp = self.peer_tcp_task;
        let mut uds = self.uds_task;
        if tokio::time::timeout(drain, &mut tcp).await.is_err() {
            tcp.abort();
            tracing::debug!("TCP graceful shutdown drain elapsed (active SSE client); closing");
        }
        if let Some(mut handle) = peer_tcp.take() {
            if tokio::time::timeout(drain, &mut handle).await.is_err() {
                handle.abort();
                tracing::debug!("peer TCP graceful shutdown drain elapsed; closing");
            }
        }
        if tokio::time::timeout(drain, &mut uds).await.is_err() {
            uds.abort();
            tracing::debug!("UDS graceful shutdown drain elapsed; closing");
        }
        if let Err(err) = tokio::fs::remove_file(&self.uds_path).await {
            if err.kind() != ErrorKind::NotFound {
                tracing::debug!(
                    error = %err,
                    path = %self.uds_path.display(),
                    "failed to remove UDS socket on shutdown"
                );
            }
        }
        if let Err(err) = tokio::fs::remove_file(&self.token_path).await {
            if err.kind() != ErrorKind::NotFound {
                tracing::debug!(
                    error = %err,
                    path = %self.token_path.display(),
                    "failed to remove local auth token on shutdown"
                );
            }
        }
    }
}

pub async fn start_dual_server(
    state: Arc<DaemonState>,
    bind_addr: &str,
) -> Result<RunningDaemonServer, DaemonError> {
    let router = build_router(Arc::clone(&state));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let token_path = state.local_auth_token_path.clone();
    let token_path_for_setup = token_path.clone();
    let token_payload = format!("{}\n", state.local_auth_token);
    tokio::task::spawn_blocking(move || -> Result<(), DaemonError> {
        if let Some(parent) = token_path_for_setup.parent() {
            ensure_private_dir(parent)?;
        }
        write_private_file(&token_path_for_setup, &token_payload)?;
        Ok(())
    })
    .await
    .map_err(|err| DaemonError::Internal(format!("blocking token setup task failed: {err}")))??;

    let tcp_listener = TcpListener::bind(bind_addr).await?;
    let http_addr = tcp_listener.local_addr()?;

    let uds_path = state.spec.uds_socket_path.clone();
    if let Some(parent) = uds_path.parent().map(Path::to_path_buf) {
        tokio::task::spawn_blocking(move || -> Result<(), DaemonError> {
            ensure_private_dir(&parent)?;
            Ok(())
        })
        .await
        .map_err(|err| {
            DaemonError::Internal(format!("blocking UDS directory setup task failed: {err}"))
        })??;
    }
    if let Err(err) = tokio::fs::remove_file(&uds_path).await {
        if err.kind() != ErrorKind::NotFound {
            return Err(DaemonError::Io(err));
        }
    }
    let uds_listener = UnixListener::bind(&uds_path)?;
    let uds_path_for_setup = uds_path.clone();
    let expected_uid = tokio::task::spawn_blocking(move || -> Result<u32, DaemonError> {
        set_file_mode_0600(&uds_path_for_setup)?;
        resolve_owner_uid_safe(&uds_path_for_setup)
    })
    .await
    .map_err(|err| {
        DaemonError::Internal(format!("blocking UDS permission setup task failed: {err}"))
    })??;

    let prime_id = state.noema.prime_locus_id().await;
    if let Some(prime_node) = state.noema.get_locus(&prime_id).await {
        let mut st = prime_node.state.write().await;
        st.bind_addr = Some(http_addr.to_string());
    }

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

    let configured_peer_bind = state
        .current_config()
        .daemon
        .peer_bind_addr
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let (peer_http_addr, peer_tcp_task) = if let Some(peer_bind) = configured_peer_bind {
        let peer_listener = TcpListener::bind(&peer_bind).await?;
        let peer_addr = peer_listener.local_addr()?;
        let peer_policy = build_peer_direct_security_config(&state, peer_addr);
        let peer_router = router
            .clone()
            .layer(Extension(PeerListenerVerified))
            .layer(Extension(peer_policy));
        let mut peer_shutdown = shutdown_rx.clone();
        let handle = tokio::spawn(async move {
            let server =
                axum::serve(peer_listener, peer_router).with_graceful_shutdown(async move {
                    let _ = peer_shutdown.wait_for(|v| *v).await;
                });
            if let Err(err) = server.await {
                tracing::error!(error = %err, "peer TCP HTTP server terminated with error");
            }
        });
        (Some(peer_addr), Some(handle))
    } else {
        (None, None)
    };

    let uds_router = router;
    let uds_state = Arc::clone(&state);
    let mut uds_shutdown = shutdown_rx;
    let uds_task = tokio::spawn(async move {
        let uds_semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_UDS_CONNECTIONS));
        let mut uds_conns = JoinSet::new();
        loop {
            while uds_conns.try_join_next().is_some() {}
            tokio::select! {
                _ = async { let _ = uds_shutdown.wait_for(|v| *v).await; } => {
                    uds_conns.abort_all();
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

                            let Ok(permit) = Arc::clone(&uds_semaphore).try_acquire_owned() else {
                                tracing::warn!(
                                    channel = %uds_state.spec.channel,
                                    max_connections = MAX_CONCURRENT_UDS_CONNECTIONS,
                                    "UDS connection concurrency cap reached; dropping connection"
                                );
                                drop(stream);
                                continue;
                            };

                            let svc = uds_router.clone();
                            uds_conns.spawn(async move {
                                let _permit = permit;
                                let io = TokioIo::new(stream);
                                let hyper_svc = TowerToHyperService::new(
                                    svc.map_request(|req: hyper::Request<hyper::body::Incoming>| {
                                        let mut axum_req = req.map(axum::body::Body::new);
                                        axum_req.extensions_mut().insert(UdsTransportVerified);
                                        axum_req
                                    }),
                                );
                                let mut builder = HyperAutoBuilder::new(TokioExecutor::new());
                                builder
                                    .http1()
                                    .timer(TokioTimer::new())
                                    .header_read_timeout(Duration::from_secs(15));
                                if let Err(err) = builder.serve_connection(io, hyper_svc).await {
                                    tracing::debug!(error = %err, "UDS connection ended");
                                }
                            });
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "UDS accept error");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }
    });

    Ok(RunningDaemonServer {
        http_addr,
        peer_http_addr,
        uds_path,
        token_path,
        state,
        shutdown_tx,
        tcp_task,
        peer_tcp_task,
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

    #[tokio::test]
    async fn peer_bind_addr_listener_enforces_ed25519_jwt_and_path_allowlist() {
        use crate::crypto::DeviceIdentity;
        use animus_core::profile::init_profile;
        use animus_protocol::config::StaticPeerConfig;
        use animus_protocol::{Channel, ProfileConfig};

        let probe = TcpListener::bind("127.0.0.1:0").await.expect("probe port");
        let peer_port = probe.local_addr().expect("probe addr").port();
        drop(probe);

        let dir = tempfile::Builder::new()
            .prefix("animus-peer-srv-")
            .tempdir_in("/tmp")
            .expect("tempdir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init_profile");

        let caller_identity = DeviceIdentity::ephemeral(Channel::Dev).expect("caller identity");
        let mut cfg = ProfileConfig::default();
        cfg.daemon.peer_bind_addr = Some(format!("127.0.0.1:{peer_port}"));
        cfg.peers = vec![StaticPeerConfig {
            id: "peer-caller".to_string(),
            endpoint: "http://127.0.0.1:19999".to_string(),
            pubkey_b64: caller_identity.public_key_b64url(),
            capabilities: vec!["mesh".to_string(), "noema".to_string()],
        }];

        let state = DaemonState::new(spec, cfg, None).expect("state");
        let running = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
            .await
            .expect("start_dual_server");
        let peer_addr = running
            .peer_http_addr
            .expect("peer_http_addr must be bound");
        let base = format!("http://{peer_addr}");
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("reqwest client");

        let card_resp = client
            .get(format!("{base}/.well-known/agent.json"))
            .send()
            .await
            .expect("get agent.json");
        assert_eq!(card_resp.status(), reqwest::StatusCode::OK);

        let browser_resp = client
            .get(format!("{base}/.well-known/agent.json"))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .expect("browser origin");
        assert_eq!(browser_resp.status(), reqwest::StatusCode::FORBIDDEN);

        let forbidden_path = client
            .get(format!("{base}/api/v1/sessions"))
            .send()
            .await
            .expect("forbidden path");
        assert_eq!(forbidden_path.status(), reqwest::StatusCode::FORBIDDEN);

        let unauth_mesh = client
            .get(format!("{base}/api/v1/mesh/hosts"))
            .send()
            .await
            .expect("unauth mesh");
        assert_eq!(unauth_mesh.status(), reqwest::StatusCode::UNAUTHORIZED);

        let jwt = caller_identity
            .sign_a2a_bearer_jwt("peer-caller", &base, b"", 60)
            .expect("mint jwt");
        let ok_mesh = client
            .get(format!("{base}/api/v1/mesh/hosts"))
            .header("Authorization", format!("Bearer {jwt}"))
            .send()
            .await
            .expect("authed mesh");
        assert_eq!(ok_mesh.status(), reqwest::StatusCode::OK);

        let replay_mesh = client
            .get(format!("{base}/api/v1/mesh/hosts"))
            .header("Authorization", format!("Bearer {jwt}"))
            .send()
            .await
            .expect("replay mesh");
        assert_eq!(replay_mesh.status(), reqwest::StatusCode::UNAUTHORIZED);

        running.shutdown().await;
    }
}
