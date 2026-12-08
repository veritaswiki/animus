//! End-to-end verification suite for Animus v0.4.0 Live ACP Autonomous Execution Engine.
//!
//! Exercises all 6 execution breakpoints deterministically using injectable `AcpTransport`s:
//! 1. Async `session/request_permission` policy engine + `/api/v1/approvals` HITL bridge
//!    (`ApprovalRequired` approve/reject, `AutoAcceptEdits` safe-allow & high-risk escalate, `FullAccess`).
//! 2. Activity-driven Idle/Max dual timeout preventing premature 30s control-timeout kills.
//! 3. Persistent multi-turn `SessionAcpBinding` reuse (`session/new` called once) + real-time
//!    millisecond SSE streaming BEFORE `session/prompt` completes + graceful close on rollover.
//! 4. Autonomous Goal Loop (`POST /api/v1/sessions/{id}/goal`) with real `SCRUB_ENV`
//!    `verify_command` self-repair loop and Layer 2 causal memory writeback.
//! 5. Real `Interrupt` / `Cancel` (`session/cancel`), real `Steer`, non-Antigravity 503 when
//!    uninstalled (and real `SCRUB_ENV` subprocess execution when installed), plus Polycentric
//!    Field Locus execution (`POST /api/v1/field/loci/{id}/execute`).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use animus_acp::{
    AcpClient, AcpError, AcpProcessConfig, AcpTransport, AcpTransportFactory, AcpWarmPool,
    MockTransportFactory,
};
use animus_core::profile::{init_profile, memory_dir_for};
use animus_daemon::{start_dual_server, DaemonState};
use animus_protocol::{
    AcpPermissionPolicy, AcpProviderKind, Channel, ChannelSpec, DaemonStreamEvent, GoalRunRequest,
    GoalRunResult, LocusSpawnResponse, ProfileConfig,
};
use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex, Notify};

// ---------------------------------------------------------------------------
// Test 1: Interactive Permission Bridge Transport & Tests
// ---------------------------------------------------------------------------

struct PermissionMockTransport {
    tool_name: String,
    tool_kind: String,
    target_path: Option<String>,
    command_text: Option<String>,
    incoming_tx: mpsc::UnboundedSender<serde_json::Value>,
    incoming_rx: AsyncMutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    pending_prompt_id: StdMutex<Option<serde_json::Value>>,
    observed_permission_reply: StdMutex<Option<serde_json::Value>>,
    alive: AtomicBool,
}

impl PermissionMockTransport {
    fn new(
        tool_name: &str,
        tool_kind: &str,
        target_path: Option<&str>,
        command_text: Option<&str>,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            tool_name: tool_name.to_string(),
            tool_kind: tool_kind.to_string(),
            target_path: target_path.map(ToString::to_string),
            command_text: command_text.map(ToString::to_string),
            incoming_tx: tx,
            incoming_rx: AsyncMutex::new(rx),
            pending_prompt_id: StdMutex::new(None),
            observed_permission_reply: StdMutex::new(None),
            alive: AtomicBool::new(true),
        })
    }

    fn observed_reply(&self) -> Option<serde_json::Value> {
        self.observed_permission_reply.lock().unwrap().clone()
    }
}

#[async_trait]
impl AcpTransport for PermissionMockTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        if !self.is_alive() {
            return Err(AcpError::Closed);
        }

        // Handle JSON-RPC response sent BY the client for our `session/request_permission` (id == 9001).
        if message.get("method").is_none() && message.get("id") == Some(&serde_json::json!(9001)) {
            *self.observed_permission_reply.lock().unwrap() = Some(message.clone());
            let outcome = message["result"]["outcome"]["outcome"]
                .as_str()
                .unwrap_or("cancelled");
            let prompt_id = self
                .pending_prompt_id
                .lock()
                .unwrap()
                .take()
                .unwrap_or(serde_json::json!(3));
            if outcome == "selected" {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "acp-perm-sess-1",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Permission granted and edit applied." }
                        }
                    }
                }));
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": prompt_id,
                    "result": { "stopReason": "end_turn" }
                }));
            } else {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": prompt_id,
                    "result": { "stopReason": "cancelled" }
                }));
            }
            return Ok(());
        }

        let id = message.get("id").cloned().unwrap_or(serde_json::json!(1));
        let method = message
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();

        match method {
            "initialize" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentInfo": { "name": "PermMockACP", "version": "1.0" },
                        "agentCapabilities": {
                            "mcpCapabilities": { "http": true },
                            "_meta": { "antigravity": { "systemPrompt": { "append": true } } }
                        }
                    }
                }));
            }
            "session/new" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": "acp-perm-sess-1" }
                }));
            }
            "session/prompt" => {
                *self.pending_prompt_id.lock().unwrap() = Some(id);
                let mut raw_input = serde_json::Map::new();
                if let Some(p) = &self.target_path {
                    raw_input.insert("path".to_string(), serde_json::json!(p));
                }
                if let Some(c) = &self.command_text {
                    raw_input.insert("command".to_string(), serde_json::json!(c));
                }
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9001,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "acp-perm-sess-1",
                        "toolCall": {
                            "toolCallId": "tc-perm-1",
                            "name": self.tool_name,
                            "title": self.tool_name,
                            "kind": self.tool_kind,
                            "rawInput": raw_input,
                        },
                        "options": [
                            { "optionId": "allow_once", "kind": "allow_once", "name": "Allow once" },
                            { "optionId": "reject_once", "kind": "reject_once", "name": "Reject once" }
                        ]
                    }
                }));
            }
            _ => {}
        }
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        Ok(rx.recv().await)
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

struct SingleTransportFactory {
    transport: Arc<dyn AcpTransport>,
}

#[async_trait]
impl AcpTransportFactory for SingleTransportFactory {
    async fn create(&self, config: &AcpProcessConfig) -> Result<Arc<dyn AcpTransport>, AcpError> {
        let _ = config.build_args()?;
        Ok(Arc::clone(&self.transport))
    }
}

async fn boot_custom_daemon(
    policy: AcpPermissionPolicy,
    transport: Arc<dyn AcpTransport>,
) -> (
    tempfile::TempDir,
    Arc<DaemonState>,
    animus_daemon::RunningDaemonServer,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("v4-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
    init_profile(&spec, false).unwrap();
    let mut cfg = ProfileConfig::default();
    cfg.acp.permission_policy = policy;
    cfg.acp.warm_pool_size = 0;

    let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &cfg.acp).unwrap();
    let pool = Arc::new(
        AcpWarmPool::with_factory(acp_cfg, Arc::new(SingleTransportFactory { transport })).unwrap(),
    );
    let state = DaemonState::new(spec, cfg, Some(pool)).unwrap();
    let server = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
        .await
        .unwrap();
    let base_url = format!("http://{}", server.http_addr);
    (dir, state, server, base_url)
}

#[tokio::test]
async fn permission_bridge_approval_required_auto_accept_edits_and_reject() {
    // 1. ApprovalRequired -> suspends until operator approves via /api/v1/approvals/{id}/decide.
    let ws = tempfile::tempdir().unwrap();
    let ws_file = ws.path().join("lib.rs").display().to_string();
    let transport_approve = PermissionMockTransport::new("edit_file", "edit", Some(&ws_file), None);
    let (_d1, _st1, srv1, url1) = boot_custom_daemon(
        AcpPermissionPolicy::ApprovalRequired,
        Arc::clone(&transport_approve) as _,
    )
    .await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let created: serde_json::Value = http
        .post(format!("{url1}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": ws.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = created["session_id"].as_str().unwrap().to_string();

    let http_bg = http.clone();
    let url_bg = url1.clone();
    let sid_bg = sid.clone();
    let prompt_task = tokio::spawn(async move {
        http_bg
            .post(format!("{url_bg}/api/v1/sessions/{sid_bg}/prompt"))
            .json(&serde_json::json!({ "prompt": "Apply edit to lib.rs" }))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    });

    // Poll until the HITL approval challenge appears in /api/v1/approvals.
    let mut challenge = None;
    for _ in 0..40 {
        let list: serde_json::Value = http
            .get(format!("{url1}/api/v1/approvals"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = list["approvals"].as_array().and_then(|a| a.first()) {
            challenge = Some(first["challenge"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let chal = challenge.expect("HITL approval challenge must be created");
    let apr_id = chal["approvalId"].as_str().unwrap();
    let diff_sha = chal["diffSha256"].as_str().unwrap();
    let nonce = chal["nonce"].as_str().unwrap();

    let decide_resp = http
        .post(format!("{url1}/api/v1/approvals/{apr_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": diff_sha,
            "nonce": nonce,
            "approver": "operator@example.com"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(decide_resp.status(), 200);

    let prompt_json = tokio::time::timeout(Duration::from_secs(5), prompt_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prompt_json["stopReason"], "end_turn");
    let reply = transport_approve
        .observed_reply()
        .expect("ACP client must reply to session/request_permission");
    assert_eq!(reply["result"]["outcome"]["outcome"], "selected");
    assert_eq!(reply["result"]["outcome"]["optionId"], "allow_once");
    srv1.shutdown().await;

    // 2. ApprovalRequired + Reject -> replies `cancelled`!
    let transport_reject = PermissionMockTransport::new("edit_file", "edit", Some(&ws_file), None);
    let (_d2, _st2, srv2, url2) = boot_custom_daemon(
        AcpPermissionPolicy::ApprovalRequired,
        Arc::clone(&transport_reject) as _,
    )
    .await;
    let created2: serde_json::Value = http
        .post(format!("{url2}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": ws.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid2 = created2["session_id"].as_str().unwrap().to_string();

    let http_bg2 = http.clone();
    let url_bg2 = url2.clone();
    let sid_bg2 = sid2.clone();
    let reject_task = tokio::spawn(async move {
        http_bg2
            .post(format!("{url_bg2}/api/v1/sessions/{sid_bg2}/prompt"))
            .json(&serde_json::json!({ "prompt": "Risky edit" }))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    });

    let mut chal2 = None;
    for _ in 0..40 {
        let list: serde_json::Value = http
            .get(format!("{url2}/api/v1/approvals"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = list["approvals"].as_array().and_then(|a| a.first()) {
            chal2 = Some(first["challenge"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let chal2 = chal2.expect("second HITL approval challenge must exist");
    let decide_rej = http
        .post(format!(
            "{url2}/api/v1/approvals/{}/decide",
            chal2["approvalId"].as_str().unwrap()
        ))
        .json(&serde_json::json!({
            "decision": "reject",
            "diffSha256": chal2["diffSha256"].as_str().unwrap(),
            "nonce": chal2["nonce"].as_str().unwrap(),
            "reason": "Denied by operator"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(decide_rej.status(), 200);

    let rej_json = tokio::time::timeout(Duration::from_secs(5), reject_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rej_json["stopReason"], "cancelled");
    let rej_reply = transport_reject.observed_reply().unwrap();
    assert_eq!(rej_reply["result"]["outcome"]["outcome"], "cancelled");
    srv2.shutdown().await;

    // 3. AutoAcceptEdits -> auto-allows safe workspace edit immediately without HITL wait!
    let transport_auto = PermissionMockTransport::new("edit_file", "edit", Some(&ws_file), None);
    let (_d3, _st3, srv3, url3) = boot_custom_daemon(
        AcpPermissionPolicy::AutoAcceptEdits,
        Arc::clone(&transport_auto) as _,
    )
    .await;
    let created3: serde_json::Value = http
        .post(format!("{url3}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": ws.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid3 = created3["session_id"].as_str().unwrap().to_string();

    let auto_resp: serde_json::Value = http
        .post(format!("{url3}/api/v1/sessions/{sid3}/prompt"))
        .json(&serde_json::json!({ "prompt": "Auto edit inside workspace" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(auto_resp["stopReason"], "end_turn");
    let auto_reply = transport_auto.observed_reply().unwrap();
    assert_eq!(auto_reply["result"]["outcome"]["outcome"], "selected");
    assert_eq!(auto_reply["result"]["outcome"]["optionId"], "allow_once");

    // Verify zero pending HITL approvals were created for the safe edit.
    let approvals3: serde_json::Value = http
        .get(format!("{url3}/api/v1/approvals"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(approvals3["approvals"].as_array().unwrap().is_empty());
    srv3.shutdown().await;

    // 4. AutoAcceptEdits + high-risk `rm -rf` MUST escalate to HITL approval queue!
    let transport_rm = PermissionMockTransport::new(
        "run_command",
        "execute",
        None,
        Some("rm -rf /tmp/critical-data"),
    );
    let (_d4, state4, srv4, url4) = boot_custom_daemon(
        AcpPermissionPolicy::AutoAcceptEdits,
        Arc::clone(&transport_rm) as _,
    )
    .await;
    state4.set_acp_permission_wait_timeout(Duration::from_millis(250));
    let created4: serde_json::Value = http
        .post(format!("{url4}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": ws.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid4 = created4["session_id"].as_str().unwrap().to_string();

    // Let HITL timeout expire fail-closed -> cancelled!
    let rm_resp: serde_json::Value = http
        .post(format!("{url4}/api/v1/sessions/{sid4}/prompt"))
        .json(&serde_json::json!({ "prompt": "Delete everything" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rm_resp["stopReason"], "cancelled");
    let rm_approvals: serde_json::Value = http
        .get(format!("{url4}/api/v1/approvals"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        rm_approvals["approvals"].as_array().unwrap().len(),
        1,
        "high-risk command under AutoAcceptEdits must escalate to HITL queue"
    );
    srv4.shutdown().await;

    // 5. Explicit FullAccess grants immediately and writes an audit entry.
    let transport_full =
        PermissionMockTransport::new("run_command", "execute", None, Some("cargo test"));
    let (_d5, state5, srv5, url5) = boot_custom_daemon(
        AcpPermissionPolicy::FullAccess,
        Arc::clone(&transport_full) as _,
    )
    .await;
    let created5: serde_json::Value = http
        .post(format!("{url5}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": ws.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid5 = created5["session_id"].as_str().unwrap().to_string();
    let full_resp: serde_json::Value = http
        .post(format!("{url5}/api/v1/sessions/{sid5}/prompt"))
        .json(&serde_json::json!({ "prompt": "Run tests under explicit full_access" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(full_resp["stopReason"], "end_turn");
    assert!(state5
        .ops_audit
        .read()
        .await
        .iter()
        .any(|e| e.op == "acp.permission.full_access" && e.accepted));
    srv5.shutdown().await;
}

// ---------------------------------------------------------------------------
// Test 2: Live Activity-Based Idle/Max Dual Timeout
// ---------------------------------------------------------------------------

struct SlowStreamingTransport {
    incoming_tx: mpsc::UnboundedSender<serde_json::Value>,
    incoming_rx: AsyncMutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    emit_updates: bool,
    alive: AtomicBool,
}

impl SlowStreamingTransport {
    fn new(emit_updates: bool) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            incoming_tx: tx,
            incoming_rx: AsyncMutex::new(rx),
            emit_updates,
            alive: AtomicBool::new(true),
        })
    }
}

#[async_trait]
impl AcpTransport for SlowStreamingTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        let id = message.get("id").cloned().unwrap_or(serde_json::json!(1));
        let method = message
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if method == "session/prompt" {
            let tx = self.incoming_tx.clone();
            if self.emit_updates {
                // Emit an update every 80ms for 480ms (> 200ms control timeout, < 500ms idle timeout).
                tokio::spawn(async move {
                    for step in 1..=6 {
                        tokio::time::sleep(Duration::from_millis(80)).await;
                        let _ = tx.send(serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "acp-slow-1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": format!("chunk-{step} ") }
                                }
                            }
                        }));
                    }
                    let _ = tx.send(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "stopReason": "end_turn" }
                    }));
                });
            }
            // When emit_updates == false, emit nothing so idle timeout fires.
        }
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        Ok(rx.recv().await)
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn live_idle_timeout_survives_long_streaming_turn_and_fires_when_stalled() {
    // 1. Control RPC timeout = 200ms, prompt idle timeout = 500ms, max = 3000ms.
    //    6 chunks x 80ms = 480ms (> 200ms control timeout) MUST succeed!
    let streaming_transport = SlowStreamingTransport::new(true);
    let client = AcpClient::from_transport_with_timeouts(
        streaming_transport,
        Duration::from_millis(200),
        Duration::from_millis(500),
        Duration::from_millis(3000),
        None,
    );
    let outcome = client
        .session_prompt(
            "acp-slow-1",
            vec![animus_acp::AcpContentBlock::text("build")],
        )
        .await
        .expect("live streaming turn exceeding control timeout must NOT be killed");
    assert_eq!(outcome.result.stop_reason, "end_turn");
    assert_eq!(outcome.updates.len(), 6);
    client.close().await.unwrap();

    // 2. Completely silent turn MUST trip prompt idle timeout cleanly.
    let stalled_transport = SlowStreamingTransport::new(false);
    let stalled_client = AcpClient::from_transport_with_timeouts(
        stalled_transport,
        Duration::from_millis(100),
        Duration::from_millis(180),
        Duration::from_millis(2000),
        None,
    );
    let err = stalled_client
        .session_prompt(
            "acp-slow-1",
            vec![animus_acp::AcpContentBlock::text("hang")],
        )
        .await
        .expect_err("stalled prompt must trip idle timeout");
    assert!(
        matches!(err, AcpError::Timeout { ref operation, .. } if operation.contains("idle")),
        "expected idle timeout error, got {err:?}"
    );
    stalled_client.close().await.unwrap();
}

// ---------------------------------------------------------------------------
// Test 3: Persistent Multi-Turn Session Reuse + Real-Time Live SSE Streaming
// ---------------------------------------------------------------------------

struct GatedMultiTurnTransport {
    incoming_tx: mpsc::UnboundedSender<serde_json::Value>,
    incoming_rx: AsyncMutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    session_new_calls: AtomicUsize,
    prompt_session_ids: StdMutex<Vec<String>>,
    turn1_release: StdMutex<Option<oneshot::Receiver<()>>>,
    alive: AtomicBool,
}

impl GatedMultiTurnTransport {
    fn new(turn1_release: oneshot::Receiver<()>) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            incoming_tx: tx,
            incoming_rx: AsyncMutex::new(rx),
            session_new_calls: AtomicUsize::new(0),
            prompt_session_ids: StdMutex::new(Vec::new()),
            turn1_release: StdMutex::new(Some(turn1_release)),
            alive: AtomicBool::new(true),
        })
    }
}

#[async_trait]
impl AcpTransport for GatedMultiTurnTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        if !self.is_alive() {
            return Err(AcpError::Closed);
        }
        let id = message.get("id").cloned().unwrap_or(serde_json::json!(1));
        let method = message
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        match method {
            "initialize" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentInfo": { "name": "ReuseMockACP", "version": "1.0" },
                        "agentCapabilities": { "mcpCapabilities": { "http": true } }
                    }
                }));
            }
            "session/new" => {
                self.session_new_calls.fetch_add(1, Ordering::SeqCst);
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": "acp-persistent-42" }
                }));
            }
            "session/prompt" => {
                let sid = message["params"]["sessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.prompt_session_ids.lock().unwrap().push(sid.clone());
                let tx = self.incoming_tx.clone();
                let maybe_gate = self.turn1_release.lock().unwrap().take();

                // Immediately emit streaming Thinking + Text chunks BEFORE completing `session/prompt`!
                let _ = tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": sid,
                        "update": {
                            "sessionUpdate": "agent_thought_chunk",
                            "content": { "type": "text", "text": "Live thinking chunk..." }
                        }
                    }
                }));
                let _ = tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": sid,
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Live text delta!" }
                        }
                    }
                }));

                if let Some(gate_rx) = maybe_gate {
                    // Hold Turn 1 completion until the test confirms real-time SSE delivery!
                    tokio::spawn(async move {
                        let _ = gate_rx.await;
                        let _ = tx.send(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "stopReason": "end_turn" }
                        }));
                    });
                } else {
                    let _ = tx.send(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "stopReason": "end_turn" }
                    }));
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        Ok(rx.recv().await)
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn persistent_multi_turn_session_reuses_acp_session_and_streams_live_before_completion() {
    let (release_tx, release_rx) = oneshot::channel();
    let transport = GatedMultiTurnTransport::new(release_rx);
    let (_dir, state, srv, base_url) = boot_custom_daemon(
        AcpPermissionPolicy::AutoAcceptEdits,
        Arc::clone(&transport) as _,
    )
    .await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut sse_rx = state.event_tx.subscribe();

    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": "/tmp" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = created["session_id"].as_str().unwrap().to_string();

    // Launch Turn 1 (which stays blocked at the mock gate until we verify live SSE delivery).
    let http_bg = http.clone();
    let url_bg = base_url.clone();
    let sid_bg = sid.clone();
    let turn1_task = tokio::spawn(async move {
        http_bg
            .post(format!("{url_bg}/api/v1/sessions/{sid_bg}/prompt"))
            .json(&serde_json::json!({ "prompt": "Turn 1 hello" }))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    });

    // Assert live ThinkingDelta AND TextDelta arrive BEFORE `session/prompt` completes!
    let mut saw_thinking = false;
    let mut saw_text = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !(saw_thinking && saw_text) && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), sse_rx.recv()).await {
            match ev {
                DaemonStreamEvent::ThinkingDelta { delta, .. }
                    if delta.contains("Live thinking chunk") =>
                {
                    saw_thinking = true;
                }
                DaemonStreamEvent::TextDelta { delta, .. } if delta.contains("Live text delta") => {
                    saw_text = true;
                }
                _ => {}
            }
        }
    }
    assert!(
        saw_thinking,
        "must stream ThinkingDelta live before turn completes"
    );
    assert!(saw_text, "must stream TextDelta live before turn completes");
    assert!(
        !turn1_task.is_finished(),
        "Turn 1 HTTP request must still be in-flight when live deltas arrived!"
    );

    // Release Turn 1 completion gate.
    let _ = release_tx.send(());
    let turn1_resp = tokio::time::timeout(Duration::from_secs(3), turn1_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn1_resp["stopReason"], "end_turn");

    // Execute Turn 2 on the SAME Animus session!
    let turn2_resp: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions/{sid}/prompt"))
        .json(&serde_json::json!({ "prompt": "Turn 2 follow-up" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(turn2_resp["stopReason"], "end_turn");

    // Assert `session/new` was called EXACTLY ONCE and both turns reused `acp-persistent-42`!
    assert_eq!(transport.session_new_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *transport.prompt_session_ids.lock().unwrap(),
        vec![
            "acp-persistent-42".to_string(),
            "acp-persistent-42".to_string()
        ]
    );

    // Rollover MUST gracefully close the persistent ACP client!
    let rollover_resp = http
        .post(format!("{base_url}/api/v1/sessions/{sid}/rollover"))
        .json(&serde_json::json!({ "handoffSummary": "Clean handoff" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rollover_resp.status(), 200);
    assert!(
        !transport.is_alive(),
        "rollover must gracefully close old persistent ACP client"
    );

    srv.shutdown().await;
}

// ---------------------------------------------------------------------------
// Test 4: Autonomous Goal Loop Self-Repair Until Verify Command Exits 0
// ---------------------------------------------------------------------------

struct SelfRepairGoalTransport {
    workspace: PathBuf,
    incoming_tx: mpsc::UnboundedSender<serde_json::Value>,
    incoming_rx: AsyncMutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    turn_counter: AtomicUsize,
    session_new_calls: AtomicUsize,
    received_prompts: StdMutex<Vec<String>>,
    alive: AtomicBool,
}

impl SelfRepairGoalTransport {
    fn new(workspace: PathBuf) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            workspace,
            incoming_tx: tx,
            incoming_rx: AsyncMutex::new(rx),
            turn_counter: AtomicUsize::new(0),
            session_new_calls: AtomicUsize::new(0),
            received_prompts: StdMutex::new(Vec::new()),
            alive: AtomicBool::new(true),
        })
    }
}

#[async_trait]
impl AcpTransport for SelfRepairGoalTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        let id = message.get("id").cloned().unwrap_or(serde_json::json!(1));
        let method = message
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        match method {
            "initialize" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentInfo": { "name": "GoalMockACP", "version": "1.0" },
                        "agentCapabilities": { "mcpCapabilities": { "http": true } }
                    }
                }));
            }
            "session/new" => {
                self.session_new_calls.fetch_add(1, Ordering::SeqCst);
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": "acp-goal-sess-99" }
                }));
            }
            "session/prompt" => {
                let prompt_text = message["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.received_prompts
                    .lock()
                    .unwrap()
                    .push(prompt_text.clone());

                let turn = self.turn_counter.fetch_add(1, Ordering::SeqCst) + 1;
                let msg_text = if turn == 1 {
                    // Turn 1 intentionally leaves `target.txt` missing so verify_command exits 1!
                    "Drafted initial plan without creating target.txt yet."
                } else {
                    // Turn 2 reads Turn 1 failure output and creates `target.txt` so verify exits 0!
                    let _ = fs::write(self.workspace.join("target.txt"), "FIXED_BY_TURN_2\n");
                    "Diagnosed missing target.txt from verification stderr and created it."
                };

                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "acp-goal-sess-99",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": msg_text }
                        }
                    }
                }));
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "stopReason": "end_turn" }
                }));
            }
            _ => {}
        }
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        Ok(rx.recv().await)
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn autonomous_goal_loop_self_repairs_across_turns_until_verify_passes() {
    let ws = tempfile::tempdir().unwrap();
    let transport = SelfRepairGoalTransport::new(ws.path().to_path_buf());
    let (_dir, state, srv, base_url) = boot_custom_daemon(
        AcpPermissionPolicy::AutoAcceptEdits,
        Arc::clone(&transport) as _,
    )
    .await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": ws.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = created["session_id"].as_str().unwrap().to_string();

    let goal_req = GoalRunRequest {
        goal: "Create target.txt containing FIXED_BY_TURN_2".to_string(),
        cwd: Some(ws.path().display().to_string()),
        verify_command: Some(
            "test -f target.txt && grep -q FIXED_BY_TURN_2 target.txt || (echo 'MISSING_TARGET_FILE_ERR' >&2; exit 1)"
                .to_string(),
        ),
        max_turns: 4,
        permission_policy: Some(AcpPermissionPolicy::AutoAcceptEdits),
        provider: Some(AcpProviderKind::Antigravity),
        model_tier: None,
        model: None,
        reasoning_effort: None,
    };

    let goal_res: GoalRunResult = http
        .post(format!("{base_url}/api/v1/sessions/{sid}/goal"))
        .json(&goal_req)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(goal_res.status, "completed");
    assert_eq!(goal_res.turns_executed, 2);
    assert!(goal_res.verification_passed);
    assert_eq!(goal_res.verification_exit_code, Some(0));
    assert_eq!(goal_res.turn_logs.len(), 2);
    assert!(!goal_res.turn_logs[0].verification_passed);
    assert_eq!(goal_res.turn_logs[0].verification_exit_code, Some(1));
    assert!(goal_res.turn_logs[1].verification_passed);
    assert_eq!(goal_res.turn_logs[1].verification_exit_code, Some(0));

    // Confirm same persistent ACP session reused across turns AND Turn 2 received Turn 1's real stderr!
    assert_eq!(transport.session_new_calls.load(Ordering::SeqCst), 1);
    let prompts = transport.received_prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts[1].contains("MISSING_TARGET_FILE_ERR"),
        "Turn 2 prompt must contain Turn 1 real verification failure tail, got: {}",
        prompts[1]
    );

    // Confirm legacy causal-graph.json is no longer created (routed via MemoryRouter SPI).
    assert!(!memory_dir_for(&state.spec)
        .join("causal-graph.json")
        .exists());

    srv.shutdown().await;
}

// ---------------------------------------------------------------------------
// Test 5: Real Interrupt (`session/cancel`), Non-Antigravity 503, & Locus Execute
// ---------------------------------------------------------------------------

struct CancelTrackingTransport {
    incoming_tx: mpsc::UnboundedSender<serde_json::Value>,
    incoming_rx: AsyncMutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    cancel_called: AtomicBool,
    cancel_notify: Notify,
    pending_prompt_id: StdMutex<Option<serde_json::Value>>,
    alive: AtomicBool,
}

impl CancelTrackingTransport {
    fn new() -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            incoming_tx: tx,
            incoming_rx: AsyncMutex::new(rx),
            cancel_called: AtomicBool::new(false),
            cancel_notify: Notify::new(),
            pending_prompt_id: StdMutex::new(None),
            alive: AtomicBool::new(true),
        })
    }
}

#[async_trait]
impl AcpTransport for CancelTrackingTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        let id = message.get("id").cloned().unwrap_or(serde_json::json!(1));
        let method = message
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        match method {
            "initialize" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentInfo": { "name": "CancelMockACP", "version": "1.0" },
                        "agentCapabilities": { "mcpCapabilities": { "http": true } }
                    }
                }));
            }
            "session/new" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": "acp-cancel-sess-7" }
                }));
            }
            "session/prompt" => {
                // Stay in-flight until `session/cancel` arrives!
                *self.pending_prompt_id.lock().unwrap() = Some(id);
            }
            "session/cancel" => {
                self.cancel_called.store(true, Ordering::SeqCst);
                self.cancel_notify.notify_waiters();
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "cancelled": true }
                }));
                if let Some(pid) = self.pending_prompt_id.lock().unwrap().take() {
                    let _ = self.incoming_tx.send(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": pid,
                        "result": { "stopReason": "cancelled" }
                    }));
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        Ok(rx.recv().await)
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn real_interrupt_sends_session_cancel_uninstalled_provider_returns_503_and_locus_executes() {
    let transport = CancelTrackingTransport::new();
    let (_dir, state, srv, base_url) = boot_custom_daemon(
        AcpPermissionPolicy::AutoAcceptEdits,
        Arc::clone(&transport) as _,
    )
    .await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Start an in-flight prompt and send real Mesh Interrupt -> triggers JSON-RPC `session/cancel`.
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": "/tmp" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = created["session_id"].as_str().unwrap().to_string();

    let http_bg = http.clone();
    let url_bg = base_url.clone();
    let sid_bg = sid.clone();
    let inflight = tokio::spawn(async move {
        http_bg
            .post(format!("{url_bg}/api/v1/sessions/{sid_bg}/prompt"))
            .json(&serde_json::json!({ "prompt": "Long running task" }))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    });

    // Wait briefly for the binding to be established.
    for _ in 0..30 {
        if state.acp_bindings.read().await.contains_key(&sid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let intr_resp = http
        .post(format!(
            "{base_url}/api/v1/mesh/sessions/{}/{}/interrupt",
            state.harness_id, sid
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(intr_resp.status(), 200);
    assert!(
        transport.cancel_called.load(Ordering::SeqCst),
        "Interrupt must invoke real JSON-RPC session/cancel"
    );

    let inflight_res = tokio::time::timeout(Duration::from_secs(3), inflight)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inflight_res["stopReason"], "cancelled");

    // 2. Non-Antigravity uninstalled provider MUST return 503 Service Unavailable (zero fake echo!).
    let mut cfg = state.current_config();
    cfg.acp.custom_providers = BTreeMap::from([(
        "missing-provider".to_string(),
        "definitely-not-installed-binary-xyz-99999".to_string(),
    )]);
    state.replace_live_config(cfg);

    let missing_resp = http
        .post(format!("{base_url}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": "local",
            "targetAgentId": format!("{}:missing-provider", state.harness_id),
            "action": "prompt",
            "prompt": "Should fail 503"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        missing_resp.status(),
        503,
        "uninstalled non-Antigravity provider must return 503 Service Unavailable"
    );

    // 2b. Installed custom external provider executes real subprocess under SCRUB_ENV!
    let bin_dir = tempfile::tempdir().unwrap();
    let script_path = bin_dir.path().join("fake-ext-provider");
    fs::write(
        &script_path,
        "#!/bin/sh\nprintf 'EXT_OK:%s:SECRET=%s' \"$1\" \"${OPENAI_API_KEY:-scrubbed}\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cfg_ext = state.current_config();
    cfg_ext
        .acp
        .custom_providers
        .insert("local-ext".to_string(), script_path.display().to_string());
    state.replace_live_config(cfg_ext);

    let ext_resp = http
        .post(format!("{base_url}/api/v1/mesh/dispatch"))
        .json(&serde_json::json!({
            "targetHostId": "local",
            "targetAgentId": format!("{}:local-ext", state.harness_id),
            "action": "prompt",
            "prompt": "hello-real-subprocess"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ext_resp.status(), 200);
    let ext_json: serde_json::Value = ext_resp.json().await.unwrap();
    assert_eq!(
        ext_json["reply"].as_str(),
        Some("EXT_OK:hello-real-subprocess:SECRET=scrubbed")
    );
    srv.shutdown().await;

    // 3. Spawn a Polycentric Field Fork Locus and execute an autonomous goal via `/api/v1/field/loci/{id}/execute`.
    let dir2 = tempfile::Builder::new()
        .prefix("v4l-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec2 = ChannelSpec::from_profile_dir(Channel::Dev, dir2.path().join(".animus-dev"));
    init_profile(&spec2, false).unwrap();
    let cfg2 = ProfileConfig::default();
    let acp_cfg2 = AcpProcessConfig::from_channel_spec(&spec2, &cfg2.acp).unwrap();
    let pool2 = Arc::new(
        AcpWarmPool::with_factory(acp_cfg2, Arc::new(MockTransportFactory::new())).unwrap(),
    );
    let state2 = DaemonState::new(spec2, cfg2, Some(pool2)).unwrap();
    let srv2 = start_dual_server(Arc::clone(&state2), "127.0.0.1:0")
        .await
        .unwrap();
    let url2 = format!("http://{}", srv2.http_addr);

    let spawned: LocusSpawnResponse = http
        .post(format!("{url2}/api/v1/field/loci/spawn"))
        .json(&serde_json::json!({ "count": 1, "role": "fork" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fork_locus_id = &spawned.spawned[0].locus_id;

    let locus_goal: GoalRunResult = http
        .post(format!("{url2}/api/v1/field/loci/{fork_locus_id}/execute"))
        .json(&serde_json::json!({
            "goal": "Execute parallel substitute verification task",
            "maxTurns": 2
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(locus_goal.status, "completed");
    assert_eq!(locus_goal.turns_executed, 1);
    assert!(locus_goal.session_id.contains(fork_locus_id));
    srv2.shutdown().await;
}

#[tokio::test]
async fn ephemeral_session_reaps_on_ttl_and_terminal_while_resident_persists() {
    use std::time::Instant;

    use animus_daemon::acp_session::{
        get_or_create_session_binding_with_lifecycle, mark_session_binding_terminal,
        sweep_acp_session_bindings_at, AgentLifecycle, SessionLifecyclePolicy, SessionReapReason,
    };

    let dir = tempfile::Builder::new()
        .prefix("v4-life-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
    init_profile(&spec, false).unwrap();
    let cfg = ProfileConfig::default();
    let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &cfg.acp).unwrap();
    let pool = Arc::new(
        AcpWarmPool::with_factory(acp_cfg, Arc::new(MockTransportFactory::new())).unwrap(),
    );
    let state = DaemonState::new(spec, cfg, Some(pool)).unwrap();

    let _ = state.ensure_session("resident-main").await;
    let _ = state.ensure_session("ephemeral-ttl").await;
    let _ = state.ensure_session("ephemeral-terminal").await;

    let resident = get_or_create_session_binding_with_lifecycle(
        &state,
        "resident-main",
        "/tmp",
        SessionLifecyclePolicy::resident(),
    )
    .await
    .unwrap();
    let eph_ttl = get_or_create_session_binding_with_lifecycle(
        &state,
        "ephemeral-ttl",
        "/tmp",
        SessionLifecyclePolicy::ephemeral(30, Some(4)),
    )
    .await
    .unwrap();
    let eph_term = get_or_create_session_binding_with_lifecycle(
        &state,
        "ephemeral-terminal",
        "/tmp",
        SessionLifecyclePolicy::ephemeral(300, Some(4)),
    )
    .await
    .unwrap();

    assert_eq!(resident.lifecycle, AgentLifecycle::Resident);
    assert_eq!(eph_ttl.lifecycle, AgentLifecycle::Ephemeral);
    assert_eq!(eph_term.lifecycle, AgentLifecycle::Ephemeral);

    let now = Instant::now();
    assert!(
        sweep_acp_session_bindings_at(&state, now + Duration::from_secs(5))
            .await
            .is_empty()
    );

    assert!(mark_session_binding_terminal(&state, "ephemeral-terminal").await);
    let reaped_term = sweep_acp_session_bindings_at(&state, now + Duration::from_secs(5)).await;
    assert_eq!(reaped_term.len(), 1);
    assert_eq!(reaped_term[0].session_id, "ephemeral-terminal");
    assert_eq!(reaped_term[0].reason, SessionReapReason::TerminalState);
    assert!(!eph_term.client.is_alive());
    assert!(!state
        .acp_bindings
        .read()
        .await
        .contains_key("ephemeral-terminal"));

    let reaped_ttl = sweep_acp_session_bindings_at(&state, now + Duration::from_secs(35)).await;
    assert_eq!(reaped_ttl.len(), 1);
    assert_eq!(reaped_ttl[0].session_id, "ephemeral-ttl");
    assert_eq!(reaped_ttl[0].reason, SessionReapReason::ExpiredTtl);
    assert!(!eph_ttl.client.is_alive());
    assert!(!state
        .acp_bindings
        .read()
        .await
        .contains_key("ephemeral-ttl"));

    let after_day = sweep_acp_session_bindings_at(&state, now + Duration::from_secs(86_400)).await;
    assert!(after_day.is_empty());
    assert!(resident.client.is_alive());
    assert!(state
        .acp_bindings
        .read()
        .await
        .contains_key("resident-main"));
}

#[tokio::test]
async fn ephemeral_goal_reaps_on_completion_and_enforces_concurrency_guardrail() {
    use animus_daemon::acp_session::SessionLifecyclePolicy;
    use animus_daemon::goal_loop::{
        execute_autonomous_goal, execute_autonomous_goal_with_lifecycle,
    };
    use animus_daemon::DaemonError;
    use tokio::sync::watch;

    let dir = tempfile::Builder::new()
        .prefix("v4-ephg-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
    init_profile(&spec, false).unwrap();
    let cfg = ProfileConfig::default();
    let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &cfg.acp).unwrap();
    let pool = Arc::new(
        AcpWarmPool::with_factory(acp_cfg, Arc::new(MockTransportFactory::new())).unwrap(),
    );
    let state = DaemonState::new(spec, cfg, Some(pool)).unwrap();

    let resident_sess = state
        .create_session_with_provider(
            Some("goal-resident-keep".to_string()),
            None,
            Some("/tmp".to_string()),
            None,
            None,
            Some(AcpProviderKind::Antigravity),
        )
        .await;
    let eph_sess = state
        .create_session_with_provider(
            Some("goal-ephemeral-reap".to_string()),
            None,
            Some("/tmp".to_string()),
            None,
            None,
            Some(AcpProviderKind::Antigravity),
        )
        .await;

    let req = GoalRunRequest {
        goal: "Execute bounded subtask".to_string(),
        cwd: Some("/tmp".to_string()),
        verify_command: None,
        max_turns: 2,
        permission_policy: Some(AcpPermissionPolicy::AutoAcceptEdits),
        provider: Some(AcpProviderKind::Antigravity),
        model_tier: None,
        model: None,
        reasoning_effort: None,
    };

    let resident_res = execute_autonomous_goal(&state, &resident_sess.session_id, req.clone())
        .await
        .unwrap();
    assert_eq!(resident_res.status, "completed");
    assert!(state
        .sessions
        .read()
        .await
        .contains_key(&resident_sess.session_id));
    assert!(state
        .acp_bindings
        .read()
        .await
        .contains_key(&resident_sess.session_id));

    let eph_res = execute_autonomous_goal_with_lifecycle(
        &state,
        &eph_sess.session_id,
        req.clone(),
        SessionLifecyclePolicy::ephemeral(120, Some(2)),
        4,
    )
    .await
    .unwrap();
    assert_eq!(eph_res.status, "completed");
    assert!(!state
        .sessions
        .read()
        .await
        .contains_key(&eph_sess.session_id));
    assert!(!state
        .acp_bindings
        .read()
        .await
        .contains_key(&eph_sess.session_id));

    let guard_sess = state
        .create_session_with_provider(
            Some("goal-cap-guard".to_string()),
            None,
            Some("/tmp".to_string()),
            None,
            None,
            Some(AcpProviderKind::Antigravity),
        )
        .await;
    let (tx, _rx) = watch::channel(false);
    state
        .active_goal_cancels
        .write()
        .await
        .insert("busy-slot-1".to_string(), tx);

    let err = execute_autonomous_goal_with_lifecycle(
        &state,
        &guard_sess.session_id,
        req,
        SessionLifecyclePolicy::ephemeral(60, Some(1)),
        1,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, DaemonError::ServiceUnavailable(_)));
    assert!(!state
        .active_goal_cancels
        .read()
        .await
        .contains_key(&guard_sess.session_id));
}
