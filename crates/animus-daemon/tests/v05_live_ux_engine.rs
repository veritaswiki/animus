//! End-to-end verification suite for v0.5 Live UX Rust core engine fixes:
//! 1. Built-in control-plane (`animus_render_ui`, `mcp_animus-control-plane_*`) and workspace
//!    read-only (`read_file`, `glob`) auto-allow under `ApprovalRequired` (zero self-deadlock),
//!    plus real-time `DaemonStreamEvent::ApprovalRequested` SSE broadcast & accurate
//!    `GET /api/v1/health` `pendingApprovals` for high-risk tools.
//! 2. Multi-provider `POST /api/v1/sessions` (`provider`, `title`, default `plain`, resolved `cwd`),
//!    `POST /api/v1/sessions/{id}/prompt` provider routing, 0ms `ThinkingDelta`, real-time
//!    chunked `TextDelta` + `ThinkingSummary` + `ContextMeterUpdated` from external CLI
//!    subprocesses, and real subprocess termination via `POST /api/v1/sessions/{id}/cancel`.
//! 3. Read-only `GET /api/v1/workspace/changes` against real Git repositories and non-Git dirs.

use std::collections::BTreeMap;
use std::fs;
use std::process::Command as StdCommand;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use animus_acp::{AcpError, AcpProcessConfig, AcpTransport, AcpTransportFactory, AcpWarmPool};
use animus_core::profile::init_profile;
use animus_daemon::{start_dual_server, DaemonState, RunningDaemonServer};
use animus_protocol::{
    AcpPermissionPolicy, AcpProviderKind, Channel, ChannelSpec, DaemonStreamEvent, ProfileConfig,
};
use async_trait::async_trait;
use tokio::sync::{mpsc, Mutex as AsyncMutex};

struct ScriptedPermissionTransport {
    tool_name: String,
    tool_kind: Option<String>,
    target_path: Option<String>,
    command_text: Option<String>,
    incoming_tx: mpsc::UnboundedSender<serde_json::Value>,
    incoming_rx: AsyncMutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    pending_prompt_id: StdMutex<Option<serde_json::Value>>,
    observed_reply: StdMutex<Option<serde_json::Value>>,
    alive: AtomicBool,
}

impl ScriptedPermissionTransport {
    fn new(
        tool_name: &str,
        tool_kind: Option<&str>,
        target_path: Option<&str>,
        command_text: Option<&str>,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            tool_name: tool_name.to_string(),
            tool_kind: tool_kind.map(ToString::to_string),
            target_path: target_path.map(ToString::to_string),
            command_text: command_text.map(ToString::to_string),
            incoming_tx: tx,
            incoming_rx: AsyncMutex::new(rx),
            pending_prompt_id: StdMutex::new(None),
            observed_reply: StdMutex::new(None),
            alive: AtomicBool::new(true),
        })
    }

    fn observed_reply(&self) -> Option<serde_json::Value> {
        self.observed_reply.lock().unwrap().clone()
    }
}

#[async_trait]
impl AcpTransport for ScriptedPermissionTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        if !self.is_alive() {
            return Err(AcpError::Closed);
        }
        if message.get("method").is_none() && message.get("id") == Some(&serde_json::json!(7001)) {
            *self.observed_reply.lock().unwrap() = Some(message.clone());
            let outcome = message["result"]["outcome"]["outcome"]
                .as_str()
                .unwrap_or("cancelled");
            let prompt_id = self
                .pending_prompt_id
                .lock()
                .unwrap()
                .take()
                .unwrap_or(serde_json::json!(3));
            let stop_reason = if outcome == "selected" {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "acp-v05-perm-1",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Tool executed cleanly." }
                        }
                    }
                }));
                "end_turn"
            } else {
                "cancelled"
            };
            let _ = self.incoming_tx.send(serde_json::json!({
                "jsonrpc": "2.0",
                "id": prompt_id,
                "result": { "stopReason": stop_reason }
            }));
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
                        "agentInfo": { "name": "V05PermMock", "version": "1.0" },
                        "agentCapabilities": { "mcpCapabilities": { "http": true } }
                    }
                }));
            }
            "session/new" => {
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": "acp-v05-perm-1" }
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
                let mut tool_call = serde_json::json!({
                    "toolCallId": "tc-v05-1",
                    "name": self.tool_name,
                    "title": self.tool_name,
                    "rawInput": raw_input,
                });
                if let Some(kind) = &self.tool_kind {
                    tool_call["kind"] = serde_json::json!(kind);
                }
                let _ = self.incoming_tx.send(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 7001,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "acp-v05-perm-1",
                        "toolCall": tool_call,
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

struct SingleFactory {
    transport: Arc<dyn AcpTransport>,
}

#[async_trait]
impl AcpTransportFactory for SingleFactory {
    async fn create(&self, config: &AcpProcessConfig) -> Result<Arc<dyn AcpTransport>, AcpError> {
        let _ = config.build_args()?;
        Ok(Arc::clone(&self.transport))
    }
}

async fn boot_v05_daemon(
    policy: AcpPermissionPolicy,
    transport: Option<Arc<dyn AcpTransport>>,
) -> (
    tempfile::TempDir,
    Arc<DaemonState>,
    RunningDaemonServer,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("v5-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
    init_profile(&spec, false).unwrap();
    let mut cfg = ProfileConfig::default();
    cfg.acp.permission_policy = policy;
    cfg.acp.warm_pool_size = 0;

    let pool = transport.map(|t| {
        let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &cfg.acp).unwrap();
        Arc::new(
            AcpWarmPool::with_factory(acp_cfg, Arc::new(SingleFactory { transport: t })).unwrap(),
        )
    });

    let state = DaemonState::new(spec, cfg, pool).unwrap();
    let srv = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://{}", srv.http_addr);
    (dir, state, srv, url)
}

#[tokio::test]
async fn animus_render_ui_auto_allows_and_high_risk_tool_emits_approval_requested_sse() {
    let ws = tempfile::tempdir().unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Under default ApprovalRequired, `mcp_animus-control-plane_animus_render_ui` (even with
    //    no explicit `kind`, which previously fell back to `"execute"`) MUST auto-allow without HITL!
    let t_ui = ScriptedPermissionTransport::new(
        "mcp_animus-control-plane_animus_render_ui",
        None,
        None,
        None,
    );
    let (_d1, st1, srv1, url1) = boot_v05_daemon(
        AcpPermissionPolicy::ApprovalRequired,
        Some(Arc::clone(&t_ui) as _),
    )
    .await;

    let created1: serde_json::Value = http
        .post(format!("{url1}/api/v1/sessions"))
        .json(&serde_json::json!({
            "cwd": ws.path().display().to_string(),
            "title": "Render UI Test"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created1["genui_mode"], "plain");
    assert_eq!(created1["title"], "Render UI Test");
    let sid1 = created1["session_id"].as_str().unwrap().to_string();

    let resp1: serde_json::Value = tokio::time::timeout(
        Duration::from_secs(3),
        http.post(format!("{url1}/api/v1/sessions/{sid1}/prompt"))
            .json(&serde_json::json!({ "prompt": "Render status card" }))
            .send(),
    )
    .await
    .expect("animus_render_ui must NEVER deadlock waiting for HITL")
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(resp1["stopReason"], "end_turn");
    assert_eq!(
        t_ui.observed_reply().unwrap()["result"]["outcome"]["outcome"],
        "selected"
    );
    assert!(st1.approvals.read().await.is_empty());
    srv1.shutdown().await;

    // 2. High-risk tool under ApprovalRequired MUST emit `DaemonStreamEvent::ApprovalRequested`
    //    over SSE AND increment `/api/v1/health` `pendingApprovals`!
    let t_risk = ScriptedPermissionTransport::new(
        "run_command",
        Some("execute"),
        None,
        Some("rm -rf /tmp/demo"),
    );
    let (_d2, st2, srv2, url2) = boot_v05_daemon(
        AcpPermissionPolicy::ApprovalRequired,
        Some(Arc::clone(&t_risk) as _),
    )
    .await;
    let mut sse_rx = st2.event_tx.subscribe();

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

    let http_bg = http.clone();
    let url_bg = url2.clone();
    let sid_bg = sid2.clone();
    let prompt_task = tokio::spawn(async move {
        http_bg
            .post(format!("{url_bg}/api/v1/sessions/{sid_bg}/prompt"))
            .json(&serde_json::json!({ "prompt": "Run risky shell command" }))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    });

    // Wait for `ApprovalRequested` event on SSE broadcast!
    let mut approval_proposal = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(DaemonStreamEvent::ApprovalRequested { proposal })) =
            tokio::time::timeout(Duration::from_millis(200), sse_rx.recv()).await
        {
            approval_proposal = Some(*proposal);
            break;
        }
    }
    let prop = approval_proposal.expect("must broadcast DaemonStreamEvent::ApprovalRequested");
    assert!(prop.proposal_id.starts_with("apr-"));
    assert!(prop.title.contains("run_command"));
    assert!(prop.unified_diff.contains("rm -rf /tmp/demo"));

    // Verify `/api/v1/health` accurately reports `pendingApprovals == 1`.
    let health: serde_json::Value = http
        .get(format!("{url2}/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["pendingApprovals"], 1);

    // Reject via `/api/v1/approvals/{id}/decide` and verify `pendingApprovals` drops back to 0.
    let list: serde_json::Value = http
        .get(format!("{url2}/api/v1/approvals"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chal = &list["approvals"][0]["challenge"];
    assert_eq!(chal["approvalId"].as_str(), Some(prop.proposal_id.as_str()));

    let decide = http
        .post(format!(
            "{url2}/api/v1/approvals/{}/decide",
            prop.proposal_id
        ))
        .json(&serde_json::json!({
            "decision": "reject",
            "diffSha256": chal["diffSha256"],
            "nonce": chal["nonce"],
            "reason": "Blocked in test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(decide.status(), 200);

    let prompt_out = tokio::time::timeout(Duration::from_secs(3), prompt_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prompt_out["stopReason"], "cancelled");

    let health_after: serde_json::Value = http
        .get(format!("{url2}/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health_after["pendingApprovals"], 0);

    srv2.shutdown().await;
}

#[tokio::test]
async fn prompt_session_routes_external_provider_streams_chunks_and_cancels_subprocess() {
    let (_dir, state, srv, base_url) =
        boot_v05_daemon(AcpPermissionPolicy::ApprovalRequired, None).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Register a real streaming shell script as custom external provider.
    let bin_dir = tempfile::tempdir().unwrap();
    let stream_script = bin_dir.path().join("streaming-provider.sh");
    fs::write(
        &stream_script,
        "#!/bin/sh\nprintf 'CHUNK_ONE:'\nsleep 0.15\nprintf 'CHUNK_TWO:%s' \"$1\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stream_script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = state.current_config();
    cfg.acp.custom_providers =
        BTreeMap::from([("custom".to_string(), stream_script.display().to_string())]);
    state.replace_live_config(cfg);

    let mut sse_rx = state.event_tx.subscribe();

    // Create session explicitly routed to `custom` provider with empty cwd -> resolved to valid dir.
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({
            "provider": AcpProviderKind::Custom,
            "cwd": "."
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created["provider"], "custom");
    assert_ne!(created["cwd"].as_str(), Some("."));
    assert!(std::path::Path::new(created["cwd"].as_str().unwrap()).is_dir());
    let sid = created["session_id"].as_str().unwrap().to_string();

    let prompt_resp: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions/{sid}/prompt"))
        .json(&serde_json::json!({
            "prompt": "hello-stream",
            "provider": AcpProviderKind::Custom
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prompt_resp["stopReason"], "end_turn");
    assert_eq!(prompt_resp["response"], "CHUNK_ONE:CHUNK_TWO:hello-stream");

    let mut events = Vec::new();
    while let Ok(ev) = sse_rx.try_recv() {
        events.push(ev);
    }
    assert!(
        events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ThinkingDelta {
                session_id,
                phase_label: Some(lbl),
                elapsed_ms: 0,
                ..
            } if session_id == &sid && lbl.contains("Connecting to custom")
        )),
        "must emit immediate 0ms ThinkingDelta: {events:?}"
    );
    assert!(
        events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ThinkingSummary { session_id, .. } if session_id == &sid
        )),
        "must emit ThinkingSummary before text streaming"
    );
    let text_deltas: Vec<&str> = events
        .iter()
        .filter_map(|ev| match ev {
            DaemonStreamEvent::TextDelta {
                session_id, delta, ..
            } if session_id == &sid => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        text_deltas.len() >= 2,
        "must stream chunks incrementally, got: {text_deltas:?}"
    );
    assert!(
        events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ContextMeterUpdated { meter }
                if meter.session_id == sid && meter.input_tokens > 0 && meter.output_tokens > 0
        )),
        "must update ContextMeterUpdated after external provider turn"
    );

    // 2. Replace custom provider with a long-sleeping script and verify `POST /api/v1/sessions/{id}/cancel`
    //    terminates the subprocess immediately (< 2s instead of 30s)!
    let slow_script = bin_dir.path().join("slow-provider.sh");
    fs::write(
        &slow_script,
        "#!/bin/sh\nprintf 'STARTED_LONG_JOB'\nsleep 30\nprintf 'SHOULD_NOT_REACH'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&slow_script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cfg_slow = state.current_config();
    cfg_slow.acp.custom_providers =
        BTreeMap::from([("custom".to_string(), slow_script.display().to_string())]);
    state.replace_live_config(cfg_slow);

    let http_bg = http.clone();
    let url_bg = base_url.clone();
    let sid_bg = sid.clone();
    let started = Instant::now();
    let slow_task = tokio::spawn(async move {
        http_bg
            .post(format!("{url_bg}/api/v1/sessions/{sid_bg}/prompt"))
            .json(&serde_json::json!({ "prompt": "run long sleep" }))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    });

    // Wait until the subprocess is registered in `active_external_cancels`.
    for _ in 0..40 {
        if state
            .active_external_cancels
            .read()
            .await
            .contains_key(&sid)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let cancel_resp: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions/{sid}/cancel"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancel_resp["cancelled"], true);
    assert_eq!(cancel_resp["externalCancelled"], true);

    let slow_out = tokio::time::timeout(Duration::from_secs(3), slow_task)
        .await
        .expect("cancelled external subprocess must terminate immediately")
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(slow_out["stopReason"], "cancelled");
    assert!(!slow_out["response"]
        .as_str()
        .unwrap_or("")
        .contains("SHOULD_NOT_REACH"));

    srv.shutdown().await;
}

#[tokio::test]
async fn workspace_changes_api_inspects_real_git_repo_and_non_git_directory() {
    let (_dir, _state, srv, base_url) =
        boot_v05_daemon(AcpPermissionPolicy::ApprovalRequired, None).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Non-git directory gracefully returns `isGitRepo: false`.
    let non_git = tempfile::tempdir().unwrap();
    let non_git_resp: serde_json::Value = http
        .get(format!("{base_url}/api/v1/workspace/changes"))
        .query(&[("cwd", non_git.path().display().to_string())])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(non_git_resp["isGitRepo"], false);
    assert_eq!(non_git_resp["branch"], "");
    assert!(non_git_resp["files"].as_array().unwrap().is_empty());

    // 2. Real temporary git repository with M, A, D, and ? changes.
    let repo = tempfile::tempdir().unwrap();
    let run_git = |args: &[&str]| {
        let out = StdCommand::new("git")
            .args(args)
            .current_dir(repo.path())
            .env("GIT_AUTHOR_NAME", "Animus Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Animus Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_git(&["init", "-b", "feat/test-branch"]);
    fs::write(repo.path().join("keep.txt"), "line1\nline2\n").unwrap();
    fs::write(repo.path().join("drop.txt"), "bye\n").unwrap();
    run_git(&["add", "keep.txt", "drop.txt"]);
    run_git(&["commit", "-m", "initial commit"]);

    // Modify `keep.txt`, delete `drop.txt`, stage new `added.txt`, leave `untracked.txt` untracked.
    fs::write(repo.path().join("keep.txt"), "line1\nline2-edited\nline3\n").unwrap();
    fs::remove_file(repo.path().join("drop.txt")).unwrap();
    fs::write(repo.path().join("added.txt"), "a1\na2\n").unwrap();
    run_git(&["add", "added.txt"]);
    fs::write(repo.path().join("untracked.txt"), "hello\n").unwrap();

    // Bind a session to `repo` and query via `?sessionId=...`.
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({ "cwd": repo.path().display().to_string() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = created["session_id"].as_str().unwrap();

    let git_resp: serde_json::Value = http
        .get(format!("{base_url}/api/v1/workspace/changes"))
        .query(&[("sessionId", sid)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(git_resp["isGitRepo"], true);
    assert_eq!(git_resp["branch"], "feat/test-branch");
    let files = git_resp["files"].as_array().unwrap();
    let find_file = |p: &str| files.iter().find(|f| f["path"] == p).cloned();

    let keep = find_file("keep.txt").expect("keep.txt present");
    assert_eq!(keep["status"], "M");
    assert_eq!(keep["additions"], 2);
    assert_eq!(keep["deletions"], 1);

    let added = find_file("added.txt").expect("added.txt present");
    assert_eq!(added["status"], "A");
    assert_eq!(added["additions"], 2);
    assert_eq!(added["deletions"], 0);

    let dropped = find_file("drop.txt").expect("drop.txt present");
    assert_eq!(dropped["status"], "D");
    assert_eq!(dropped["deletions"], 1);

    let untracked = find_file("untracked.txt").expect("untracked.txt present");
    assert_eq!(untracked["status"], "?");

    srv.shutdown().await;
}
