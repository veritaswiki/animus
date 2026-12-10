#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use animus_core::profile::init_profile;
    use animus_protocol::{
        Channel, MeshDispatchRequest, MeshDispatchStatus, MeshHostSummary, MeshTransportKind,
        ProfileConfig, ANIMUS_VERSION,
    };
    use tempfile::tempdir;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::super::relay_frame::{
        relay_dispatch_semaphore, send_relay_mesh_frame, try_handle_relay_mesh_frame,
    };
    use super::super::{MAX_CONCURRENT_RELAY_DISPATCHES, MAX_RELAY_HOSTS_PER_FRAME};
    use crate::relay::MAX_RELAY_FRAME_BYTES;
    use crate::state::DaemonState;

    static RELAY_SEM_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn build_test_state() -> (tempfile::TempDir, Arc<DaemonState>) {
        let dir = tempdir().expect("create temp profile dir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init test profile");
        let state =
            DaemonState::new(spec, ProfileConfig::default(), None).expect("build daemon state");
        (dir, state)
    }

    #[tokio::test]
    async fn relay_dispatch_rejects_synchronously_when_semaphore_saturated() {
        let _guard = RELAY_SEM_TEST_LOCK.lock().await;
        let (_dir, state) = build_test_state();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let permits = Arc::clone(relay_dispatch_semaphore())
            .try_acquire_many_owned(MAX_CONCURRENT_RELAY_DISPATCHES as u32)
            .expect("acquire all relay dispatch permits");

        for frame_type in ["mesh.dispatch", "mesh.control"] {
            let frame = serde_json::json!({
                "v": 1,
                "type": frame_type,
                "dispatchId": "disp-overload-1",
                "streamId": "stream-overload-1",
                "request": {},
            });
            assert!(try_handle_relay_mesh_frame(&state, &frame, &tx).await);

            let msg = rx
                .try_recv()
                .expect("expected synchronous overload response frame");
            let WsMessage::Text(text) = msg else {
                panic!("expected text websocket frame");
            };
            assert!(text.len() <= MAX_RELAY_FRAME_BYTES);
            let parsed: serde_json::Value =
                serde_json::from_str(text.as_str()).expect("valid json error frame");
            assert_eq!(parsed["type"], "mesh.dispatch.result");
            assert_eq!(parsed["dispatchId"], "disp-overload-1");
            assert_eq!(parsed["streamId"], "stream-overload-1");
            assert!(parsed["response"].is_null());
            let err_msg = parsed["error"].as_str().expect("error string present");
            assert!(err_msg.contains("overloaded"));
            assert!(err_msg.contains(&MAX_CONCURRENT_RELAY_DISPATCHES.to_string()));
        }

        let oversized_id = "x".repeat(MAX_RELAY_FRAME_BYTES + 16);
        let oversized_frame = serde_json::json!({
            "v": 1,
            "type": "mesh.dispatch",
            "dispatchId": oversized_id,
            "streamId": "stream-oversized",
        });
        assert!(try_handle_relay_mesh_frame(&state, &oversized_frame, &tx).await);
        assert!(rx.try_recv().is_err());

        drop(permits);
        assert_eq!(
            relay_dispatch_semaphore().available_permits(),
            MAX_CONCURRENT_RELAY_DISPATCHES
        );
    }

    #[tokio::test]
    async fn relay_hosts_frame_truncates_at_max_relay_hosts_per_frame() {
        let (_dir, state) = build_test_state();
        let (tx, _rx) = mpsc::unbounded_channel();

        let total_hosts = MAX_RELAY_HOSTS_PER_FRAME + 20;
        let hosts: Vec<MeshHostSummary> = (0..total_hosts)
            .map(|idx| MeshHostSummary {
                host_id: format!("remote-host-{idx:03}"),
                hostname: format!("node-{idx:03}"),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                channel: Channel::Dev,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::Local,
                endpoint_url: None,
                last_seen_at: "2026-01-01T00:00:00Z".to_string(),
                agents: Vec::new(),
                active_session_count: 0,
            })
            .collect();

        let frame = serde_json::json!({
            "v": 1,
            "type": "mesh.hosts",
            "hosts": hosts,
        });
        assert!(try_handle_relay_mesh_frame(&state, &frame, &tx).await);

        assert!(state
            .mesh
            .get_remote_host("remote-host-000")
            .await
            .is_some());
        let last_included = format!("remote-host-{:03}", MAX_RELAY_HOSTS_PER_FRAME - 1);
        let first_dropped = format!("remote-host-{MAX_RELAY_HOSTS_PER_FRAME:03}");
        let last_dropped = format!("remote-host-{:03}", total_hosts - 1);
        assert!(state.mesh.get_remote_host(&last_included).await.is_some());
        assert!(state.mesh.get_remote_host(&first_dropped).await.is_none());
        assert!(state.mesh.get_remote_host(&last_dropped).await.is_none());

        let snapshot = state.mesh.list_hosts(&state).await;
        assert_eq!(snapshot.hosts.len(), 1 + MAX_RELAY_HOSTS_PER_FRAME);
    }

    #[tokio::test]
    async fn relay_dispatch_result_error_frame_unblocks_pending_waiter() {
        let (_dir, state) = build_test_state();
        let (ws_tx, mut ws_rx) = mpsc::unbounded_channel();
        state.mesh.attach_relay_sender(ws_tx.clone()).await;

        let req = MeshDispatchRequest {
            target_host_id: "remote-err-host".to_string(),
            target_provider: animus_protocol::AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: animus_protocol::MeshControlAction::Prompt,
            prompt: Some("ping".to_string()),
            cwd: None,
            metadata: std::collections::BTreeMap::new(),
        };
        let state_bg = Arc::clone(&state);
        let waiter = tokio::spawn(async move {
            state_bg
                .mesh
                .forward_via_relay(&req, "disp-err-unblock", "mesh.dispatch", None)
                .await
        });

        let _outbound = tokio::time::timeout(Duration::from_secs(2), ws_rx.recv())
            .await
            .expect("outbound frame")
            .expect("some frame");

        let err_frame = serde_json::json!({
            "v": 1,
            "type": "mesh.dispatch.result",
            "dispatchId": "disp-err-unblock",
            "response": null,
            "error": "remote peer overloaded"
        });
        assert!(try_handle_relay_mesh_frame(&state, &err_frame, &ws_tx).await);

        let resp = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("waiter should unblock immediately")
            .expect("join ok")
            .expect("resolved response");
        assert_eq!(resp.status, MeshDispatchStatus::Failed);
        assert_eq!(resp.error.as_deref(), Some("remote peer overloaded"));
    }

    #[tokio::test]
    async fn relay_frame_rejects_unknown_missing_and_malformed_types_fail_closed() {
        let _guard = RELAY_SEM_TEST_LOCK.lock().await;
        let (_dir, state) = build_test_state();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<WsMessage>();

        let rejected_frames = [
            serde_json::json!({"dispatchId": "dispatch-missing-type"}),
            serde_json::json!({"type": 42, "dispatchId": "dispatch-int-type"}),
            serde_json::json!({"type": serde_json::Value::Null}),
            serde_json::json!({"type": true}),
            serde_json::json!({"type": "mesh.unknown", "dispatchId": "dispatch-unknown-type"}),
        ];

        for frame in &rejected_frames {
            assert!(!try_handle_relay_mesh_frame(&state, frame, &outbound_tx).await);
            assert!(outbound_rx.try_recv().is_err());
        }

        let malformed_dispatch = serde_json::json!({
            "type": "mesh.dispatch",
            "dispatchId": "dispatch-malformed-1",
            "request": "not-a-valid-dispatch-request-object"
        });
        assert!(try_handle_relay_mesh_frame(&state, &malformed_dispatch, &outbound_tx).await);

        let msg = tokio::time::timeout(Duration::from_millis(500), outbound_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let WsMessage::Text(raw) = msg else {
            panic!("expected text websocket message");
        };
        assert!(raw.len() <= MAX_RELAY_FRAME_BYTES);
        let parsed: serde_json::Value = serde_json::from_str(raw.as_str()).unwrap();
        assert_eq!(parsed["type"], "mesh.dispatch.result");
        assert_eq!(parsed["dispatchId"], "dispatch-malformed-1");
        assert!(parsed["error"]
            .as_str()
            .unwrap_or_default()
            .contains("invalid mesh dispatch payload"));
    }

    #[tokio::test]
    async fn relay_frame_drops_oversized_outbound_payload_at_exact_boundary() {
        let (_dir, state) = build_test_state();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<WsMessage>();

        let base = serde_json::json!({"type": "mesh.ping", "pad": ""});
        let base_len = serde_json::to_string(&base).unwrap().len();
        assert!(MAX_RELAY_FRAME_BYTES > base_len);

        let exact_pad = "a".repeat(MAX_RELAY_FRAME_BYTES - base_len);
        let at_boundary = serde_json::json!({"type": "mesh.ping", "pad": exact_pad});
        assert_eq!(
            serde_json::to_string(&at_boundary).unwrap().len(),
            MAX_RELAY_FRAME_BYTES
        );
        send_relay_mesh_frame(&outbound_tx, &at_boundary);
        let WsMessage::Text(received_text) = outbound_rx.try_recv().unwrap() else {
            panic!("expected text websocket frame");
        };
        assert_eq!(received_text.len(), MAX_RELAY_FRAME_BYTES);

        let over_pad = "a".repeat(MAX_RELAY_FRAME_BYTES - base_len + 1);
        let over_boundary = serde_json::json!({"type": "mesh.ping", "pad": over_pad});
        assert_eq!(
            serde_json::to_string(&over_boundary).unwrap().len(),
            MAX_RELAY_FRAME_BYTES + 1
        );
        send_relay_mesh_frame(&outbound_tx, &over_boundary);
        assert!(outbound_rx.try_recv().is_err());

        for frame in [
            serde_json::json!({"type": "mesh.dispatch.result", "response": null, "error": null}),
            serde_json::json!({"type": "mesh.dispatch.result", "dispatchId": 99999, "response": null, "error": null}),
            serde_json::json!({"type": "mesh.dispatch.result", "dispatchId": "orphan-1", "response": null, "error": null}),
        ] {
            assert!(try_handle_relay_mesh_frame(&state, &frame, &outbound_tx).await);
            assert!(outbound_rx.try_recv().is_err());
        }
    }
}
