use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{AcpProcessConfig, AcpWarmPool, MockTransportFactory};
use animus_core::gene_store::{GeneAsset, GeneCommitPolicy};
use animus_core::profile::{evolution_dir_for, init_profile, memory_dir_for, write_private_file};
use animus_core::self_improve::{
    MockGateRunner, MockPatchExecutor, MockPrPublisher, SelfImproveOrchestrator,
};
use animus_daemon::crypto::verify_agent_card_signature;
use animus_daemon::{
    parse_local_auth_required_value, run_daemon_cli_args, start_dual_server, verify_uds_peer_uid,
    DaemonState, RelayConnector, RelayConnectorConfig,
};
use animus_protocol::a2a::{AgentCard, RelayEnvelope, RelayFrame};
use animus_protocol::{
    AcpProviderKind, AiMemoryFrame, Channel, ChannelSpec, GeneComponent, HotReloadReport,
    MemoryDecayReport, MemoryGraphResponse, MeshAgentDescriptor, MeshAgentStatus,
    MeshControlAction, MeshDispatchResponse, MeshDispatchStatus, MeshHostSummary,
    MeshHostsResponse, MeshTransportKind, ProfileConfig, SelfImproveResponse, SelfPrStage,
};
use axum::extract::ws::{Message as AxumWsMessage, WebSocket, WebSocketUpgrade};
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixStream};
use tokio::sync::{mpsc, watch};

async fn boot_v02_daemon(
    channel: Channel,
    with_mock_acp: bool,
) -> (
    tempfile::TempDir,
    Arc<DaemonState>,
    animus_daemon::RunningDaemonServer,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("av2-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(channel, dir.path().join(channel.profile_dir_name()));
    init_profile(&spec, false).unwrap();
    let config = animus_core::profile::load_profile(&spec).unwrap().config;

    let acp_pool = if with_mock_acp {
        let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &config.acp).unwrap();
        let pool =
            AcpWarmPool::with_factory(acp_cfg, Arc::new(MockTransportFactory::new())).unwrap();
        pool.warm_up().await.unwrap();
        Some(Arc::new(pool))
    } else {
        None
    };

    let state = DaemonState::new(spec, config, acp_pool).unwrap();
    let server = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
        .await
        .unwrap();
    let base_url = format!("http://{}", server.http_addr);
    (dir, state, server, base_url)
}

async fn raw_uds_http(
    socket_path: &std::path::Path,
    method: &str,
    path: &str,
    extra_headers: &str,
    body: &str,
) -> (u16, serde_json::Value) {
    let mut stream = UnixStream::connect(socket_path).await.expect("connect UDS");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut raw))
        .await
        .expect("UDS response timed out")
        .unwrap();
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP response header boundary");
    let headers = std::str::from_utf8(&raw[..sep]).unwrap();
    let status = headers
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    let json = serde_json::from_slice(&raw[sep + 4..]).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn mesh_hosts_agents_dispatch_session_control_and_antigravity_guard() {
    let (_dir, state, srv, base_url) = boot_v02_daemon(Channel::Dev, true).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. List Mesh hosts -> local host with discovered agents (Antigravity ready via warm pool).
    let hosts_resp = http
        .get(format!("{base_url}/api/v1/mesh/hosts"))
        .header(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(hosts_resp.status(), 200);
    assert_eq!(
        hosts_resp
            .headers()
            .get("traceparent")
            .and_then(|v| v.to_str().ok()),
        Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01")
    );
    let hosts: MeshHostsResponse = hosts_resp.json().await.unwrap();
    assert_eq!(hosts.local_host_id, state.harness_id);
    assert_eq!(hosts.online_hosts, 1);
    assert!(hosts.total_agents >= 5);

    // 2. Host agents endpoint works for both canonical ID and "local", returns 404 RFC 9457 for unknown.
    let agents_res = http
        .get(format!("{base_url}/api/v1/mesh/hosts/local/agents"))
        .send()
        .await
        .unwrap();
    assert_eq!(agents_res.status(), 200);
    let agents_body: serde_json::Value = agents_res.json().await.unwrap();
    assert_eq!(agents_body["hostId"], state.harness_id);
    let agy_entry = agents_body["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["provider"] == "antigravity")
        .expect("antigravity descriptor present");
    assert_eq!(agy_entry["available"], true);
    assert_eq!(agy_entry["capabilities"]["forbidCustomAgentFlag"], true);

    let missing_host = http
        .get(format!("{base_url}/api/v1/mesh/hosts/ghost-host/agents"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_host.status(), 404);
    assert_eq!(
        missing_host
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );

    // 3. Antigravity custom `--agent` flag MUST be rejected with 400 RFC 9457 Problem Details!
    let forbidden_disp = http
        .post(format!("{base_url}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": "local",
            "targetProvider": "antigravity",
            "action": "prompt",
            "prompt": "Hello",
            "metadata": {
                "extraArgs": ["--agent=custom-trap"]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_disp.status(), 400);
    assert_eq!(
        forbidden_disp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );

    // 4. Local dispatch to Antigravity (via mock ACP pool) returns reply + Tier 1 GenUI card!
    let disp_resp: MeshDispatchResponse = http
        .post(format!("{base_url}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": "local",
            "targetProvider": "antigravity",
            "action": "prompt",
            "prompt": "Summarize workspace health"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disp_resp.status, MeshDispatchStatus::Completed);
    assert_eq!(disp_resp.provider, AcpProviderKind::Antigravity);
    assert!(disp_resp
        .reply
        .as_deref()
        .unwrap_or("")
        .contains("Summarize workspace health"));
    assert_eq!(disp_resp.genui_cards.len(), 1);
    let sid = disp_resp.session_id.clone();

    // 5. Interactive session control verbs: steer -> interrupt -> fork -> attach -> cancel!
    let steer: MeshDispatchResponse = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/steer",
            state.harness_id, sid
        ))
        .json(&serde_json::json!({
            "targetProvider": "antigravity",
            "prompt": "Prioritize security tests first"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(steer.status, MeshDispatchStatus::Completed);
    assert!(steer
        .reply
        .as_deref()
        .unwrap_or("")
        .contains("Prioritize security tests first"));

    let interrupt: MeshDispatchResponse = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/interrupt",
            state.harness_id, sid
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(interrupt.status, MeshDispatchStatus::Completed);
    assert!(interrupt
        .reply
        .as_deref()
        .unwrap_or("")
        .contains("Interrupted"));

    let forked: MeshDispatchResponse = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/fork",
            state.harness_id, sid
        ))
        .json(&serde_json::json!({ "targetProvider": "claude-code" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(forked.status, MeshDispatchStatus::Completed);
    assert_ne!(forked.session_id, sid);
    assert_eq!(forked.provider, AcpProviderKind::ClaudeCode);

    let attached: MeshDispatchResponse = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/attach",
            state.harness_id, forked.session_id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(attached.status, MeshDispatchStatus::Running);

    let canceled: MeshDispatchResponse = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/cancel",
            state.harness_id, sid
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(canceled.status, MeshDispatchStatus::Completed);

    // 6. Unknown session returns 404; invalid action returns 400; offline host on dispatch returns 503.
    let bad_sess = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/missing-sess/interrupt",
            state.harness_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_sess.status(), 404);

    let bad_verb = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/reboot",
            state.harness_id, sid
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_verb.status(), 400);

    let offline_dispatch = http
        .post(format!("{base_url}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": "offline-node.example.com",
            "action": "prompt",
            "prompt": "ping"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(offline_dispatch.status(), 503);

    srv.shutdown().await;
}

#[tokio::test]
async fn cross_daemon_direct_a2a_peer_mesh_dispatch_and_steer() {
    let (_dir_a, state_a, srv_a, url_a) = boot_v02_daemon(Channel::Dev, false).await;
    let (_dir_b, state_b, srv_b, url_b) = boot_v02_daemon(Channel::Stable, true).await;

    // Register Daemon B as a Direct A2A Mesh peer inside Daemon A.
    let mut peer_b = state_b.mesh.local_host_summary(&state_b).await;
    peer_b.host_id = "peer-b.example.com".to_string();
    peer_b.transport = MeshTransportKind::DirectA2a;
    peer_b.endpoint_url = Some(url_b.clone());
    state_a.mesh.upsert_remote_host(peer_b).await;

    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Verify Daemon A reports 2 online hosts.
    let hosts: MeshHostsResponse = http
        .get(format!("{url_a}/api/v1/mesh/hosts"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hosts.online_hosts, 2);

    // Dispatch from Daemon A -> Daemon B!
    // (Daemon B receives targetHostId="peer-b.example.com" which is not its harness_id, so register alias or use Daemon B's actual harness_id!)
    let mut peer_b_exact = state_b.mesh.local_host_summary(&state_b).await;
    peer_b_exact.transport = MeshTransportKind::DirectA2a;
    peer_b_exact.endpoint_url = Some(url_b.clone());
    let peer_b_id = peer_b_exact.host_id.clone();
    state_a.mesh.upsert_remote_host(peer_b_exact).await;

    let disp: MeshDispatchResponse = http
        .post(format!("{url_a}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": peer_b_id,
            "targetProvider": "antigravity",
            "action": "prompt",
            "prompt": "Cross-host hello from Daemon A"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disp.status, MeshDispatchStatus::Completed);
    assert_eq!(disp.host_id, state_b.harness_id);
    assert!(disp
        .reply
        .as_deref()
        .unwrap_or("")
        .contains("Cross-host hello from Daemon A"));
    assert_eq!(disp.genui_cards.len(), 1);

    // Steer the session created on Daemon B remotely via Daemon A!
    let steered: MeshDispatchResponse = http
        .post(format!(
            "{url_a}/api/v1/mesh/sessions/{}/{}/steer",
            state_b.harness_id, disp.session_id
        ))
        .json(&serde_json::json!({ "prompt": "Focus on cross-host verification" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(steered.status, MeshDispatchStatus::Completed);
    assert!(steered
        .reply
        .as_deref()
        .unwrap_or("")
        .contains("Focus on cross-host verification"));

    srv_a.shutdown().await;
    srv_b.shutdown().await;
}

#[tokio::test]
async fn relay_ws_reports_local_agents_and_handles_bidirectional_mesh_dispatch() {
    let (_dir, state, srv, base_url) = boot_v02_daemon(Channel::Dev, true).await;

    let (auth_agents_tx, mut auth_agents_rx) =
        mpsc::unbounded_channel::<Vec<MeshAgentDescriptor>>();
    let (inbound_result_tx, mut inbound_result_rx) = mpsc::unbounded_channel::<serde_json::Value>();

    let ws_app = Router::new().route(
        "/relay/v1/connect",
        get(move |ws: WebSocketUpgrade| {
            let auth_agents_tx = auth_agents_tx.clone();
            let inbound_result_tx = inbound_result_tx.clone();
            async move {
                ws.on_upgrade(move |socket: WebSocket| async move {
                    let (mut sink, mut stream) = socket.split();

                    // 1. Send auth.challenge
                    let chal = RelayEnvelope::v1(RelayFrame::AuthChallenge {
                        nonce: "mesh-nonce-001".to_string(),
                        ts: Utc::now().timestamp_millis(),
                        hub_origin: "https://relay.example.com".to_string(),
                    });
                    let _ = sink
                        .send(AxumWsMessage::Text(
                            serde_json::to_string(&chal).unwrap().into(),
                        ))
                        .await;

                    // 2. Receive auth.verify and inspect attached `agents[]`
                    if let Some(Ok(AxumWsMessage::Text(raw))) = stream.next().await {
                        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
                        assert_eq!(val["type"], "auth.verify");
                        let agents: Vec<MeshAgentDescriptor> =
                            serde_json::from_value(val["agents"].clone()).unwrap();
                        let _ = auth_agents_tx.send(agents);
                    }

                    // 3. Send auth.ok
                    let ok = RelayEnvelope::v1(RelayFrame::AuthOk {
                        epoch: 1,
                        hub_key_id: "hub-k1".to_string(),
                        hub_pub_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
                        server_time: Utc::now().timestamp_millis(),
                        heartbeat_ms: 60_000,
                    });
                    let _ = sink
                        .send(AxumWsMessage::Text(
                            serde_json::to_string(&ok).unwrap().into(),
                        ))
                        .await;

                    // 4. Push remote host presence (`mesh.hosts`) to daemon
                    let remote_host = MeshHostSummary {
                        host_id: "remote-gpu.example.com".to_string(),
                        hostname: "remote-gpu.example.com".to_string(),
                        os: "linux".to_string(),
                        arch: "x86_64".to_string(),
                        channel: Channel::Dev,
                        version: "0.1.1".to_string(),
                        online: true,
                        transport: MeshTransportKind::RelayWs,
                        endpoint_url: Some("https://relay.example.com/a2a/remote-gpu".to_string()),
                        last_seen_at: Utc::now().to_rfc3339(),
                        agents: vec![MeshAgentDescriptor {
                            agent_id: "remote-gpu.example.com:codex".to_string(),
                            host_id: "remote-gpu.example.com".to_string(),
                            provider: AcpProviderKind::Codex,
                            display_name: "Codex ACP".to_string(),
                            version: "1.2.0".to_string(),
                            available: true,
                            status: MeshAgentStatus::Ready,
                            active_sessions: 0,
                            capabilities: AcpProviderKind::Codex.default_capabilities(),
                            tags: vec!["remote".to_string()],
                        }],
                        active_session_count: 0,
                    };
                    let presence = serde_json::json!({
                        "v": 1,
                        "type": "mesh.hosts",
                        "hosts": [remote_host]
                    });
                    let _ = sink
                        .send(AxumWsMessage::Text(presence.to_string().into()))
                        .await;

                    // 5. Send inbound `mesh.dispatch` from Hub -> Daemon
                    let hub_dispatch = serde_json::json!({
                        "v": 1,
                        "type": "mesh.dispatch",
                        "dispatchId": "disp-hub-001",
                        "request": {
                            "targetHostId": "local",
                            "targetProvider": "antigravity",
                            "action": "prompt",
                            "prompt": "Relay inbound mesh task"
                        }
                    });
                    let _ = sink
                        .send(AxumWsMessage::Text(hub_dispatch.to_string().into()))
                        .await;

                    // 6. Listen for daemon's `mesh.dispatch.result` AND outbound `mesh.dispatch`
                    while let Some(Ok(AxumWsMessage::Text(raw))) = stream.next().await {
                        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
                            continue;
                        };
                        match val.get("type").and_then(|v| v.as_str()) {
                            Some("mesh.dispatch.result") => {
                                let _ = inbound_result_tx.send(val);
                            }
                            Some("mesh.dispatch") => {
                                // Daemon forwarded a dispatch to remote-gpu.example.com via Relay!
                                let did = val["dispatchId"].as_str().unwrap().to_string();
                                let reply_frame = serde_json::json!({
                                    "v": 1,
                                    "type": "mesh.dispatch.result",
                                    "dispatchId": did,
                                    "response": {
                                        "dispatchId": did,
                                        "hostId": "remote-gpu.example.com",
                                        "agentId": "remote-gpu.example.com:codex",
                                        "provider": "codex",
                                        "sessionId": "remote-sess-99",
                                        "status": "completed",
                                        "reply": "Executed remotely on remote-gpu.example.com",
                                        "genuiCards": [],
                                        "latencyMs": 12
                                    }
                                });
                                let _ = sink
                                    .send(AxumWsMessage::Text(reply_frame.to_string().into()))
                                    .await;
                            }
                            _ => {}
                        }
                    }
                })
            }
        }),
    );

    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_addr = ws_listener.local_addr().unwrap();
    let ws_server = tokio::spawn(async move {
        let _ = axum::serve(ws_listener, ws_app).await;
    });

    let mut relay_cfg = RelayConnectorConfig::from_state(&state);
    relay_cfg.relay_url = format!("ws://{ws_addr}/relay/v1/connect");
    let connector = RelayConnector::new(Arc::clone(&state), relay_cfg);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let relay_task = tokio::spawn(async move {
        connector.run_until_shutdown(shutdown_rx).await;
    });

    // Assert auth.verify carried discovered local agents
    let reported_agents = tokio::time::timeout(Duration::from_secs(5), auth_agents_rx.recv())
        .await
        .unwrap()
        .expect("auth.verify agents received");
    assert!(reported_agents.len() >= 5);

    // Assert inbound mesh.dispatch from Relay executed locally & replied with genuiCards
    let hub_res = tokio::time::timeout(Duration::from_secs(5), inbound_result_rx.recv())
        .await
        .unwrap()
        .expect("mesh.dispatch.result received");
    assert_eq!(hub_res["dispatchId"], "disp-hub-001");
    assert_eq!(hub_res["response"]["status"], "completed");
    assert!(!hub_res["response"]["genuiCards"]
        .as_array()
        .unwrap()
        .is_empty());

    // Assert Daemon's Mesh HTTP API dispatches to remote RelayWs host!
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let remote_resp: MeshDispatchResponse = http
        .post(format!("{base_url}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": "remote-gpu.example.com",
            "targetProvider": "codex",
            "action": MeshControlAction::Prompt,
            "prompt": "Run remote codex build"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(remote_resp.host_id, "remote-gpu.example.com");
    assert_eq!(remote_resp.status, MeshDispatchStatus::Completed);
    assert_eq!(
        remote_resp.reply.as_deref(),
        Some("Executed remotely on remote-gpu.example.com")
    );

    let _ = shutdown_tx.send(true);
    let _ = relay_task.await;
    ws_server.abort();
    srv.shutdown().await;
}

#[tokio::test]
async fn hot_reload_increments_generation_rebuilds_agent_card_and_rejects_bad_config() {
    let (_dir, state, srv, base_url) = boot_v02_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Seed initial gene commit
    let policy = GeneCommitPolicy::default();
    state
        .gene_store
        .commit_tree(
            vec![GeneAsset::text(
                "c1/role.md",
                GeneComponent::C1,
                "Keep channel isolation strict.",
            )],
            "seed-v1",
            &policy,
        )
        .unwrap();

    // 1. Fetch initial signed AgentCard + ETag -> confirm 304 on repeat
    let resp1 = http
        .get(format!("{base_url}/.well-known/agent-card.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp1.status(), 200);
    let etag1 = resp1
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let card1: AgentCard = resp1.json().await.unwrap();
    assert!(verify_agent_card_signature(&card1, &state.identity.verifying_key()).unwrap());

    let not_mod = http
        .get(format!("{base_url}/.well-known/agent-card.json"))
        .header("if-none-match", &etag1)
        .send()
        .await
        .unwrap();
    assert_eq!(not_mod.status(), 304);

    // 2. Update config.toml + commit new gene tree with C6 skill
    let raw_cfg = std::fs::read_to_string(&state.spec.config_file).unwrap();
    let updated_cfg = raw_cfg
        .replace(
            "agent_name = \"animus-harness\"",
            "agent_name = \"animus-hot-reloaded\"",
        )
        .replace(
            "agent_description = \"Self-evolving Generative UI & ACP agent harness\"",
            "agent_description = \"Zero-restart hot reloaded mesh daemon\"",
        );
    write_private_file(&state.spec.config_file, &updated_cfg).unwrap();

    state
        .gene_store
        .commit_tree(
            vec![
                GeneAsset::text(
                    "c1/role.md",
                    GeneComponent::C1,
                    "Keep channel isolation strict.",
                ),
                GeneAsset::text(
                    "c6/mesh.md",
                    GeneComponent::C6,
                    "Cross-host mesh dispatch handbook.",
                )
                .with_autotriggers(vec!["mesh".to_string()])
                .with_description("Mesh dispatch progressive skill"),
            ],
            "seed-v2",
            &policy,
        )
        .unwrap();

    // 3. Trigger POST /api/v1/hot-reload -> generation=1, agentCardRebuilt=true, genes=2
    let report1: HotReloadReport = http
        .post(format!("{base_url}/api/v1/hot-reload"))
        .json(&serde_json::json!({
            "reason": "Apply new mesh skill and agent metadata"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(report1.generation, 1);
    assert!(report1.agent_card_rebuilt);
    assert_eq!(report1.active_gene_count, 2);
    assert!(report1.active_rule_count >= 2);
    assert!(report1.reloaded_components.contains(&"config".to_string()));
    assert!(report1.reloaded_components.contains(&"harness".to_string()));
    assert!(report1
        .reloaded_components
        .contains(&"agent_card".to_string()));

    // 4. Previous ETag MUST now return 200 with NEW ETag, NEW card name, and valid JWS signature!
    let resp2 = http
        .get(format!("{base_url}/.well-known/agent-card.json"))
        .header("if-none-match", &etag1)
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), 200);
    let etag2 = resp2
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_ne!(etag1, etag2);
    let card2: AgentCard = resp2.json().await.unwrap();
    assert!(card2.name.contains("animus-hot-reloaded"));
    assert_eq!(card2.description, "Zero-restart hot reloaded mesh daemon");
    assert!(verify_agent_card_signature(&card2, &state.identity.verifying_key()).unwrap());

    // 5. Second hot-reload monotonically increments generation -> 2
    let report2: HotReloadReport = http
        .post(format!("{base_url}/api/v1/hot-reload"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(report2.generation, 2);

    // 6. Invalid TOML on disk returns 400 RFC 9457 without corrupting live config!
    write_private_file(&state.spec.config_file, "this is = [not valid toml").unwrap();
    let bad_reload = http
        .post(format!("{base_url}/api/v1/hot-reload"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_reload.status(), 400);
    assert_eq!(
        bad_reload
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );
    assert_eq!(state.current_config().a2a.agent_name, "animus-hot-reloaded");

    srv.shutdown().await;
}

#[tokio::test]
async fn v02_memory_and_self_improve_routes_enforce_budget_and_guarded_lane() {
    let (_dir, state, srv, base_url) = boot_v02_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let policy = GeneCommitPolicy::default();
    state
        .gene_store
        .commit_tree(
            vec![
                GeneAsset::text(
                    "c1/identity.md",
                    GeneComponent::C1,
                    "Verify Ed25519 attestation before consuming single-use nonce.",
                ),
                GeneAsset::text(
                    "c6/mesh.md",
                    GeneComponent::C6,
                    "Progressive skill content for mesh dispatch.",
                )
                .with_autotriggers(vec!["mesh".to_string()])
                .with_description("Mesh dispatch guide"),
            ],
            "memory-seed",
            &policy,
        )
        .unwrap();

    // 1. GET /api/v1/memory/frame validates <= 3072 bytes & stable prefix ordering!
    let frame: AiMemoryFrame = http
        .get(format!(
            "{base_url}/api/v1/memory/frame?maxBytes=3072&taskHint=mesh+dispatch"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(frame.validate_budget());
    assert!(frame.used_bytes <= 3072);
    assert_eq!(frame.prefix_hash, frame.compute_stable_prefix_hash());
    assert!(!frame.slots.is_empty());

    // Invalid maxBytes < 256 returns 400
    let bad_frame = http
        .get(format!("{base_url}/api/v1/memory/frame?maxBytes=64"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_frame.status(), 400);

    // 2. GET /api/v1/memory/graph returns in-memory C6 skills with zero local causal-graph.json / skill-index.json
    let graph: MemoryGraphResponse = http
        .get(format!("{base_url}/api/v1/memory/graph"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(graph.total_edges, 0);
    assert_eq!(graph.skills.len(), 1);
    assert_eq!(graph.skills[0].name, "mesh");

    assert!(!memory_dir_for(&state.spec)
        .join("causal-graph.json")
        .exists());
    assert!(!memory_dir_for(&state.spec)
        .join("skill-index.json")
        .exists());

    // 3. POST /api/v1/memory/decay returns zero-op report (external MemoryProvider owns decay)
    let decay_dry: MemoryDecayReport = http
        .post(format!("{base_url}/api/v1/memory/decay"))
        .json(&serde_json::json!({
            "halfLifeDays": 14.0,
            "pruneThreshold": 0.15,
            "dryRun": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(decay_dry.dry_run);
    assert_eq!(decay_dry.evaluated_edges, 0);

    let bad_decay = http
        .post(format!("{base_url}/api/v1/memory/decay"))
        .json(&serde_json::json!({ "halfLifeDays": -5.0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_decay.status(), 400);

    // 4a. Clean profile POST /api/v1/evolve/self-improve defaults to dryRun=true with 0 defects
    let clean_dry: SelfImproveResponse = http
        .post(format!("{base_url}/api/v1/evolve/self-improve"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(clean_dry.dry_run);
    assert_eq!(clean_dry.diagnosed_defects, 0);
    assert!(clean_dry.runs.is_empty());

    // 4b. Seed a real RevertTelemetry breach -> dryRun=true diagnoses and persists DryRunComplete!
    for i in 0..4 {
        state
            .evolution
            .record_applied_outcome(format!("prop-revert-{i}"), GeneComponent::C8, i < 3, None)
            .unwrap();
    }
    let dry_run: SelfImproveResponse = http
        .post(format!("{base_url}/api/v1/evolve/self-improve"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(dry_run.dry_run);
    assert_eq!(dry_run.runs.len(), 1);
    assert_eq!(dry_run.runs[0].stage, SelfPrStage::DryRunComplete);

    // 4c. Permanent Fail-Closed UI Visual Audit Gate enforced through daemon HTTP route!
    let evo_dir = evolution_dir_for(&state.spec);
    let ui_reject_orch = SelfImproveOrchestrator::with_components(
        &evo_dir,
        state.current_config().evolution,
        Arc::new(
            MockPatchExecutor::with_diff(
                "diff --git a/web/app/public/styles.css b/web/app/public/styles.css\n+body { color: #fff; }\n",
            )
            .with_changed_files(vec!["web/app/public/styles.css".to_string()]),
        ),
        Arc::new(MockGateRunner::all_pass()),
        Arc::new(MockPrPublisher::default()),
    );
    state.set_self_improve_orchestrator(Some(Arc::new(ui_reject_orch)));

    let ui_blocked: SelfImproveResponse = http
        .post(format!("{base_url}/api/v1/evolve/self-improve"))
        .json(&serde_json::json!({
            "dryRun": false,
            "autoOpenPr": true,
            "provider": "antigravity"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ui_blocked.runs.len(), 1);
    assert_eq!(ui_blocked.runs[0].stage, SelfPrStage::Rejected);
    assert!(ui_blocked.runs[0].summary.contains("UI visual audit gate"));
    assert!(ui_blocked.runs[0].approval_challenge_id.is_none());

    // 4d. Valid non-UI patch passes all 4 gates -> opens PR & binds real Guarded approval challenge!
    let pass_orch = SelfImproveOrchestrator::with_components(
        &evo_dir,
        state.current_config().evolution,
        Arc::new(
            MockPatchExecutor::with_diff(
                "diff --git a/crates/animus-core/src/evolution.rs b/crates/animus-core/src/evolution.rs\n+// hardened telemetry window\n",
            )
            .with_changed_files(vec!["crates/animus-core/src/evolution.rs".to_string()]),
        ),
        Arc::new(MockGateRunner::all_pass()),
        Arc::new(MockPrPublisher::default()),
    );
    state.set_self_improve_orchestrator(Some(Arc::new(pass_orch)));

    let guarded: SelfImproveResponse = http
        .post(format!("{base_url}/api/v1/evolve/self-improve"))
        .json(&serde_json::json!({
            "dryRun": false,
            "autoOpenPr": true,
            "provider": "antigravity"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!guarded.dry_run);
    assert_eq!(guarded.runs.len(), 1);
    assert_eq!(guarded.runs[0].stage, SelfPrStage::AwaitingApproval);
    assert!(guarded.runs[0].all_gates_passed());
    assert_eq!(guarded.runs[0].pr_number, Some(100));
    assert!(guarded.runs[0].approval_challenge_id.is_some());
    assert!(state
        .approvals
        .read()
        .await
        .contains_key(guarded.runs[0].approval_challenge_id.as_ref().unwrap()));

    // Verify 0600 self-pr-runs.json persistence & GET /api/v1/evolve/self-improve listing
    let runs_file = evo_dir.join("self-pr-runs.json");
    assert_eq!(
        std::fs::metadata(&runs_file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let listed: SelfImproveResponse = http
        .get(format!("{base_url}/api/v1/evolve/self-improve"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed.runs.len(), 3);

    srv.shutdown().await;
}

#[tokio::test]
async fn security_uds_peer_cred_per_boot_bearer_token_and_csrf_dns_rebinding() {
    let (_dir, state, srv, base_url) = boot_v02_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Per-boot token file exists at `<profile>/run/daemon.token` with strict 0600 mode
    assert!(srv.token_path.exists());
    let token_mode = std::fs::metadata(&srv.token_path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(token_mode, 0o600);
    let token_on_disk = std::fs::read_to_string(&srv.token_path)
        .unwrap()
        .trim()
        .to_string();
    assert_eq!(token_on_disk.len(), 64);
    assert!(token_on_disk.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(token_on_disk, state.local_auth_token);

    // Env parser sanity
    assert!(parse_local_auth_required_value(Some("1")));
    assert!(parse_local_auth_required_value(Some("true")));
    assert!(!parse_local_auth_required_value(Some("0")));
    assert!(!parse_local_auth_required_value(None));

    // 2. Default backward-compatible mode (local_auth_required=false): TCP /api/v1/health -> 200
    assert!(!state.is_local_auth_required());
    let compat = http
        .get(format!("{base_url}/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(compat.status(), 200);

    // 3. Enable ANIMUS_LOCAL_AUTH_REQUIRED mode on this daemon instance
    state.set_local_auth_required(true);

    // Exempt paths (/healthz & /.well-known/agent-card.json) still return 200 without token!
    assert_eq!(
        http.get(format!("{base_url}/healthz"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        http.get(format!("{base_url}/.well-known/agent-card.json"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Protected TCP routes without token MUST fail with 401 RFC 9457 + WWW-Authenticate!
    let unauth = http
        .get(format!("{base_url}/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);
    assert_eq!(
        unauth
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );
    assert!(unauth.headers().get("www-authenticate").is_some());

    // Wrong token MUST fail with 401
    let wrong_hdr = format!("Bearer {}", "0".repeat(64));
    let bad_tok = http
        .get(format!("{base_url}/api/v1/health"))
        .header("authorization", wrong_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_tok.status(), 401);

    // Correct per-boot Bearer token MUST succeed with 200!
    let good_hdr = format!("Bearer {token_on_disk}");
    let authed = http
        .get(format!("{base_url}/api/v1/health"))
        .header("authorization", &good_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(authed.status(), 200);

    // 4. Same-user UDS `peer_cred()` connection succeeds (200) WITHOUT TCP Bearer header,
    //    AND `X-Animus-Acp-Provider` hook header updates session provider!
    let (uds_status, uds_health) =
        raw_uds_http(&srv.uds_path, "GET", "/api/v1/health", "", "").await;
    assert_eq!(uds_status, 200);
    assert_eq!(uds_health["status"], "ok");

    let (hook_status, hook_json) = raw_uds_http(
        &srv.uds_path,
        "POST",
        "/api/v1/hooks/session-start",
        "X-Animus-Acp-Provider: claude-code\r\n",
        r#"{"conversationId":"conv-uds-peer-1"}"#,
    )
    .await;
    assert_eq!(hook_status, 200);
    assert!(
        hook_json["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap()
            .contains("provider=claude-code")
    );

    // UID predicate rejects non-matching peer UIDs
    assert!(verify_uds_peer_uid(1000, 1000));
    assert!(!verify_uds_peer_uid(0, 1000));

    // 5. DNS Rebinding & CSRF regressions (RFC 2606 example.com)
    let dns_rebind = http
        .get(format!("{base_url}/api/v1/health"))
        .header("host", "attacker.example.com:17421")
        .header("authorization", &good_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(dns_rebind.status(), 403);
    let dns_body: serde_json::Value = dns_rebind.json().await.unwrap();
    assert_eq!(dns_body["error"]["code"], "dns_rebinding_blocked");

    let csrf_origin = http
        .post(format!("{base_url}/api/v1/hot-reload"))
        .header("origin", "https://evil.example.com")
        .header("authorization", &good_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(csrf_origin.status(), 403);
    let csrf_body: serde_json::Value = csrf_origin.json().await.unwrap();
    assert_eq!(csrf_body["error"]["code"], "cross_origin_blocked");

    let csrf_fetch = http
        .get(format!("{base_url}/api/v1/mesh/hosts"))
        .header("sec-fetch-site", "cross-site")
        .header("authorization", &good_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(csrf_fetch.status(), 403);
    let fetch_body: serde_json::Value = csrf_fetch.json().await.unwrap();
    assert_eq!(fetch_body["error"]["code"], "cross_site_fetch_blocked");

    let token_path_after = srv.token_path.clone();
    srv.shutdown().await;
    assert!(!token_path_after.exists());
}

#[tokio::test]
async fn multicall_library_entrypoint_supports_help_and_print_spec() {
    run_daemon_cli_args(["animus-daemon", "--help"])
        .await
        .expect("multicall --help should succeed");

    let tmp = tempfile::Builder::new()
        .prefix("amc-")
        .tempdir_in("/tmp")
        .unwrap();
    let profile_dir = tmp.path().join(".animus-dev");
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, profile_dir.clone());
    let _ = ProfileConfig::default();
    init_profile(&spec, false).unwrap();

    run_daemon_cli_args([
        "animus-daemon",
        "--channel",
        "dev",
        "--profile-dir",
        profile_dir.to_str().unwrap(),
        "--print-spec",
    ])
    .await
    .expect("multicall --print-spec should succeed");
}

async fn raw_tcp_http(addr: std::net::SocketAddr, raw_req: &str) -> (u16, serde_json::Value) {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect TCP");
    stream.write_all(raw_req.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut raw))
        .await
        .expect("TCP response timed out")
        .unwrap();
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP response header boundary");
    let headers = std::str::from_utf8(&raw[..sep]).unwrap();
    let status = headers
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    let json = serde_json::from_slice(&raw[sep + 4..]).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn security_mw_fail_closed_headers_and_metrics_latency_samples() {
    let (_dir, state, srv, base_url) = boot_v02_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let (missing_host_status, missing_host_body) = raw_tcp_http(
        srv.http_addr,
        "GET /api/v1/health HTTP/1.0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(missing_host_status, 403);
    assert_eq!(missing_host_body["error"]["code"], "dns_rebinding_blocked");

    let (tcp_animus_local_status, tcp_animus_local_body) = raw_tcp_http(
        srv.http_addr,
        "GET /api/v1/health HTTP/1.1\r\nHost: animus.local\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(tcp_animus_local_status, 403);
    assert_eq!(
        tcp_animus_local_body["error"]["code"],
        "dns_rebinding_blocked"
    );

    let (origin_animus_local_status, origin_animus_local_body) = raw_tcp_http(
        srv.http_addr,
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://animus.local\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(origin_animus_local_status, 403);
    assert_eq!(
        origin_animus_local_body["error"]["code"],
        "cross_origin_blocked"
    );

    let (dup_host_status, dup_host_body) = raw_tcp_http(
        srv.http_addr,
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(dup_host_status, 403);
    assert_eq!(dup_host_body["error"]["code"], "dns_rebinding_blocked");

    let (dup_origin_status, dup_origin_body) = raw_tcp_http(
        srv.http_addr,
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1\r\nOrigin: http://localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(dup_origin_status, 403);
    assert_eq!(dup_origin_body["error"]["code"], "cross_origin_blocked");

    let (dup_sfs_status, dup_sfs_body) = raw_tcp_http(
        srv.http_addr,
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nSec-Fetch-Site: same-origin\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(dup_sfs_status, 403);
    assert_eq!(dup_sfs_body["error"]["code"], "cross_site_fetch_blocked");

    state.set_local_auth_required(true);
    let token = state.local_auth_token.clone();
    let (dup_auth_status, dup_auth_body) = raw_tcp_http(
        srv.http_addr,
        &format!(
            "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(dup_auth_status, 401);
    assert_eq!(dup_auth_body["error"]["code"], "unauthorized");

    let mut uds_stream = UnixStream::connect(&srv.uds_path).await.unwrap();
    uds_stream
        .write_all(
            b"GET /api/v1/health HTTP/1.1\r\nHost: animus.local\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    uds_stream.flush().await.unwrap();
    let mut uds_raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), uds_stream.read_to_end(&mut uds_raw))
        .await
        .unwrap()
        .unwrap();
    let uds_status_line = std::str::from_utf8(&uds_raw)
        .unwrap()
        .lines()
        .next()
        .unwrap();
    assert!(uds_status_line.contains("200"));

    state.set_local_auth_required(false);
    let health = http
        .get(format!("{base_url}/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);

    let metrics: serde_json::Value = http
        .get(format!("{base_url}/api/v1/metrics"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        metrics["latencySamples"].as_u64().unwrap_or(0) >= 1,
        "expected non-zero latencySamples, got: {metrics}"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn approval_waiters_wake_on_eviction_expiry_and_preserve_decide_race() {
    let (_dir, state, srv, _base_url) = boot_v02_daemon(Channel::Dev, false).await;

    let oldest = state
        .create_approval(
            "task-evict-0".to_string(),
            animus_protocol::ApprovalLane::Guarded,
            "file.write".to_string(),
            "evict target".to_string(),
            "diff-0",
            30,
        )
        .await
        .unwrap();
    let oldest_id = oldest.challenge.approval_id.clone();

    let state_evict = Arc::clone(&state);
    let oldest_id_wait = oldest_id.clone();
    let evict_waiter = tokio::spawn(async move {
        state_evict
            .wait_for_approval(&oldest_id_wait, Duration::from_secs(5))
            .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;

    for i in 0..animus_daemon::state::MAX_IN_MEMORY_APPROVALS {
        state
            .create_approval(
                format!("task-fill-{i}"),
                animus_protocol::ApprovalLane::Guarded,
                "file.write".to_string(),
                "fill".to_string(),
                "diff-fill",
                600,
            )
            .await
            .unwrap();
    }

    let evict_status = tokio::time::timeout(Duration::from_secs(2), evict_waiter)
        .await
        .expect("evicted waiter must wake immediately")
        .unwrap();
    assert_eq!(evict_status, animus_daemon::state::ApprovalStatus::Expired);
    assert!(!state.approval_waiters.read().await.contains_key(&oldest_id));

    let expiring = state
        .create_approval(
            "task-expire-1".to_string(),
            animus_protocol::ApprovalLane::Guarded,
            "file.write".to_string(),
            "expire target".to_string(),
            "diff-expire",
            60,
        )
        .await
        .unwrap();
    let expiring_id = expiring.challenge.approval_id.clone();

    let state_exp = Arc::clone(&state);
    let expiring_id_wait = expiring_id.clone();
    let exp_waiter = tokio::spawn(async move {
        state_exp
            .wait_for_approval(&expiring_id_wait, Duration::from_secs(5))
            .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;

    {
        let mut approvals = state.approvals.write().await;
        if let Some(rec) = approvals.get_mut(&expiring_id) {
            rec.challenge.expires_at = Utc::now() - chrono::Duration::seconds(5);
        }
    }
    let decide_err = state
        .decide_approval(
            &expiring_id,
            animus_daemon::state::ApprovalDecisionInput {
                decision: "approve",
                diff_sha256: &expiring.challenge.diff_sha256,
                nonce: Some(&expiring.challenge.nonce),
                approver: Some("tester".to_string()),
                reason: None,
                attestation: None,
                require_attestation: false,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(decide_err, animus_daemon::DaemonError::Gone(_)));

    let exp_status = tokio::time::timeout(Duration::from_secs(2), exp_waiter)
        .await
        .expect("expired decide waiter must wake immediately")
        .unwrap();
    assert_eq!(exp_status, animus_daemon::state::ApprovalStatus::Expired);
    assert!(!state
        .approval_waiters
        .read()
        .await
        .contains_key(&expiring_id));

    for (target_status, task_name) in [
        (
            animus_daemon::state::ApprovalStatus::Approved,
            "task-race-approve",
        ),
        (
            animus_daemon::state::ApprovalStatus::Rejected,
            "task-race-reject",
        ),
    ] {
        let racing = state
            .create_approval(
                task_name.to_string(),
                animus_protocol::ApprovalLane::Guarded,
                "file.write".to_string(),
                "race target".to_string(),
                "diff-race",
                60,
            )
            .await
            .unwrap();
        let racing_id = racing.challenge.approval_id.clone();

        let state_race = Arc::clone(&state);
        let racing_id_wait = racing_id.clone();
        let race_waiter = tokio::spawn(async move {
            state_race
                .wait_for_approval(&racing_id_wait, Duration::from_millis(30))
                .await
        });
        tokio::time::sleep(Duration::from_millis(10)).await;

        {
            let mut approvals = state.approvals.write().await;
            tokio::time::sleep(Duration::from_millis(60)).await;
            if let Some(rec) = approvals.get_mut(&racing_id) {
                rec.status = target_status;
            }
        }

        let observed = race_waiter.await.unwrap();
        assert_eq!(observed, target_status);
        assert!(!state.approval_waiters.read().await.contains_key(&racing_id));
    }

    srv.shutdown().await;
}
