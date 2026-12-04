//! End-to-end integration tests for Phase B.1:
//! - Dual-channel isolated `GET /api/v1/preferences` & `PATCH /api/v1/preferences`
//!   (`0600` persistence, RFC 9457 Problem Details, W3C `traceparent`, `security_mw` guards)
//! - Structured semantic streaming (`thinking_delta`, `thinking_summary`, `tool_activity_group`)
//!   emitted over `/api/v1/events` SSE alongside legacy turn stream events.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{AcpProcessConfig, AcpWarmPool, MockTransportFactory};
use animus_daemon::preferences::preferences_path;
use animus_daemon::{start_dual_server, DaemonState, RunningDaemonServer};
use animus_protocol::{
    Channel, ChannelSpec, DaemonStreamEvent, ProfileConfig, ThinkingDisplayMode, ToolActivityStep,
    UiLanguage, UiPreferences, UiThemeMode,
};
use futures_util::StreamExt;

async fn boot_daemon(
    channel: Channel,
    with_mock_acp: bool,
) -> (
    tempfile::TempDir,
    Arc<DaemonState>,
    RunningDaemonServer,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("ad-v03-ui-")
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
async fn preferences_api_enforces_dual_channel_isolation_0600_and_security_mw() {
    let (_dir_dev, state_dev, srv_dev, url_dev) = boot_daemon(Channel::Dev, false).await;
    let (_dir_stable, state_stable, srv_stable, url_stable) =
        boot_daemon(Channel::Stable, false).await;

    let http = reqwest::Client::new();
    let trace_in = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

    // 1. Absent preferences.json returns defaults + echoes W3C traceparent.
    let get_dev_resp = http
        .get(format!("{url_dev}/api/v1/preferences"))
        .header("traceparent", trace_in)
        .send()
        .await
        .unwrap();
    assert_eq!(get_dev_resp.status(), 200);
    assert_eq!(
        get_dev_resp
            .headers()
            .get("traceparent")
            .and_then(|v| v.to_str().ok()),
        Some(trace_in)
    );
    let dev_defaults: UiPreferences = get_dev_resp.json().await.unwrap();
    assert_eq!(dev_defaults, UiPreferences::default());
    assert!(dev_defaults.inspector_visible);
    assert!(!preferences_path(&state_dev.spec.profile_dir).exists());

    // 2. PATCH dev preferences persists atomically with 0600 without affecting stable channel.
    let patch_resp = http
        .patch(format!("{url_dev}/api/v1/preferences"))
        .header("traceparent", trace_in)
        .json(&serde_json::json!({
            "language": "zh-CN",
            "theme": "dark",
            "inspectorVisible": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), 200);
    assert_eq!(
        patch_resp
            .headers()
            .get("traceparent")
            .and_then(|v| v.to_str().ok()),
        Some(trace_in)
    );
    let dev_patched: UiPreferences = patch_resp.json().await.unwrap();
    assert_eq!(dev_patched.language, UiLanguage::ZhCn);
    assert_eq!(
        dev_patched.thinking_display,
        ThinkingDisplayMode::AutoCollapse
    );
    assert_eq!(dev_patched.theme, UiThemeMode::Dark);
    assert!(!dev_patched.inspector_visible);
    assert!(dev_patched.updated_at.is_some());

    let dev_prefs_file = preferences_path(&state_dev.spec.profile_dir);
    assert!(dev_prefs_file.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&dev_prefs_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "dev preferences.json must be strictly 0600");
    }

    // 3. Stable channel remains completely untouched (dual-channel physical isolation).
    let stable_prefs: UiPreferences = http
        .get(format!("{url_stable}/api/v1/preferences"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stable_prefs, UiPreferences::default());
    assert!(!preferences_path(&state_stable.spec.profile_dir).exists());

    // 4. Subsequent partial PATCH on dev preserves untouched fields.
    let dev_second: UiPreferences = http
        .patch(format!("{url_dev}/api/v1/preferences"))
        .json(&serde_json::json!({ "thinkingDisplay": "always_expand" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dev_second.language, UiLanguage::ZhCn);
    assert_eq!(
        dev_second.thinking_display,
        ThinkingDisplayMode::AlwaysExpand
    );
    assert_eq!(dev_second.theme, UiThemeMode::Dark);
    assert!(!dev_second.inspector_visible);

    // 5. Invalid enum value returns RFC 9457 Problem Details (400 Bad Request).
    let bad_resp = http
        .patch(format!("{url_dev}/api/v1/preferences"))
        .header("traceparent", trace_in)
        .json(&serde_json::json!({ "language": "invalid-locale" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), 400);
    assert_eq!(
        bad_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );
    assert_eq!(
        bad_resp
            .headers()
            .get("traceparent")
            .and_then(|v| v.to_str().ok()),
        Some(trace_in)
    );
    let problem: serde_json::Value = bad_resp.json().await.unwrap();
    assert_eq!(problem["status"], 400);
    assert_eq!(problem["error"]["code"], "bad_request");

    // 6. security_mw blocks cross-origin CSRF and DNS-rebinding on /api/v1/preferences.
    let csrf_resp = http
        .patch(format!("{url_dev}/api/v1/preferences"))
        .header("origin", "https://example.com")
        .json(&serde_json::json!({ "theme": "light" }))
        .send()
        .await
        .unwrap();
    assert_eq!(csrf_resp.status(), 403);
    assert_eq!(
        csrf_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );

    let rebind_resp = http
        .get(format!("{url_dev}/api/v1/preferences"))
        .header("host", "evil.example.com:17421")
        .send()
        .await
        .unwrap();
    assert_eq!(rebind_resp.status(), 403);

    // 7. Per-boot Bearer auth enforcement when ANIMUS_LOCAL_AUTH_REQUIRED is active.
    state_dev.set_local_auth_required(true);
    let unauth = http
        .get(format!("{url_dev}/api/v1/preferences"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    let authed = http
        .get(format!("{url_dev}/api/v1/preferences"))
        .header(
            "authorization",
            format!("Bearer {}", state_dev.local_auth_token),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(authed.status(), 200);

    srv_dev.shutdown().await;
    srv_stable.shutdown().await;
}

#[tokio::test]
async fn structured_thinking_and_tool_activity_events_stream_over_sse() {
    let (_dir, state, srv, base_url) = boot_daemon(Channel::Dev, true).await;
    let http = reqwest::Client::new();

    // 1. Subscribe directly to broadcast and open a live HTTP SSE client on /api/v1/events.
    let mut rx = state.event_tx.subscribe();
    let sse_resp = http
        .get(format!("{base_url}/api/v1/events"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let mut sse_stream = sse_resp.bytes_stream();

    // 2. Create session and run a prompt against MockTransportFactory (emits thought + tool_call + text).
    let created: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions"))
        .json(&serde_json::json!({ "sessionId": "sess-stream-e2e" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created["session_id"], "sess-stream-e2e");

    let prompt_resp: serde_json::Value = http
        .post(format!("{base_url}/api/v1/sessions/sess-stream-e2e/prompt"))
        .json(&serde_json::json!({ "prompt": "Audit streaming events" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prompt_resp["stopReason"], "end_turn");

    // 3. Also exercise direct structured emission helpers on DaemonState.
    state.emit_thinking_delta(
        "sess-stream-e2e",
        "sess-stream-e2e:turn-manual",
        Some("Verifying preferences".to_string()),
        "Checking isolated profile file.",
        42,
    );
    state.emit_thinking_summary(
        "sess-stream-e2e",
        "sess-stream-e2e:turn-manual",
        "Verified isolated profile file.",
        84,
        31,
    );
    state.emit_tool_activity_group(
        "sess-stream-e2e",
        "sess-stream-e2e:turn-manual",
        "grp-manual",
        "completed",
        "Ran 1 check",
        1,
        1,
        120,
        vec![ToolActivityStep {
            step_id: "step-manual-1".to_string(),
            category: "test".to_string(),
            title: "Run arch-check".to_string(),
            target: Some("scripts/arch-check.sh".to_string()),
            status: "completed".to_string(),
            exit_code: Some(0),
            diff_summary: None,
            duration_ms: 120,
        }],
    );

    // 4. Verify structured events received on internal broadcast.
    let mut broadcast_events = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        broadcast_events.push(ev);
    }
    assert!(broadcast_events.iter().any(|ev| matches!(
        ev,
        DaemonStreamEvent::ThinkingDelta { session_id, turn_id, .. }
            if session_id == "sess-stream-e2e" && turn_id == "sess-stream-e2e:turn-1"
    )));
    assert!(broadcast_events.iter().any(|ev| matches!(
        ev,
        DaemonStreamEvent::ThinkingSummary { session_id, turn_id, .. }
            if session_id == "sess-stream-e2e" && turn_id == "sess-stream-e2e:turn-1"
    )));
    assert!(broadcast_events.iter().any(|ev| matches!(
        ev,
        DaemonStreamEvent::ToolActivityGroup {
            session_id,
            turn_id,
            status,
            completed_count,
            total_count,
            steps,
            ..
        } if session_id == "sess-stream-e2e"
            && turn_id == "sess-stream-e2e:turn-1"
            && status == "completed"
            && *completed_count >= 1
            && *total_count >= 1
            && !steps.is_empty()
    )));
    assert!(broadcast_events.iter().any(|ev| matches!(
        ev,
        DaemonStreamEvent::ToolCallStarted { session_id, .. } if session_id == "sess-stream-e2e"
    )));
    assert!(broadcast_events.iter().any(|ev| matches!(
        ev,
        DaemonStreamEvent::TextDelta { session_id, .. } if session_id == "sess-stream-e2e"
    )));

    // 5. Verify live HTTP SSE stream actually delivered JSON frames for the 3 new event variants.
    let mut sse_buf = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if sse_buf.contains("\"event\":\"thinking_delta\"")
            && sse_buf.contains("\"event\":\"thinking_summary\"")
            && sse_buf.contains("\"event\":\"tool_activity_group\"")
            && sse_buf.contains("\"group_id\":\"grp-manual\"")
        {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(500), sse_stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                sse_buf.push_str(&String::from_utf8_lossy(&chunk));
            }
            _ => break,
        }
    }
    assert!(
        sse_buf.contains("\"event\":\"thinking_delta\""),
        "SSE stream missing thinking_delta: {sse_buf}"
    );
    assert!(
        sse_buf.contains("\"event\":\"thinking_summary\""),
        "SSE stream missing thinking_summary: {sse_buf}"
    );
    assert!(
        sse_buf.contains("\"event\":\"tool_activity_group\""),
        "SSE stream missing tool_activity_group: {sse_buf}"
    );
    assert!(
        sse_buf.contains("\"step_id\":\"step-manual-1\""),
        "SSE stream missing structured ToolActivityStep payload: {sse_buf}"
    );

    srv.shutdown().await;
}
