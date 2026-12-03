use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{AcpProcessConfig, AcpWarmPool, MockTransportFactory};
use animus_core::context::{JournalEntryKind, WorkingContext};
use animus_core::evolution::{ProposalDraft, ProposalStatus, ShadowReplayComparison};
use animus_core::gene_store::{GeneAsset, GeneCommitPolicy};
use animus_core::profile::{
    backup_config, init_profile, load_profile, write_private_file, ProfileResolveOptions,
};
use animus_core::CoreRuntime;
use animus_daemon::crypto::{verify_agent_card_signature, verify_relay_challenge_signature};
use animus_daemon::state::{
    BoundedNonceSet, OpsAuditEntry, MAX_CONSUMED_NONCES, MAX_IN_MEMORY_SESSIONS, MAX_MCP_SESSIONS,
    MAX_OPS_AUDIT_ENTRIES,
};
use animus_daemon::{
    compute_reconnect_backoff_ms, control_plane_tools, estimate_schema_tokens, start_dual_server,
    validate_relay_url, A2aClient, DaemonState, DeviceIdentity, HubApprovalAttestation,
    HubApprovalAttestationPayload, RelayConnector, RelayConnectorConfig,
    MAX_CONTROL_PLANE_SCHEMA_TOKENS,
};
use animus_protocol::a2a::{
    extensions, methods, Message, Part, RelayCaller, RelayEnvelope, RelayFrame, Role,
    SendMessageConfiguration, SendMessageRequest, SendMessageResponse, StreamResponse, TaskState,
    A2A_HEADER_VERSION, A2A_MEDIA_TYPE, A2A_WIRE_VERSION,
};
use animus_protocol::hook::HookEvent;
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    CardBlock, CardSchema, Channel, ChannelSpec, DaemonStreamEvent, GenUiMode, GeneComponent,
    ProfileConfig, Severity, Tier2Widget, UiArtifactRef,
};
use axum::extract::ws::{CloseFrame, Message as AxumWsMessage, WebSocket, WebSocketUpgrade};
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

/// Sends a synchronous HTTP/1.1 `POST /api/v1/hooks/{event}` over the daemon's `0600` UDS
/// (mirroring `animus-hook` without coupling `animus-daemon` to the CLI thin client crate).
fn post_hook_uds(
    event: HookEvent,
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
) -> serde_json::Value {
    let mut stream = UnixStream::connect(socket_path).expect("connect to daemon 0600 UDS");
    stream.set_read_timeout(Some(timeout)).unwrap();
    stream.set_write_timeout(Some(timeout)).unwrap();
    let body = stdin_json.as_bytes();
    let req = format!(
        "POST /api/v1/hooks/{} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        event.as_kebab(),
        body.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("valid HTTP response over UDS");
    let headers = std::str::from_utf8(&raw[..header_end]).unwrap();
    assert!(
        headers.starts_with("HTTP/1.1 200"),
        "unexpected UDS status: {headers}"
    );
    serde_json::from_slice(&raw[header_end + 4..]).expect("valid hook JSON response")
}

async fn boot_test_daemon(
    channel: Channel,
    with_mock_acp: bool,
) -> (
    tempfile::TempDir,
    Arc<DaemonState>,
    animus_daemon::RunningDaemonServer,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("ad-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(channel, dir.path().join(channel.profile_dir_name()));
    let config = ProfileConfig::default();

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

#[tokio::test]
async fn dual_channel_isolation_uds_0600_and_key_0600_security() {
    let (_dir_dev, state_dev, srv_dev, url_dev) = boot_test_daemon(Channel::Dev, false).await;
    let (_dir_stable, state_stable, srv_stable, url_stable) =
        boot_test_daemon(Channel::Stable, false).await;

    // UDS sockets must have strict 0600 permissions.
    let dev_sock_mode = std::fs::metadata(&srv_dev.uds_path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let stable_sock_mode = std::fs::metadata(&srv_stable.uds_path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dev_sock_mode, 0o600);
    assert_eq!(stable_sock_mode, 0o600);

    // Ed25519 keys must be isolated per channel with strict 0600 permissions.
    assert_ne!(
        state_dev.identity.public_key_b64url(),
        state_stable.identity.public_key_b64url()
    );
    let dev_key_mode = std::fs::metadata(state_dev.identity.key_path())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dev_key_mode, 0o600);

    // Health endpoints report isolated channel identities & default ports.
    let client = reqwest::Client::new();
    let dev_health: serde_json::Value = client
        .get(format!("{url_dev}/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let stable_health: serde_json::Value = client
        .get(format!("{url_stable}/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dev_health["channel"], "dev");
    assert_eq!(dev_health["bindAddr"], "127.0.0.1:17421");
    assert_eq!(stable_health["channel"], "stable");
    assert_eq!(stable_health["bindAddr"], "127.0.0.1:17420");

    // Insecure key permissions (0644) must be rejected on reload!
    let bad_dir = tempfile::tempdir().unwrap();
    let id_first = DeviceIdentity::load_or_generate(bad_dir.path(), Channel::Dev).unwrap();
    std::fs::set_permissions(id_first.key_path(), std::fs::Permissions::from_mode(0o644)).unwrap();
    let err = DeviceIdentity::load_or_generate(bad_dir.path(), Channel::Dev)
        .expect_err("must reject 0644 Ed25519 private key");
    assert!(err.to_string().contains("0600"));

    srv_dev.shutdown().await;
    srv_stable.shutdown().await;
}

#[tokio::test]
async fn control_plane_mcp_caps_tools_stores_html_out_of_band_and_broadcasts_events() {
    let tools = control_plane_tools();
    assert!(tools.len() <= 2);
    assert_eq!(tools[0].name, "animus_render_ui");
    assert_eq!(tools[1].name, "animus_control");
    let token_est = estimate_schema_tokens(&tools);
    assert!(
        token_est < MAX_CONTROL_PLANE_SCHEMA_TOKENS,
        "Control Plane MCP schema too large: {token_est} >= {MAX_CONTROL_PLANE_SCHEMA_TOKENS}"
    );

    let (_dir, state, srv, base_url) = boot_test_daemon(Channel::Dev, false).await;
    let mut events_rx = state.event_tx.subscribe();
    let http = reqwest::Client::new();

    // 1. MCP initialize & tools/list
    let init_resp = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }))
        .send()
        .await
        .unwrap();
    assert!(init_resp.headers().get("Mcp-Session-Id").is_some());

    let list_resp: serde_json::Value = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_resp["result"]["tools"].as_array().unwrap().len(), 2);

    // 2. Call animus_render_ui with Tier 2 HtmlWidget -> raw HTML persisted out-of-band,
    // model receives ONLY UiArtifactRef (ZERO raw HTML in trajectory response!).
    let raw_html =
        "<section class='card'><svg viewBox='0 0 120 40'><path d='M0 30 L120 5'/></svg></section>";
    let call_resp: serde_json::Value = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "animus_render_ui",
                "arguments": {
                    "session_id": "sess-mcp-1",
                    "mode": "html_widget",
                    "widget": Tier2Widget::HtmlWidget {
                        title: "Latency Sparkline".to_string(),
                        html: raw_html.to_string(),
                        max_height_px: Some(260),
                        summary: "Latency sparkline p99 < 12ms".to_string(),
                    }
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let call_str = serde_json::to_string(&call_resp).unwrap();
    assert!(
        !call_str.contains("<svg"),
        "raw Tier 2 HTML MUST NEVER leak back into model trajectory response"
    );

    let artifact_ref: UiArtifactRef =
        serde_json::from_value(call_resp["result"]["structuredContent"].clone()).unwrap();
    assert_eq!(artifact_ref.summary, "Latency sparkline p99 < 12ms");
    assert!(artifact_ref.ui_artifact_id.starts_with("ui-"));

    // 3. Verify real-time DaemonStreamEvent::GenUiWidget broadcast was emitted.
    let mut saw_widget_event = false;
    while let Ok(ev) = events_rx.try_recv() {
        if let DaemonStreamEvent::GenUiWidget {
            artifact_ref: ev_ref,
            ..
        } = ev
        {
            assert_eq!(ev_ref.ui_artifact_id, artifact_ref.ui_artifact_id);
            saw_widget_event = true;
        }
    }
    assert!(saw_widget_event);

    // 4. Fetch persisted Tier 2 HTML over `/api/v1/artifacts/{id}` and verify strict security CSP.
    let art_resp = http
        .get(format!(
            "{base_url}/api/v1/artifacts/{}",
            artifact_ref.ui_artifact_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(art_resp.status(), 200);
    let csp = art_resp
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("connect-src 'none'"));
    assert_eq!(art_resp.text().await.unwrap(), raw_html);

    // 4b. Submit Tier 2 widget action over `POST /api/v1/artifacts/{id}/action`
    let action_resp: serde_json::Value = http
        .post(format!(
            "{base_url}/api/v1/artifacts/{}/action",
            artifact_ref.ui_artifact_id
        ))
        .json(&serde_json::json!({
            "actionId": "refresh-chart",
            "payload": { "range": "5m" }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(action_resp["accepted"], true);
    assert_eq!(action_resp["artifactId"], artifact_ref.ui_artifact_id);

    let missing_action = http
        .post(format!(
            "{base_url}/api/v1/artifacts/ui-does-not-exist/action"
        ))
        .json(&serde_json::json!({ "actionId": "noop" }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_action.status(), 404);

    // 5. Reject unsafe Tier 2 HTML with 100vh or external links in MCP call.
    let bad_resp: serde_json::Value = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "animus_render_ui",
                "arguments": {
                    "mode": "html_widget",
                    "widget": {
                        "kind": "html_widget",
                        "title": "Bad",
                        "html": "<div style='height:100vh'>broken</div>",
                        "summary": "bad"
                    }
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(bad_resp["error"].is_object());

    // 6. Verify Tier 1 CardSchema call + animus_control context_rollover.
    let card = CardSchema {
        schema_version: "1.0".to_string(),
        title: Some("Build Summary".to_string()),
        subtitle: None,
        blocks: vec![CardBlock::Summary {
            headline: "All green".to_string(),
            body: "Zero warnings".to_string(),
            severity: Some(Severity::Success),
            badges: vec!["dev".to_string()],
        }],
    };
    let card_resp: serde_json::Value = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "animus_render_ui",
                "arguments": {
                    "session_id": "sess-mcp-1",
                    "mode": "card_schema",
                    "card": card
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(card_resp["result"]["isError"], false);

    let roll_resp: serde_json::Value = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "animus_control",
                "arguments": {
                    "action": "context_rollover",
                    "session_id": "sess-mcp-1",
                    "handoff_summary": "Finished MCP verification"
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        roll_resp["result"]["structuredContent"]["status"],
        "rolled_over"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn end_to_end_hooks_over_live_0600_uds_and_genui_stop_gate() {
    let (_dir, _state, srv, base_url) = boot_test_daemon(Channel::Dev, true).await;
    let uds_path = srv.uds_path.clone();
    let http = reqwest::Client::new();

    // 1. SessionStart via live 0600 UDS hook endpoint
    let uds_p = uds_path.clone();
    let start_out = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::SessionStart,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","cwd":"/tmp/work"}"#,
        )
    })
    .await
    .unwrap();
    assert!(
        start_out["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap()
            .contains("conv-e2e")
    );

    // 2. PreInvocation injects single-line `[animus-meter]`
    let uds_p = uds_path.clone();
    let pre_inv = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::PreInvocation,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","invocationNum":2}"#,
        )
    })
    .await
    .unwrap();
    let meter_line = pre_inv["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap();
    assert!(meter_line.starts_with("[animus-meter] turn=2 "));

    // 2b. PostToolUse over live UDS redacts vault.toml (canonical animus-protocol::hook)
    let uds_p = uds_path.clone();
    let post_vault = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::PostToolUse,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","toolCall":{"id":"tc-v","name":"read_file","args":{"Path":"/tmp/profile/secrets/vault.toml"}}}"#,
        )
    })
    .await
    .unwrap();
    assert!(post_vault["overwriteResult"]
        .as_str()
        .unwrap_or("")
        .contains("redacted"));

    // 3. Stop hook in StrictGenUi with NO_TOOL_CALL & !ui_emitted & !continuationActive => CONTINUE!
    let uds_p = uds_path.clone();
    let stop_block = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::Stop,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        )
    })
    .await
    .unwrap();
    assert_eq!(stop_block["decision"], "continue");
    assert!(stop_block["reason"]
        .as_str()
        .unwrap()
        .contains("animus_render_ui"));

    // 4. Stop hook with continuationActive == true => IMMEDIATELY ALLOW (never infinite loop!)
    let uds_p = uds_path.clone();
    let stop_cont = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::Stop,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","terminationReason":"NO_TOOL_CALL","continuationActive":true}"#,
        )
    })
    .await
    .unwrap();
    assert_eq!(stop_cont["decision"], "allow");

    // 5. After animus_render_ui executes, Stop hook allows immediately even with continuationActive=false.
    let _ = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": {
                "name": "animus_render_ui",
                "arguments": {
                    "session_id": "conv-e2e",
                    "mode": "card_schema",
                    "card": {
                        "schema_version": "1.0",
                        "blocks": [{"type": "summary", "headline": "Done", "body": "Ok"}]
                    }
                }
            }
        }))
        .send()
        .await
        .unwrap();

    let uds_p = uds_path.clone();
    let stop_after_ui = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::Stop,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        )
    })
    .await
    .unwrap();
    assert_eq!(stop_after_ui["decision"], "allow");

    // 6. Switch session to `plain` mode -> Stop allows without UI!
    let mode_resp = http
        .patch(format!("{base_url}/api/v1/sessions/conv-e2e/genui-mode"))
        .json(&serde_json::json!({ "mode": GenUiMode::Plain }))
        .send()
        .await
        .unwrap();
    assert_eq!(mode_resp.status(), 200);

    let uds_p = uds_path.clone();
    let stop_plain = tokio::task::spawn_blocking(move || {
        post_hook_uds(
            HookEvent::Stop,
            &uds_p,
            Duration::from_secs(2),
            r#"{"conversationId":"conv-e2e","terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        )
    })
    .await
    .unwrap();
    assert_eq!(stop_plain["decision"], "allow");

    // 7. Session prompt exercises mock ACP warm pool and updates optional `genuiMode`.
    let prompt_resp: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions/conv-e2e/prompt"))
        .json(&serde_json::json!({
            "prompt": "Check ACP warm pool",
            "genuiMode": "compact"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prompt_resp["stopReason"], "end_turn");
    assert_eq!(prompt_resp["session"]["genui_mode"], "compact");
    assert!(prompt_resp["response"]
        .as_str()
        .unwrap()
        .contains("Handled: Check ACP warm pool"));

    srv.shutdown().await;
}

#[tokio::test]
async fn approvals_diff_sha256_and_stable_ops_signed_release_guardrail() {
    let (_dir, state, srv, base_url) = boot_test_daemon(Channel::Stable, false).await;
    let http = reqwest::Client::new();

    // 1. Approval with diffSha256 + Hub Ed25519 attestation verification
    let hub_id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
    state.relay_status.write().await.hub_pub_key_b64 = Some(hub_id.public_key_b64url());

    let diff = "--- a/hooks.toml\n+++ b/hooks.toml\n+enforce = true\n";
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/approvals"))
        .json(&serde_json::json!({
            "taskId": "task-1",
            "lane": "guarded",
            "action": "evolution.apply_diff",
            "summary": "Enable strict stop gate",
            "diff": diff
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let approval_id = created["challenge"]["approvalId"].as_str().unwrap();
    let diff_sha = created["challenge"]["diffSha256"].as_str().unwrap();
    let nonce = created["challenge"]["nonce"].as_str().unwrap();
    assert_eq!(diff_sha, sha256_hex(diff.as_bytes()));

    // Wrong diffSha256 -> 409 Conflict
    let wrong_sha_resp = http
        .post(format!("{base_url}/api/v1/approvals/{approval_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": "0000000000000000000000000000000000000000000000000000000000000000"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_sha_resp.status(), 409);

    // Valid diffSha256 + signed Hub attestation (nested Hub format with JS `.000Z` RFC3339) -> 200 OK
    let issued = Utc::now().format("%Y-%m-%dT%H:%M:%S.000Z").to_string();
    let expires = (Utc::now() + chrono::Duration::seconds(300))
        .format("%Y-%m-%dT%H:%M:%S.000Z")
        .to_string();
    let mut att = HubApprovalAttestation {
        payload: HubApprovalAttestationPayload {
            approval_id: approval_id.to_string(),
            task_id: "task-1".to_string(),
            diff_sha256: diff_sha.to_string(),
            decision: "approve".to_string(),
            approver_sub: "owner-sub".to_string(),
            nonce: nonce.to_string(),
            issued_at: issued,
            expires_at: expires,
        },
        key_id: hub_id.key_id().to_string(),
        alg: "EdDSA".to_string(),
        signature: String::new(),
    };
    att.signature = hub_id.sign_b64url(&att.canonical_signing_bytes());

    let ok_resp = http
        .post(format!("{base_url}/api/v1/approvals/{approval_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": diff_sha,
            "nonce": nonce,
            "attestation": att
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), 200);

    // Replay of same approval -> 409 Conflict
    let replay_resp = http
        .post(format!("{base_url}/api/v1/approvals/{approval_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": diff_sha,
            "nonce": nonce
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay_resp.status(), 409);

    // 2. Stable ops.deploy MUST REJECT unsigned / branch / dirty / prerelease builds!
    for rejected_payload in [
        serde_json::json!({
            "op": "ops.deploy",
            "branch": "feat/experimental"
        }),
        serde_json::json!({
            "op": "ops.deploy",
            "releaseTag": "v0.2.0",
            "signedRelease": false,
            "sha256Sums": "a".repeat(64)
        }),
        serde_json::json!({
            "op": "ops.deploy",
            "releaseTag": "v0.2.0-rc1",
            "signedRelease": true,
            "releaseSignature": "valid-sig-placeholder-12345",
            "sha256Sums": "a".repeat(64)
        }),
        serde_json::json!({
            "op": "ops.deploy",
            "targetChannel": "dev",
            "releaseTag": "v0.2.0",
            "signedRelease": true,
            "releaseSignature": "valid-sig-placeholder-12345",
            "sha256Sums": "a".repeat(64)
        }),
        serde_json::json!({
            "op": "ops.deploy",
            "channel": "dev",
            "releaseTag": "v0.2.0",
            "signedRelease": true,
            "releaseSignature": "valid-sig-placeholder-12345",
            "sha256Sums": "a".repeat(64)
        }),
    ] {
        let resp = http
            .post(format!("{base_url}/api/v1/ops/action"))
            .json(&rejected_payload)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "stable must reject non-compliant ops.deploy: {rejected_payload}"
        );
    }

    // Valid signed annotated SemVer release on stable -> 200 OK
    let valid_release = http
        .post(format!("{base_url}/api/v1/ops/action"))
        .json(&serde_json::json!({
            "op": "ops.deploy",
            "releaseTag": "v1.0.0",
            "signedRelease": true,
            "releaseSignature": "sig-ed25519-release-attestation",
            "sha256Sums": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(valid_release.status(), 200);

    srv.shutdown().await;
}

#[tokio::test]
async fn google_a2a_v1_0_1_server_and_client_full_protocol_conformance() {
    let (_dir, state, srv, base_url) = boot_test_daemon(Channel::Dev, false).await;
    let a2a_client = A2aClient::new().with_extensions(vec![
        extensions::GENUI_V1.to_string(),
        extensions::GUARDED_APPROVAL_V1.to_string(),
    ]);

    // 1. Discovery + RFC 8785 JCS / EdDSA JWS verification
    let card = a2a_client
        .fetch_verified_agent_card(&base_url, &state.identity.verifying_key())
        .await
        .expect("signed AgentCard should verify");
    assert_eq!(card.supported_interfaces.len(), 2);
    assert_eq!(card.supported_interfaces[0].protocol_binding, "JSONRPC");
    assert_eq!(card.supported_interfaces[0].protocol_version, "1.0");
    assert_eq!(card.supported_interfaces[1].protocol_binding, "HTTP+JSON");
    assert_eq!(card.capabilities.extensions.len(), 3);

    // 2. Enforce A2A-Version: 1.0 (missing or "0.3" or "1.0.1" rejected with -32009 / 400)
    let raw_http = reqwest::Client::new();
    let missing_ver: serde_json::Value = raw_http
        .post(format!("{base_url}/a2a"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "ListTasks",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(missing_ver["error"]["code"], -32009);

    let patch_ver = raw_http
        .get(format!("{base_url}/tasks"))
        .header(A2A_HEADER_VERSION, "1.0.1")
        .send()
        .await
        .unwrap();
    assert_eq!(patch_ver.status(), 400);
    assert_eq!(
        patch_ver.headers().get("content-type").unwrap(),
        A2A_MEDIA_TYPE
    );

    // 3. JSON-RPC 2.0 PascalCase SendMessage + GetTask + ListTasks + GetExtendedAgentCard
    let rpc_url = format!("{base_url}/a2a");
    let send_req = SendMessageRequest {
        tenant: Some(state.harness_id.clone()),
        message: Message {
            message_id: "msg-rpc-1".to_string(),
            context_id: Some("ctx-alpha".to_string()),
            task_id: None,
            role: Role::User,
            parts: vec![Part::text("Summarize workspace")],
            metadata: None,
            extensions: vec![extensions::GENUI_V1.to_string()],
            reference_task_ids: Vec::new(),
        },
        configuration: None,
        metadata: None,
    };

    let SendMessageResponse::Task(task) = a2a_client
        .send_message_rpc(&rpc_url, &send_req)
        .await
        .unwrap()
    else {
        panic!("expected Task response");
    };
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(task.artifacts.len(), 1);
    assert_eq!(
        task.artifacts[0].parts[0].media_type.as_deref(),
        Some(extensions::MEDIA_TYPE_CARD)
    );

    let fetched = a2a_client.get_task_rpc(&rpc_url, &task.id).await.unwrap();
    assert_eq!(fetched.id, task.id);

    let listed = a2a_client
        .list_tasks_rpc(&rpc_url, Some("ctx-alpha"))
        .await
        .unwrap();
    assert_eq!(listed.total_size, 1);

    let ext_card = a2a_client
        .get_extended_agent_card_rpc(&rpc_url)
        .await
        .unwrap();
    assert!(ext_card.skills.len() >= 3);
    assert!(verify_agent_card_signature(&ext_card, &state.identity.verifying_key()).unwrap());

    // 4. SendStreamingMessage via BOTH JSON-RPC SSE and HTTP+JSON+SSE
    let rpc_events = a2a_client
        .send_streaming_message_rpc(&rpc_url, &send_req)
        .await
        .unwrap();
    assert!(rpc_events.len() >= 3);
    assert!(matches!(rpc_events.first(), Some(StreamResponse::Task(_))));
    assert!(matches!(
        rpc_events.last(),
        Some(StreamResponse::StatusUpdate(u)) if u.status.state == TaskState::Completed
    ));

    let http_events = a2a_client
        .send_streaming_message_http(&base_url, &send_req)
        .await
        .unwrap();
    assert!(http_events.len() >= 3);

    // 5. SubscribeToTask MUST tolerate BOTH GET and POST `/tasks/{id}:subscribe`, and CancelTask works on active tasks!
    let bg_req = SendMessageRequest {
        tenant: None,
        message: Message {
            message_id: "msg-bg-1".to_string(),
            context_id: Some("ctx-sub".to_string()),
            task_id: None,
            role: Role::User,
            parts: vec![Part::text("Run background analysis")],
            metadata: None,
            extensions: Vec::new(),
            reference_task_ids: Vec::new(),
        },
        configuration: Some(SendMessageConfiguration {
            return_immediately: Some(true),
            ..Default::default()
        }),
        metadata: None,
    };
    let SendMessageResponse::Task(active_task) = a2a_client
        .send_message_http(&base_url, &bg_req)
        .await
        .unwrap()
    else {
        panic!("expected working Task");
    };
    assert_eq!(active_task.status.state, TaskState::Working);

    // Cancel task asynchronously after brief delay so BOTH GET and POST :subscribe streams finish cleanly.
    let state_for_cancel = Arc::clone(&state);
    let tid_for_cancel = active_task.id.clone();
    let cancel_url = format!("{base_url}/tasks/{}:cancel", active_task.id);
    let get_sub_url = format!("{base_url}/tasks/{}:subscribe", active_task.id);
    let post_sub_url = format!("{base_url}/tasks/{}:subscribe", active_task.id);

    let get_sub_task = tokio::spawn({
        let c = raw_http.clone();
        async move {
            c.get(get_sub_url)
                .header(A2A_HEADER_VERSION, A2A_WIRE_VERSION)
                .send()
                .await
                .unwrap()
                .status()
        }
    });
    let post_sub_task = tokio::spawn({
        let c = raw_http.clone();
        async move {
            c.post(post_sub_url)
                .header(A2A_HEADER_VERSION, A2A_WIRE_VERSION)
                .send()
                .await
                .unwrap()
                .status()
        }
    });

    tokio::time::sleep(Duration::from_millis(50)).await;
    let cancel_resp = raw_http
        .post(&cancel_url)
        .header(A2A_HEADER_VERSION, A2A_WIRE_VERSION)
        .send()
        .await
        .unwrap();
    assert_eq!(cancel_resp.status(), 200);
    let canceled_task: animus_protocol::Task = cancel_resp.json().await.unwrap();
    assert_eq!(canceled_task.status.state, TaskState::Canceled);

    assert_eq!(get_sub_task.await.unwrap(), 200);
    assert_eq!(post_sub_task.await.unwrap(), 200);

    // Verify GET /.well-known/agent-card.json ETag + If-None-Match -> 304 Not Modified
    let card_resp = raw_http
        .get(format!("{base_url}/.well-known/agent-card.json"))
        .send()
        .await
        .unwrap();
    let etag = card_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let not_mod = raw_http
        .get(format!("{base_url}/.well-known/agent-card.json"))
        .header("if-none-match", etag)
        .send()
        .await
        .unwrap();
    assert_eq!(not_mod.status(), 304);

    // Verify deprecated A2A v0.3 method name is rejected with -32601
    let v03_err: serde_json::Value = raw_http
        .post(&rpc_url)
        .header(A2A_HEADER_VERSION, A2A_WIRE_VERSION)
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": "old-1",
            "method": "message/send",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v03_err["error"]["code"], -32601);

    // Subscribing to a terminal task must return 400 UNSUPPORTED_OPERATION.
    let term_sub = raw_http
        .get(format!("{base_url}/tasks/{tid_for_cancel}:subscribe"))
        .header(A2A_HEADER_VERSION, A2A_WIRE_VERSION)
        .send()
        .await
        .unwrap();
    assert_eq!(term_sub.status(), 400);
    let _ = state_for_cancel;

    // 6. Guarded approval roundtrip over TASK_STATE_INPUT_REQUIRED
    let guarded_req = SendMessageRequest {
        tenant: None,
        message: Message {
            message_id: "msg-guard-1".to_string(),
            context_id: Some("ctx-guard".to_string()),
            task_id: None,
            role: Role::User,
            parts: vec![Part::data(
                serde_json::json!({
                    "requireApproval": true,
                    "action": "evolution.apply_diff",
                    "summary": "Promote skill patch",
                    "diff": "+rule: concise"
                }),
                "application/json",
            )],
            metadata: None,
            extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
            reference_task_ids: Vec::new(),
        },
        configuration: None,
        metadata: None,
    };
    let SendMessageResponse::Task(paused) = a2a_client
        .send_message_rpc(&rpc_url, &guarded_req)
        .await
        .unwrap()
    else {
        panic!("expected INPUT_REQUIRED task");
    };
    assert_eq!(paused.status.state, TaskState::InputRequired);
    let challenge_json = match &paused.status.message.as_ref().unwrap().parts[0].content {
        animus_protocol::PartContent::Data(v) => v.clone(),
        _ => panic!("expected approval challenge data part"),
    };

    // Pin a Hub key and verify resuming via nested `attestation.payload` (omitting top-level diffSha256/nonce)
    let hub_signer = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
    state.relay_status.write().await.hub_pub_key_b64 = Some(hub_signer.public_key_b64url());
    let mut hub_att = HubApprovalAttestation {
        payload: HubApprovalAttestationPayload {
            approval_id: challenge_json["approvalId"].as_str().unwrap().to_string(),
            task_id: paused.id.clone(),
            diff_sha256: challenge_json["diffSha256"].as_str().unwrap().to_string(),
            decision: "approve".to_string(),
            approver_sub: "hub-owner@animus.wiki".to_string(),
            nonce: challenge_json["nonce"].as_str().unwrap().to_string(),
            issued_at: Utc::now().format("%Y-%m-%dT%H:%M:%S.000Z").to_string(),
            expires_at: (Utc::now() + chrono::Duration::seconds(300))
                .format("%Y-%m-%dT%H:%M:%S.000Z")
                .to_string(),
        },
        key_id: hub_signer.key_id().to_string(),
        alg: "EdDSA".to_string(),
        signature: String::new(),
    };
    hub_att.signature = hub_signer.sign_b64url(&hub_att.canonical_signing_bytes());

    let resume_req = SendMessageRequest {
        tenant: None,
        message: Message {
            message_id: "msg-guard-2".to_string(),
            context_id: paused.context_id.clone(),
            task_id: Some(paused.id.clone()),
            role: Role::User,
            parts: vec![Part::data(
                serde_json::json!({
                    "approvalId": challenge_json["approvalId"],
                    "decision": "approve",
                    "attestation": hub_att
                }),
                "application/json",
            )],
            metadata: None,
            extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
            reference_task_ids: Vec::new(),
        },
        configuration: None,
        metadata: None,
    };
    let SendMessageResponse::Task(resumed) = a2a_client
        .send_message_rpc(&rpc_url, &resume_req)
        .await
        .unwrap()
    else {
        panic!("expected resumed completed task");
    };
    assert_eq!(resumed.status.state, TaskState::Completed);

    srv.shutdown().await;
}

#[tokio::test]
async fn cloudflare_outbound_relay_ed25519_handshake_ping_pong_epoch_and_a2a_bridge() {
    // Verify backoff & URL guards first
    assert_eq!(compute_reconnect_backoff_ms(1000, 0, 30_000, 0), 1000);
    assert_eq!(compute_reconnect_backoff_ms(1000, 2, 30_000, 123), 4123);
    assert_eq!(compute_reconnect_backoff_ms(1000, 10, 30_000, 0), 30_000);
    assert!(validate_relay_url("wss://app.animus.wiki/relay/v1/connect").is_ok());
    assert!(validate_relay_url("ws://127.0.0.1:9999/relay/v1/connect").is_ok());
    assert!(validate_relay_url("ws://remote.example.com/relay/v1/connect").is_err());

    let (_dir, state, srv, _base_url) = boot_test_daemon(Channel::Dev, false).await;
    let expected_vk = state.identity.verifying_key();
    let hub_identity = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
    let hub_pub = hub_identity.public_key_b64url();

    let (report_tx, mut report_rx) = mpsc::unbounded_channel::<String>();

    // Start a real loopback Mock Cloudflare Relay Hub WebSocket server!
    let ws_router = Router::new().route(
        "/relay/v1/connect",
        get({
            let report_tx = report_tx.clone();
            let hub_pub = hub_pub.clone();
            move |ws: WebSocketUpgrade| {
                let report_tx = report_tx.clone();
                let hub_pub = hub_pub.clone();
                async move {
                    ws.on_upgrade(move |socket| {
                        mock_cloudflare_hub_session(socket, expected_vk, hub_pub, report_tx)
                    })
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub_addr = listener.local_addr().unwrap();
    let hub_task = tokio::spawn(async move {
        axum::serve(listener, ws_router).await.unwrap();
    });

    let relay_cfg = RelayConnectorConfig {
        relay_url: format!("ws://{hub_addr}/relay/v1/connect"),
        harness_id: state.harness_id.clone(),
        cf_access_client_id: None,
        cf_access_client_secret: None,
        handshake_timeout_ms: 5_000,
        initial_backoff_ms: 50,
        max_backoff_ms: 500,
        heartbeat_override_ms: Some(40),
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let connector = RelayConnector::new(Arc::clone(&state), relay_cfg);
    let conn_task = tokio::spawn(async move {
        connector.run_until_shutdown(shutdown_rx).await;
    });

    // Collect milestones reported by the Mock Cloudflare Hub
    let mut seen = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_secs(5));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            Some(tag) = report_rx.recv() => {
                seen.push(tag);
                if seen.iter().any(|s| s == "superseded_closed") {
                    break;
                }
            }
        }
    }

    assert!(
        seen.contains(&"auth_verified".to_string()),
        "seen: {seen:?}"
    );
    assert!(seen.contains(&"ping_pong_ok".to_string()), "seen: {seen:?}");
    assert!(
        seen.contains(&"a2a_stream_ok".to_string()),
        "seen: {seen:?}"
    );
    assert!(
        seen.contains(&"superseded_closed".to_string()),
        "seen: {seen:?}"
    );
    assert_eq!(state.relay_status.read().await.active_epoch, 7);

    let _ = shutdown_tx.send(true);
    let _ = conn_task.await;
    hub_task.abort();
    srv.shutdown().await;
}

async fn mock_cloudflare_hub_session(
    socket: WebSocket,
    expected_vk: ed25519_dalek::VerifyingKey,
    hub_pub: String,
    report_tx: mpsc::UnboundedSender<String>,
) {
    let (mut tx, mut rx) = socket.split();

    // 1. Send auth.challenge
    let nonce = "hub-test-nonce-1234567890";
    let hub_origin = "https://app.animus.wiki";
    let challenge = RelayEnvelope::v1(RelayFrame::AuthChallenge {
        nonce: nonce.to_string(),
        ts: Utc::now().timestamp_millis(),
        hub_origin: hub_origin.to_string(),
    });
    tx.send(AxumWsMessage::Text(
        serde_json::to_string(&challenge).unwrap().into(),
    ))
    .await
    .unwrap();

    // 2. Receive auth.verify & cryptographically verify Ed25519 challenge + JWS AgentCard!
    let verify_txt = match rx.next().await.unwrap().unwrap() {
        AxumWsMessage::Text(t) => t.to_string(),
        other => panic!("expected text auth.verify, got {other:?}"),
    };
    let verify_env: RelayEnvelope = serde_json::from_str(&verify_txt).unwrap();
    match verify_env.frame {
        RelayFrame::AuthVerify {
            harness_id,
            channel,
            ts,
            sig,
            agent_card,
            ..
        } => {
            assert!(
                verify_relay_challenge_signature(
                    &expected_vk,
                    hub_origin,
                    &harness_id,
                    channel,
                    nonce,
                    ts,
                    &sig,
                )
                .unwrap(),
                "Ed25519 relay challenge signature must verify"
            );
            assert!(
                verify_agent_card_signature(&agent_card, &expected_vk).unwrap(),
                "AgentCard JWS signature must verify"
            );
            // Relay AgentCard JSONRPC interface URL must NOT duplicate `/a2a`!
            let expected_relay_iface = format!("{hub_origin}/a2a/{harness_id}");
            assert_eq!(agent_card.supported_interfaces[0].url, expected_relay_iface);
            assert_eq!(agent_card.supported_interfaces[1].url, expected_relay_iface);
            let _ = report_tx.send("auth_verified".to_string());
        }
        other => panic!("expected AuthVerify, got {other:?}"),
    }

    // 3. Send auth.ok with epoch=7 & pinned hub public key
    let auth_ok = RelayEnvelope::v1(RelayFrame::AuthOk {
        epoch: 7,
        hub_key_id: "hub-key-1".to_string(),
        hub_pub_key_b64: hub_pub,
        server_time: Utc::now().timestamp_millis(),
        heartbeat_ms: 40,
    });
    tx.send(AxumWsMessage::Text(
        serde_json::to_string(&auth_ok).unwrap().into(),
    ))
    .await
    .unwrap();

    // 4. Send a streaming A2A v1.0.1 request down the outbound tunnel
    let a2a_req = RelayEnvelope::v1(RelayFrame::A2aRequest {
        stream_id: "relay-stream-1".to_string(),
        traceparent: None,
        caller: RelayCaller {
            kind: "console_ws".to_string(),
            id: "owner".to_string(),
            scopes: vec!["a2a:invoke".to_string()],
            auth_iat: Some(Utc::now().timestamp()),
        },
        a2a_version: A2A_WIRE_VERSION.to_string(),
        a2a_extensions: vec![extensions::GENUI_V1.to_string()],
        method: methods::SEND_STREAMING_MESSAGE.to_string(),
        params: serde_json::json!({
            "message": {
                "messageId": "m-relay-1",
                "role": "ROLE_USER",
                "parts": [{ "text": "Hello over Cloudflare relay", "mediaType": "text/plain" }]
            }
        }),
        streaming: true,
    });
    tx.send(AxumWsMessage::Text(
        serde_json::to_string(&a2a_req).unwrap().into(),
    ))
    .await
    .unwrap();

    let mut saw_ping = false;
    let mut stream_events = 0u64;
    let mut saw_stream_end = false;

    while let Some(Ok(msg)) = rx.next().await {
        if let AxumWsMessage::Text(txt) = msg {
            if txt.as_str() == "ping" {
                saw_ping = true;
                let _ = tx.send(AxumWsMessage::Text("pong".into())).await;
                let _ = report_tx.send("ping_pong_ok".to_string());
            } else if let Ok(env) = serde_json::from_str::<RelayEnvelope>(&txt) {
                match env.frame {
                    RelayFrame::A2aStreamEvent { seq, .. } => {
                        stream_events += 1;
                        assert_eq!(seq, stream_events);
                    }
                    RelayFrame::A2aStreamEnd {
                        final_seq, error, ..
                    } => {
                        assert!(error.is_none());
                        assert_eq!(final_seq, stream_events);
                        assert!(final_seq >= 3);
                        saw_stream_end = true;
                        let _ = report_tx.send("a2a_stream_ok".to_string());
                    }
                    _ => {}
                }
            }
        }
        if saw_ping && saw_stream_end {
            // Exercise Epoch Fencing close code 4001!
            let _ = tx
                .send(AxumWsMessage::Close(Some(CloseFrame {
                    code: 4001,
                    reason: "superseded_by_new_connection".into(),
                })))
                .await;
            let _ = report_tx.send("superseded_closed".to_string());
            break;
        }
    }
}

#[tokio::test]
async fn live_sse_events_stream_delivers_session_and_genui_events() {
    let (_dir, _state, srv, base_url) = boot_test_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::new();

    let mut sse_resp = http
        .get(format!("{base_url}/api/v1/events"))
        .header("accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);

    // Trigger SessionStarted + SessionRollover events
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({ "genuiMode": "strict_genui" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = created["session_id"].as_str().unwrap();

    let _ = http
        .post(format!("{base_url}/api/v1/sessions/{sid}/rollover"))
        .json(&serde_json::json!({ "handoffSummary": "SSE handoff test" }))
        .send()
        .await
        .unwrap();

    let mut collected = String::new();
    let deadline = tokio::time::sleep(Duration::from_secs(3));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            chunk = sse_resp.chunk() => {
                if let Ok(Some(bytes)) = chunk {
                    collected.push_str(&String::from_utf8_lossy(&bytes));
                    if collected.contains("session_started") && collected.contains("session_rollover") {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
    }

    assert!(
        collected.contains("session_started"),
        "SSE output: {collected}"
    );
    assert!(
        collected.contains("session_rollover"),
        "SSE output: {collected}"
    );

    drop(sse_resp);
    srv.shutdown().await;
}

#[tokio::test]
async fn p0_regression_multibyte_utf8_diff_verify_before_consume_nonce_and_fail_closed_hub_key() {
    let (_dir, state, srv, base_url) = boot_test_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::new();

    // 1. Multibyte CJK + emoji diff straddling byte 2048 MUST NOT panic!
    let multibyte_diff = format!("{}中文边界🚀end", "x".repeat(2047));
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/approvals"))
        .json(&serde_json::json!({
            "taskId": "task-utf8",
            "lane": "guarded",
            "action": "evolution.apply_diff",
            "summary": "Multibyte diff preview test",
            "diff": multibyte_diff
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let approval_id = created["challenge"]["approvalId"].as_str().unwrap();
    let diff_sha = created["challenge"]["diffSha256"].as_str().unwrap();
    let nonce = created["challenge"]["nonce"].as_str().unwrap();
    let preview = created["challenge"]["diffPreview"].as_str().unwrap();
    assert!(preview.ends_with("..."));
    assert_eq!(diff_sha, sha256_hex(multibyte_diff.as_bytes()));

    let issued = Utc::now().format("%Y-%m-%dT%H:%M:%S.000Z").to_string();
    let expires = (Utc::now() + chrono::Duration::seconds(300))
        .format("%Y-%m-%dT%H:%M:%S.000Z")
        .to_string();
    let payload = HubApprovalAttestationPayload {
        approval_id: approval_id.to_string(),
        task_id: "task-utf8".to_string(),
        diff_sha256: diff_sha.to_string(),
        decision: "approve".to_string(),
        approver_sub: "owner@animus.wiki".to_string(),
        nonce: nonce.to_string(),
        issued_at: issued,
        expires_at: expires,
    };

    let real_hub = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
    let attacker_hub = DeviceIdentity::ephemeral(Channel::Dev).unwrap();

    // 2. Fail-closed when hub_pub_key_b64 is None: attestation MUST be rejected (403)
    //    AND must NOT consume the nonce!
    let mut forged = HubApprovalAttestation {
        payload: payload.clone(),
        key_id: attacker_hub.key_id().to_string(),
        alg: "EdDSA".to_string(),
        signature: String::new(),
    };
    forged.signature = attacker_hub.sign_b64url(&forged.canonical_signing_bytes());

    let no_key_resp = http
        .post(format!("{base_url}/api/v1/approvals/{approval_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": diff_sha,
            "nonce": nonce,
            "attestation": forged
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        no_key_resp.status(),
        403,
        "attested decision must fail-closed when hub_pub_key_b64 is None"
    );

    // 3. Pin real Hub key; forged signature MUST be rejected (403) AND MUST NOT burn the nonce!
    state.relay_status.write().await.hub_pub_key_b64 = Some(real_hub.public_key_b64url());
    let bad_sig_resp = http
        .post(format!("{base_url}/api/v1/approvals/{approval_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": diff_sha,
            "nonce": nonce,
            "attestation": forged
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        bad_sig_resp.status(),
        403,
        "forged attestation signature must be rejected"
    );

    // 4. Legitimate operator presenting valid Hub signature afterwards MUST SUCCEED (200 OK),
    //    proving the forged attempt did NOT consume the valid nonce!
    let mut valid_att = HubApprovalAttestation {
        payload,
        key_id: real_hub.key_id().to_string(),
        alg: "EdDSA".to_string(),
        signature: String::new(),
    };
    valid_att.signature = real_hub.sign_b64url(&valid_att.canonical_signing_bytes());

    let ok_resp = http
        .post(format!("{base_url}/api/v1/approvals/{approval_id}/decide"))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": diff_sha,
            "nonce": nonce,
            "attestation": valid_att
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        ok_resp.status(),
        200,
        "legitimate approval must succeed after prior forged attempt"
    );

    // 5. Verify ArtifactStore files are persisted with strict 0600 permissions.
    let art_ref = state
        .artifacts
        .put_html("<p>secure</p>", "perm check")
        .unwrap();
    let html_mode = std::fs::metadata(
        state
            .artifacts
            .root_dir()
            .join(format!("{}.html", art_ref.ui_artifact_id)),
    )
    .unwrap()
    .permissions()
    .mode()
        & 0o777;
    assert_eq!(html_mode, 0o600);

    srv.shutdown().await;
}

#[tokio::test]
async fn p0_regression_a2a_client_enforces_explicit_timeout_against_stalled_peer() {
    // Bind a TCP listener that accepts connections and intentionally never replies.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stall_task = tokio::spawn(async move {
        if let Ok((_sock, _)) = listener.accept().await {
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });

    let client = A2aClient::with_timeout(Duration::from_millis(150)).unwrap();
    let started = std::time::Instant::now();
    let res = client.fetch_agent_card(&format!("http://{addr}")).await;
    assert!(res.is_err(), "stalled peer must time out rather than hang");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "A2aClient timeout took too long: {:?}",
        started.elapsed()
    );
    stall_task.abort();
}

#[tokio::test]
async fn core_runtime_rollover_persists_working_context_and_append_only_journal() {
    let (dir, state, srv, base_url) = boot_test_daemon(Channel::Dev, false).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Create an isolated workspace strictly outside the daemon profile directory.
    let ws_dir = tempfile::Builder::new()
        .prefix("aw-ws-")
        .tempdir_in("/tmp")
        .unwrap();

    // 1. Create a session bound to ws_dir and run a prompt turn.
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({
            "sessionId": "sess-persist-1",
            "cwd": ws_dir.path().to_str().unwrap()
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created["session_id"], "sess-persist-1");

    let prompt_resp = http
        .post(format!("{base_url}/api/v1/sessions/sess-persist-1/prompt"))
        .json(&serde_json::json!({ "prompt": "Capture architecture invariants" }))
        .send()
        .await
        .unwrap();
    assert_eq!(prompt_resp.status(), 200);

    // Journal must already contain the human + agent entries before rollover.
    let pre_journal = state
        .trace_store
        .journal_for("sess-persist-1")
        .unwrap()
        .read_all()
        .unwrap();
    assert_eq!(pre_journal.len(), 2);

    // 2. Rollover via HTTP API: must persist `.animus/working_context.md` AND append Rollover
    //    entry to `journal.jsonl` without pruning prior entries!
    let rollover_resp: serde_json::Value = http
        .post(format!(
            "{base_url}/api/v1/sessions/sess-persist-1/rollover"
        ))
        .json(&serde_json::json!({
            "handoffSummary": "Carry forward verified CoreRuntime invariants"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let new_sid = rollover_resp["newSessionId"].as_str().unwrap().to_string();
    assert_ne!(new_sid, "sess-persist-1");

    let wc_path = WorkingContext::file_path(ws_dir.path());
    assert!(wc_path.exists(), "working_context.md must be persisted");
    let wc_raw = std::fs::read_to_string(&wc_path).unwrap();
    assert!(wc_raw.contains("Carry forward verified CoreRuntime invariants"));
    assert!(wc_raw.contains(&new_sid));

    let post_journal = state
        .trace_store
        .journal_for("sess-persist-1")
        .unwrap()
        .read_all()
        .unwrap();
    assert_eq!(
        post_journal.len(),
        3,
        "journal.jsonl must be strictly append-only across rollover"
    );
    assert_eq!(post_journal[2].kind, JournalEntryKind::Rollover);

    // 3. Rollover via Control Plane MCP `animus_control` must also persist through CoreRuntime.
    let mcp_rollover: serde_json::Value = http
        .post(format!("{base_url}/mcp"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "tools/call",
            "params": {
                "name": "animus_control",
                "arguments": {
                    "action": "context_rollover",
                    "session_id": new_sid,
                    "handoff_summary": "MCP-triggered handoff persisted cleanly"
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let structured = &mcp_rollover["result"]["structuredContent"];
    assert_eq!(structured["status"], "rolled_over");
    assert_eq!(
        structured["working_context_path"].as_str().unwrap(),
        wc_path.to_str().unwrap()
    );
    let wc_after_mcp = std::fs::read_to_string(&wc_path).unwrap();
    assert!(wc_after_mcp.contains("MCP-triggered handoff persisted cleanly"));

    srv.shutdown().await;
    drop(dir);
}

#[tokio::test]
async fn core_runtime_unifies_evolution_approvals_atomic_rollback_and_real_revert_rate() {
    let tmp = tempfile::Builder::new()
        .prefix("aw-evo-")
        .tempdir_in("/tmp")
        .unwrap();
    let home = tmp.path();
    let spec = Channel::Dev.spec(home);
    init_profile(&spec, false).unwrap();

    let runtime = CoreRuntime::load_out_of_repo(
        home,
        &ProfileResolveOptions {
            channel_override: Some(Channel::Dev),
            profile_dir_override: None,
            repo_root_guard: None,
        },
    )
    .unwrap();
    let state = DaemonState::from_runtime(runtime, None, Some("127.0.0.1:0".to_string())).unwrap();
    let srv = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
        .await
        .unwrap();
    let base_url = format!("http://{}", srv.http_addr);
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Fail-closed ops.rollback when neither CAS parent nor config backup exists (409 Conflict).
    let empty_rb = http
        .post(format!("{base_url}/api/v1/ops/action"))
        .json(&serde_json::json!({ "op": "ops.rollback" }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        empty_rb.status(),
        409,
        "ops.rollback must fail closed when no gene parent or config backup exists"
    );

    // 2. Seed two CAS gene commits (v1 -> v2) and a config backup before mutating config.toml.
    let policy = GeneCommitPolicy::default();
    let m1 = state
        .gene_store
        .commit_tree(
            vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "v1 role")],
            "seed v1",
            &policy,
        )
        .unwrap();
    let m2 = state
        .gene_store
        .commit_tree(
            vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "v2 role")],
            "candidate v2",
            &policy,
        )
        .unwrap();
    let _backup = backup_config(&state.spec, "pre-mut").unwrap();
    let raw_cfg = std::fs::read_to_string(&state.spec.config_file).unwrap();
    write_private_file(
        &state.spec.config_file,
        &raw_cfg.replace("log_level = \"info\"", "log_level = \"debug\""),
    )
    .unwrap();
    assert_eq!(
        load_profile(&state.spec).unwrap().config.daemon.log_level,
        "debug"
    );

    // 3. Create an Attributed proposal + a Confounded proposal in CoreRuntime's EvolutionEngine.
    let attributed_diff = "+rule: verify before consume";
    let prop_ok = state
        .evolution
        .propose_change(ProposalDraft {
            component: GeneComponent::C8,
            title: "Attributed hook improvement".to_string(),
            rationale: "Reproducible gain".to_string(),
            target_path: "c8/stop.toml".to_string(),
            unified_diff: attributed_diff.to_string(),
            quantified_goal: "0 missed cards".to_string(),
            parent_cas_hash: m1.tree_hash.clone(),
            candidate_cas_hash: Some(m2.tree_hash.clone()),
            replay: ShadowReplayComparison {
                baseline_pass_rate: 0.75,
                candidate_pass_rate: 0.95,
                sample_count: 10,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            requested_lane: None,
            kill_date_days: Some(14),
        })
        .unwrap();

    let confounded_diff = "+rule: noisy tweak";
    let prop_bad = state
        .evolution
        .propose_change(ProposalDraft {
            component: GeneComponent::C8,
            title: "Confounded change".to_string(),
            rationale: "Noisy run".to_string(),
            target_path: "c8/noisy.toml".to_string(),
            unified_diff: confounded_diff.to_string(),
            quantified_goal: "none".to_string(),
            parent_cas_hash: m1.tree_hash.clone(),
            candidate_cas_hash: None,
            replay: ShadowReplayComparison {
                baseline_pass_rate: 0.80,
                candidate_pass_rate: 0.90,
                sample_count: 5,
                external_confounders_detected: true,
                effect_reproducible: true,
            },
            requested_lane: None,
            kill_date_days: Some(14),
        })
        .unwrap();

    // Approve attributed proposal via daemon HTTP approval API -> persists Approved in EvolutionEngine.
    let apr_ok: serde_json::Value = http
        .post(format!("{base_url}/api/v1/approvals"))
        .json(&serde_json::json!({
            "taskId": prop_ok.proposal.proposal_id,
            "lane": "guarded",
            "action": "evolution.apply_diff",
            "summary": "Approve attributed proposal",
            "diff": attributed_diff
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let decide_ok = http
        .post(format!(
            "{base_url}/api/v1/approvals/{}/decide",
            apr_ok["challenge"]["approvalId"].as_str().unwrap()
        ))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": apr_ok["challenge"]["diffSha256"],
            "nonce": apr_ok["challenge"]["nonce"],
            "approver": "operator-e2e"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(decide_ok.status(), 200);
    assert_eq!(
        state
            .evolution
            .get_proposal(&prop_ok.proposal.proposal_id)
            .unwrap()
            .status,
        ProposalStatus::Approved
    );

    // Approving a confounded proposal via daemon MUST fail (409 Conflict) and remain Pending!
    let apr_bad: serde_json::Value = http
        .post(format!("{base_url}/api/v1/approvals"))
        .json(&serde_json::json!({
            "taskId": prop_bad.proposal.proposal_id,
            "lane": "guarded",
            "action": "evolution.apply_diff",
            "summary": "Attempt confounded approval",
            "diff": confounded_diff
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let decide_bad = http
        .post(format!(
            "{base_url}/api/v1/approvals/{}/decide",
            apr_bad["challenge"]["approvalId"].as_str().unwrap()
        ))
        .json(&serde_json::json!({
            "decision": "approve",
            "diffSha256": apr_bad["challenge"]["diffSha256"],
            "nonce": apr_bad["challenge"]["nonce"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(decide_bad.status(), 409);
    assert_eq!(
        state
            .evolution
            .get_proposal(&prop_bad.proposal.proposal_id)
            .unwrap()
            .status,
        ProposalStatus::Pending
    );

    // 4. Record 1 non-reverted applied outcome, then execute real `ops.rollback` ->
    //    restores CAS HEAD (m2 -> m1), restores config.toml (`log_level = "info"`),
    //    AND feeds real non-zero `revert_rate` (1 reverted / 2 total = 0.5)!
    state
        .evolution
        .record_applied_outcome(
            &prop_ok.proposal.proposal_id,
            GeneComponent::C8,
            false,
            Some("clean rollout".to_string()),
        )
        .unwrap();
    assert!((state.current_revert_rate() - 0.0).abs() < f64::EPSILON);

    let rb_resp = http
        .post(format!("{base_url}/api/v1/ops/action"))
        .json(&serde_json::json!({ "op": "ops.rollback" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rb_resp.status(), 200);
    assert_eq!(
        state.gene_store.head().unwrap().unwrap().tree_hash,
        m1.tree_hash,
        "ops.rollback must genuinely restore CAS GeneStore HEAD"
    );
    assert_eq!(
        load_profile(&state.spec).unwrap().config.daemon.log_level,
        "info",
        "ops.rollback must genuinely restore config.toml from backup"
    );
    assert!(
        (state.current_revert_rate() - 0.5).abs() < 1e-9,
        "expected real revert_rate=0.5 after 1 clean + 1 rolled-back outcome, got {}",
        state.current_revert_rate()
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn core_runtime_enforces_startup_guards_custom_bind_addr_and_bounded_memory_caps() {
    let tmp = tempfile::Builder::new()
        .prefix("aw-cap-")
        .tempdir_in("/tmp")
        .unwrap();
    let home = tmp.path();

    // 1. Startup rejects repo-local profile directory.
    let fake_repo = home.join("my-repo");
    std::fs::create_dir_all(fake_repo.join(".git")).unwrap();
    let in_repo = CoreRuntime::load_with_config_path(
        home,
        &ProfileResolveOptions {
            channel_override: Some(Channel::Dev),
            profile_dir_override: Some(fake_repo.join("profile")),
            repo_root_guard: None,
        },
        None,
    );
    assert!(
        in_repo.is_err(),
        "daemon startup must reject repo-local profile dir"
    );

    // 2. Startup rejects channel.mode mismatch in config.toml.
    let dev_spec = Channel::Dev.spec(home);
    init_profile(&dev_spec, false).unwrap();
    let bad_cfg = std::fs::read_to_string(&dev_spec.config_file)
        .unwrap()
        .replace("mode = \"dev\"", "mode = \"stable\"");
    write_private_file(&dev_spec.config_file, &bad_cfg).unwrap();
    let mismatched = CoreRuntime::load_with_config_path(
        home,
        &ProfileResolveOptions {
            channel_override: Some(Channel::Dev),
            profile_dir_override: None,
            repo_root_guard: None,
        },
        None,
    );
    assert!(
        mismatched.is_err(),
        "daemon startup must reject config.toml with mismatched channel.mode"
    );

    // 3. Startup respects custom `config.daemon.bind_addr` in DaemonState, /health, and /ops/status.
    let custom_cfg = bad_cfg
        .replace("mode = \"stable\"", "mode = \"dev\"")
        .replace("127.0.0.1:17421", "127.0.0.1:18421");
    write_private_file(&dev_spec.config_file, &custom_cfg).unwrap();
    let runtime = CoreRuntime::load_with_config_path(
        home,
        &ProfileResolveOptions {
            channel_override: Some(Channel::Dev),
            profile_dir_override: None,
            repo_root_guard: None,
        },
        None,
    )
    .unwrap();
    let state = DaemonState::from_runtime(runtime, None, None).unwrap();
    assert_eq!(state.bind_addr, "127.0.0.1:18421");

    let srv = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
        .await
        .unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let health: serde_json::Value = http
        .get(format!("http://{}/api/v1/health", srv.http_addr))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["bindAddr"], "127.0.0.1:18421");

    // 4. Verify bounded in-memory caches prevent unbounded growth.
    for i in 0..(MAX_IN_MEMORY_SESSIONS + 15) {
        state
            .create_session(Some(format!("s-{i}")), None, None, None, None)
            .await;
    }
    assert_eq!(state.sessions.read().await.len(), MAX_IN_MEMORY_SESSIONS);

    for i in 0..(MAX_OPS_AUDIT_ENTRIES + 20) {
        state
            .record_ops_audit(OpsAuditEntry {
                timestamp: Utc::now(),
                channel: Channel::Dev,
                op: "ops.status".to_string(),
                accepted: true,
                detail: format!("entry-{i}"),
            })
            .await;
    }
    assert_eq!(state.ops_audit.read().await.len(), MAX_OPS_AUDIT_ENTRIES);

    for i in 0..(MAX_MCP_SESSIONS + 10) {
        state.register_mcp_session(format!("mcp-{i}")).await;
    }
    assert_eq!(state.mcp_sessions.read().await.len(), MAX_MCP_SESSIONS);

    let mut nonces = BoundedNonceSet::new(MAX_CONSUMED_NONCES);
    for i in 0..(MAX_CONSUMED_NONCES + 25) {
        assert!(nonces.insert(format!("n-{i}")));
    }
    assert_eq!(nonces.len(), MAX_CONSUMED_NONCES);
    assert!(!nonces.contains("n-0"), "oldest nonce should be evicted");
    assert!(
        nonces.contains(&format!("n-{}", MAX_CONSUMED_NONCES + 24)),
        "newest nonce must remain tracked"
    );

    srv.shutdown().await;
}
