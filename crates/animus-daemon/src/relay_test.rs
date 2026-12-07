#[cfg(test)]
mod tests {
    use animus_protocol::a2a::{RelayEnvelope, RelayFrame};
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::super::{
        compute_reconnect_backoff_ms, enqueue_relay_envelope, forward_live_stream_events,
        validate_relay_url, MAX_CONCURRENT_RELAY_STREAMS, MAX_RELAY_FRAME_BYTES,
        MAX_RELAY_OUTBOUND_QUEUE,
    };

    #[test]
    fn validate_relay_url_enforces_wss_or_loopback_ws_and_rejects_unsafe_schemes() {
        assert!(validate_relay_url("wss://app.animus.wiki/ws/relay").is_ok());
        assert!(validate_relay_url("ws://127.0.0.1:8787/ws/relay").is_ok());
        assert!(validate_relay_url("ws://localhost:8787/ws/relay").is_ok());
        assert!(validate_relay_url("ws://[::1]:8787/ws/relay").is_ok());

        // Plaintext ws:// to non-loopback host must fail closed.
        assert!(validate_relay_url("ws://app.animus.wiki/ws/relay").is_err());
        assert!(validate_relay_url("ws://192.168.1.10:8787/ws/relay").is_err());

        // Unsupported schemes and malformed URLs must fail closed.
        assert!(validate_relay_url("http://127.0.0.1:8787/ws").is_err());
        assert!(validate_relay_url("https://app.animus.wiki/ws").is_err());
        assert!(validate_relay_url("file:///etc/passwd").is_err());
        assert!(validate_relay_url("").is_err());
        assert!(validate_relay_url("not-a-url").is_err());
    }

    #[test]
    fn compute_reconnect_backoff_ms_clamps_extreme_attempts_without_overflow() {
        assert_eq!(compute_reconnect_backoff_ms(1_000, 0, 30_000, 0), 1_000);
        assert_eq!(compute_reconnect_backoff_ms(1_000, 1, 30_000, 250), 2_250);
        // Extreme attempt count must saturate/clamp cleanly without overflow.
        assert_eq!(
            compute_reconnect_backoff_ms(1_000, u32::MAX, 30_000, 1_500),
            30_500
        );
        // Zero max_ms clamps exponential part to 0 while keeping bounded jitter < 1000ms.
        assert_eq!(compute_reconnect_backoff_ms(1_000, 5, 0, 999), 999);
        assert_eq!(
            compute_reconnect_backoff_ms(u64::MAX, 64, 30_000, 0),
            30_000
        );
    }

    #[test]
    fn enqueue_relay_envelope_emits_frame_too_large_on_oversized_multibyte_payload() {
        let (tx, mut rx) = mpsc::channel(MAX_RELAY_OUTBOUND_QUEUE);

        // Small multibyte UTF-8 frame is forwarded verbatim.
        let small = RelayEnvelope::v1(RelayFrame::A2aResponse {
            stream_id: "stream-small".to_string(),
            activated_extensions: vec![],
            result: Some(serde_json::json!({"msg": "中文🚀正常帧"})),
            error: None,
        });
        assert!(enqueue_relay_envelope(&tx, &small));
        let first = rx.try_recv().expect("small frame enqueued");
        match first {
            WsMessage::Text(txt) => {
                assert!(txt.contains("中文🚀正常帧"));
                assert!(txt.len() <= MAX_RELAY_FRAME_BYTES);
            }
            other => panic!("expected text frame, got {other:?}"),
        }

        // Oversized multibyte UTF-8 frame (> 256 KiB) must degrade into a bounded FRAME_TOO_LARGE A2aStreamEnd.
        let huge_text = "中文边界🚀".repeat(30_000);
        assert!(huge_text.len() > MAX_RELAY_FRAME_BYTES);
        let oversized = RelayEnvelope::v1(RelayFrame::A2aResponse {
            stream_id: "stream-huge".to_string(),
            activated_extensions: vec![],
            result: Some(serde_json::json!({"payload": huge_text})),
            error: None,
        });
        assert!(enqueue_relay_envelope(&tx, &oversized));
        let second = rx.try_recv().expect("fallback error frame enqueued");
        match second {
            WsMessage::Text(txt) => {
                assert!(txt.len() <= MAX_RELAY_FRAME_BYTES);
                assert!(txt.contains("FRAME_TOO_LARGE"));
                assert!(txt.contains("stream-huge"));
            }
            other => panic!("expected fallback text frame, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn ipv6_loopback_relay_chaos_handshake_malformed_oversized_half_open_and_reconnect() {
        use animus_core::profile::init_profile;
        use animus_protocol::{Channel, ProfileConfig};
        use futures_util::{SinkExt, StreamExt};
        use std::sync::Arc;
        use tempfile::tempdir;
        use tokio::net::TcpListener;
        use tokio::sync::watch;
        use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
        use tokio_tungstenite::tungstenite::protocol::CloseFrame;

        use super::super::{
            DisconnectReason, RelayConnector, RelayConnectorConfig, CLOSE_CODE_SUPERSEDED_EPOCH,
        };
        use crate::state::DaemonState;

        let dir = tempdir().unwrap();
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).unwrap();
        let state = Arc::new(DaemonState::new(spec, ProfileConfig::default(), None).unwrap());

        // 1. Non-loopback plaintext ws:// must fail closed inside connect_and_serve_once before dialing.
        let mut unsafe_cfg = RelayConnectorConfig::from_state(&state);
        unsafe_cfg.relay_url = "ws://evil.example.test/ws/relay".to_string();
        unsafe_cfg.handshake_timeout_ms = 500;
        let (_tx0, mut rx0) = watch::channel(false);
        let unsafe_err = RelayConnector::new(Arc::clone(&state), unsafe_cfg)
            .connect_and_serve_once(&mut rx0)
            .await
            .unwrap_err();
        assert!(unsafe_err.to_string().contains("insecure ws://"));

        // Bind a real IPv6 loopback [::1] listener; verify non-vacuous IPv6 socket address.
        let listener = TcpListener::bind("[::1]:0")
            .await
            .expect("IPv6 loopback [::1] must be bindable");
        let addr = listener.local_addr().unwrap();
        assert!(addr.is_ipv6());
        let ws_url = format!("ws://[::1]:{}/ws/relay", addr.port());

        // Spawn chaos mock relay server handling 4 sequential connections:
        // Conn 1: half-open EOF before auth.challenge
        // Conn 2: oversized auth.challenge (> MAX_RELAY_FRAME_BYTES)
        // Conn 3: full handshake (epoch=1) -> malformed JSON + malformed RelayEnvelope + oversized inbound -> Close(4001)
        // Conn 4: idempotent reconnect (epoch=2) -> clean remote close
        let server_task = tokio::spawn(async move {
            // Conn 1: half-open abrupt close before auth.challenge
            let (tcp1, _) = listener.accept().await.unwrap();
            let ws1 = tokio_tungstenite::accept_async(tcp1).await.unwrap();
            drop(ws1);

            // Conn 2: oversized auth.challenge (> 256 KiB)
            let (tcp2, _) = listener.accept().await.unwrap();
            let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.unwrap();
            let huge_challenge = format!(
                "{{\"v\":1,\"type\":\"auth.challenge\",\"nonce\":\"{}\",\"hubOrigin\":\"https://app.animus.wiki\"}}",
                "x".repeat(MAX_RELAY_FRAME_BYTES + 64)
            );
            assert!(huge_challenge.len() > MAX_RELAY_FRAME_BYTES);
            let _ = ws2.send(WsMessage::Text(huge_challenge.into())).await;
            drop(ws2);

            // Conn 3: full handshake + chaos inbound frames + Close(4001) SupersededEpoch
            let (tcp3, _) = listener.accept().await.unwrap();
            let mut ws3 = tokio_tungstenite::accept_async(tcp3).await.unwrap();
            let ch3 = RelayEnvelope::v1(RelayFrame::AuthChallenge {
                nonce: "nonce-ipv6-3".to_string(),
                hub_origin: "https://app.animus.wiki".to_string(),
                ts: 1_700_000_000_000,
            });
            ws3.send(WsMessage::Text(serde_json::to_string(&ch3).unwrap().into()))
                .await
                .unwrap();
            let verify_msg = ws3.next().await.unwrap().unwrap();
            let verify_txt = verify_msg.into_text().unwrap();
            assert!(verify_txt.contains("auth.verify"));
            let ok3 = RelayEnvelope::v1(RelayFrame::AuthOk {
                epoch: 1,
                hub_key_id: "hub-k1".to_string(),
                hub_pub_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string(),
                heartbeat_ms: 10_000,
                server_time: 1_700_000_000_000,
            });
            ws3.send(WsMessage::Text(serde_json::to_string(&ok3).unwrap().into()))
                .await
                .unwrap();
            // Receive initial CardUpdate
            let card_msg = ws3.next().await.unwrap().unwrap();
            assert!(card_msg.into_text().unwrap().contains("card.update"));

            // Inject malformed JSON, malformed RelayEnvelope, and oversized inbound text frame
            ws3.send(WsMessage::Text("{bad json".into())).await.unwrap();
            ws3.send(WsMessage::Text("{\"v\":1,\"type\":\"unknown.op\"}".into()))
                .await
                .unwrap();
            let oversized_in = "z".repeat(MAX_RELAY_FRAME_BYTES + 32);
            ws3.send(WsMessage::Text(oversized_in.into()))
                .await
                .unwrap();

            // Send Close(4001) SupersededEpoch
            ws3.send(WsMessage::Close(Some(CloseFrame {
                code: CloseCode::Library(CLOSE_CODE_SUPERSEDED_EPOCH),
                reason: "superseded".into(),
            })))
            .await
            .unwrap();

            // Conn 4: idempotent reconnect with epoch=2 -> clean remote close
            let (tcp4, _) = listener.accept().await.unwrap();
            let mut ws4 = tokio_tungstenite::accept_async(tcp4).await.unwrap();
            let ch4 = RelayEnvelope::v1(RelayFrame::AuthChallenge {
                nonce: "nonce-ipv6-4".to_string(),
                hub_origin: "https://app.animus.wiki".to_string(),
                ts: 1_700_000_000_100,
            });
            ws4.send(WsMessage::Text(serde_json::to_string(&ch4).unwrap().into()))
                .await
                .unwrap();
            let _ = ws4.next().await.unwrap().unwrap();
            let ok4 = RelayEnvelope::v1(RelayFrame::AuthOk {
                epoch: 2,
                hub_key_id: "hub-k1".to_string(),
                hub_pub_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string(),
                heartbeat_ms: 10_000,
                server_time: 1_700_000_000_000,
            });
            ws4.send(WsMessage::Text(serde_json::to_string(&ok4).unwrap().into()))
                .await
                .unwrap();
            let _ = ws4.next().await.unwrap().unwrap();
            ws4.send(WsMessage::Close(None)).await.unwrap();
        });

        let make_conn = || {
            let mut cfg = RelayConnectorConfig::from_state(&state);
            cfg.relay_url = ws_url.clone();
            cfg.handshake_timeout_ms = 3_000;
            RelayConnector::new(Arc::clone(&state), cfg)
        };
        let (_sd_tx, mut sd_rx) = watch::channel(false);

        // Run Conn 1: half-open EOF before auth.challenge -> deterministic error
        let r1 = make_conn().connect_and_serve_once(&mut sd_rx).await;
        assert!(r1.is_err(), "half-open EOF before challenge must error");

        // Run Conn 2: oversized auth.challenge -> fail-closed BadRequest
        let r2 = make_conn().connect_and_serve_once(&mut sd_rx).await;
        assert!(
            r2.as_ref()
                .is_err_and(|e| e.to_string().contains("byte cap")),
            "oversized challenge must fail closed: {r2:?}"
        );

        // Run Conn 3: full IPv6 handshake + malformed/oversized inbound tolerance + SupersededEpoch
        let r3 = make_conn()
            .connect_and_serve_once(&mut sd_rx)
            .await
            .unwrap();
        assert!(matches!(r3, DisconnectReason::SupersededEpoch));
        assert_eq!(state.relay_status.read().await.active_epoch, 1);

        // Run Conn 4: idempotent reconnect advances epoch to 2 and exits cleanly on RemoteClosed
        let r4 = make_conn()
            .connect_and_serve_once(&mut sd_rx)
            .await
            .unwrap();
        assert!(matches!(r4, DisconnectReason::RemoteClosed));
        assert_eq!(state.relay_status.read().await.active_epoch, 2);

        server_task.await.unwrap();
    }

    fn status_event(
        task_id: &str,
        state: animus_protocol::a2a::TaskState,
    ) -> animus_protocol::a2a::StreamResponse {
        animus_protocol::a2a::StreamResponse::StatusUpdate(
            animus_protocol::a2a::TaskStatusUpdateEvent {
                task_id: task_id.to_string(),
                context_id: "ctx-relay-test".to_string(),
                status: animus_protocol::a2a::TaskStatus {
                    state,
                    message: None,
                    timestamp: None,
                },
                metadata: None,
            },
        )
    }

    fn decode_ws_envelope(msg: WsMessage) -> RelayEnvelope {
        match msg {
            WsMessage::Text(txt) => serde_json::from_str(txt.as_str()).unwrap(),
            other => panic!("expected text frame, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn broadcast_lag_continues_delivering_trailing_events_and_stream_end() {
        use animus_protocol::a2a::{StreamResponse, TaskState};
        use std::time::Duration;
        use tokio::sync::{broadcast, watch};

        let (btx, brx) = broadcast::channel::<StreamResponse>(2);
        let (out_tx, mut out_rx) = mpsc::channel::<WsMessage>(MAX_RELAY_OUTBOUND_QUEUE);
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);

        btx.send(status_event("t-1", TaskState::Working)).unwrap();
        btx.send(status_event("t-2", TaskState::Working)).unwrap();
        btx.send(status_event("t-3", TaskState::Working)).unwrap();
        btx.send(status_event("t-4", TaskState::Working)).unwrap();

        let worker = tokio::spawn(async move {
            let mut seq = 0u64;
            let cancelled =
                forward_live_stream_events("stream-lag", &mut seq, brx, &out_tx, &mut cancel_rx)
                    .await;
            if !cancelled {
                let end_env = RelayEnvelope::v1(RelayFrame::A2aStreamEnd {
                    stream_id: "stream-lag".to_string(),
                    final_seq: seq,
                    error: None,
                });
                let _ = enqueue_relay_envelope(&out_tx, &end_env);
            }
            (cancelled, seq)
        });

        let ev1 = decode_ws_envelope(
            tokio::time::timeout(Duration::from_secs(2), out_rx.recv())
                .await
                .unwrap()
                .unwrap(),
        );
        let ev2 = decode_ws_envelope(
            tokio::time::timeout(Duration::from_secs(2), out_rx.recv())
                .await
                .unwrap()
                .unwrap(),
        );

        btx.send(status_event("t-5", TaskState::Working)).unwrap();
        btx.send(status_event("t-final", TaskState::Completed))
            .unwrap();

        let ev3 = decode_ws_envelope(
            tokio::time::timeout(Duration::from_secs(2), out_rx.recv())
                .await
                .unwrap()
                .unwrap(),
        );
        let ev4 = decode_ws_envelope(
            tokio::time::timeout(Duration::from_secs(2), out_rx.recv())
                .await
                .unwrap()
                .unwrap(),
        );
        let end = decode_ws_envelope(
            tokio::time::timeout(Duration::from_secs(2), out_rx.recv())
                .await
                .unwrap()
                .unwrap(),
        );

        let (cancelled, final_seq) = tokio::time::timeout(Duration::from_secs(2), worker)
            .await
            .unwrap()
            .unwrap();
        assert!(!cancelled);
        assert_eq!(final_seq, 4);

        let received_ids: Vec<(u64, String)> = [ev1, ev2, ev3, ev4]
            .into_iter()
            .map(|env| match env.frame {
                RelayFrame::A2aStreamEvent { seq, payload, .. } => match *payload {
                    StreamResponse::StatusUpdate(u) => (seq, u.task_id),
                    other => panic!("unexpected payload: {other:?}"),
                },
                other => panic!("expected A2aStreamEvent, got {other:?}"),
            })
            .collect();
        assert_eq!(
            received_ids,
            vec![
                (1, "t-3".to_string()),
                (2, "t-4".to_string()),
                (3, "t-5".to_string()),
                (4, "t-final".to_string()),
            ]
        );

        match end.frame {
            RelayFrame::A2aStreamEnd {
                stream_id,
                final_seq,
                error,
            } => {
                assert_eq!(stream_id, "stream-lag");
                assert_eq!(final_seq, 4);
                assert!(error.is_none());
            }
            other => panic!("expected A2aStreamEnd, got {other:?}"),
        }
    }

    #[test]
    fn bounded_outbound_queue_saturation_drops_gracefully_without_panicking() {
        let (tx, mut rx) = mpsc::channel::<WsMessage>(MAX_RELAY_OUTBOUND_QUEUE);

        for i in 0..MAX_RELAY_OUTBOUND_QUEUE {
            let env = RelayEnvelope::v1(RelayFrame::A2aResponse {
                stream_id: format!("stream-{i}"),
                activated_extensions: vec![],
                result: Some(serde_json::json!({"index": i})),
                error: None,
            });
            assert!(
                enqueue_relay_envelope(&tx, &env),
                "frame {i} should fit in bounded queue"
            );
        }

        for extra in 0..5 {
            let env = RelayEnvelope::v1(RelayFrame::A2aResponse {
                stream_id: format!("overflow-{extra}"),
                activated_extensions: vec![],
                result: Some(serde_json::json!({"overflow": extra})),
                error: None,
            });
            assert!(
                !enqueue_relay_envelope(&tx, &env),
                "queue at capacity must drop frame {extra} gracefully"
            );
        }

        let mut drained = 0usize;
        while rx.try_recv().is_ok() {
            drained += 1;
        }
        assert_eq!(drained, MAX_RELAY_OUTBOUND_QUEUE);
    }

    #[tokio::test]
    async fn disconnect_cancels_in_flight_stream_workers_and_releases_permits() {
        use animus_protocol::a2a::{StreamResponse, TaskState};
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::sync::{broadcast, watch, Semaphore};

        let (btx, brx) = broadcast::channel::<StreamResponse>(8);
        let (out_tx, mut out_rx) = mpsc::channel::<WsMessage>(MAX_RELAY_OUTBOUND_QUEUE);
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_STREAMS));
        let permit = sem.clone().try_acquire_owned().unwrap();
        assert_eq!(sem.available_permits(), MAX_CONCURRENT_RELAY_STREAMS - 1);

        let worker = tokio::spawn(async move {
            let _permit = permit;
            let mut seq = 0u64;
            forward_live_stream_events("stream-cancel", &mut seq, brx, &out_tx, &mut cancel_rx)
                .await
        });

        btx.send(status_event("t-live", TaskState::Working))
            .unwrap();
        let first = tokio::time::timeout(Duration::from_secs(2), out_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            decode_ws_envelope(first).frame,
            RelayFrame::A2aStreamEvent { seq: 1, .. }
        ));

        cancel_tx.send(true).unwrap();

        let cancelled = tokio::time::timeout(Duration::from_secs(2), worker)
            .await
            .expect("worker must terminate promptly on disconnect cancel")
            .unwrap();
        assert!(cancelled);
        assert_eq!(sem.available_permits(), MAX_CONCURRENT_RELAY_STREAMS);
        assert!(out_rx.try_recv().is_err());
        drop(btx);
    }

    #[tokio::test]
    async fn concurrency_cap_exhaustion_returns_resource_exhausted_immediately() {
        use animus_core::profile::init_profile;
        use animus_protocol::a2a::{methods, RelayCaller, A2A_WIRE_VERSION};
        use animus_protocol::{Channel, ProfileConfig};
        use std::sync::Arc;
        use tempfile::tempdir;
        use tokio::sync::{watch, Semaphore};

        use super::super::{RelayConnector, RelayConnectorConfig};
        use crate::state::DaemonState;

        let dir = tempdir().unwrap();
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).unwrap();
        let state = Arc::new(DaemonState::new(spec, ProfileConfig::default(), None).unwrap());
        let cfg = RelayConnectorConfig::from_state(&state);
        let connector = RelayConnector::new(Arc::clone(&state), cfg);

        let (out_tx, mut out_rx) = mpsc::channel::<WsMessage>(MAX_RELAY_OUTBOUND_QUEUE);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let req_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_STREAMS));
        let cancel_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_STREAMS));

        let _held_permits = req_sem
            .acquire_many(MAX_CONCURRENT_RELAY_STREAMS as u32)
            .await
            .unwrap();

        let caller = RelayCaller {
            kind: "test".to_string(),
            id: "user-1".to_string(),
            scopes: vec!["a2a:invoke".to_string()],
            auth_iat: Some(1_700_000_000),
        };

        connector.handle_inbound_frame(
            RelayFrame::A2aRequest {
                stream_id: "stream-cap".to_string(),
                traceparent: None,
                caller: caller.clone(),
                a2a_version: A2A_WIRE_VERSION.to_string(),
                a2a_extensions: vec![],
                method: methods::SEND_STREAMING_MESSAGE.to_string(),
                params: serde_json::json!({}),
                streaming: true,
            },
            "https://app.animus.wiki/a2a/dev-1",
            out_tx.clone(),
            cancel_rx.clone(),
            Arc::clone(&req_sem),
            Arc::clone(&cancel_sem),
        );

        connector.handle_inbound_frame(
            RelayFrame::A2aRequest {
                stream_id: "unary-cap".to_string(),
                traceparent: None,
                caller,
                a2a_version: A2A_WIRE_VERSION.to_string(),
                a2a_extensions: vec![],
                method: methods::LIST_TASKS.to_string(),
                params: serde_json::json!({}),
                streaming: false,
            },
            "https://app.animus.wiki/a2a/dev-1",
            out_tx,
            cancel_rx,
            Arc::clone(&req_sem),
            cancel_sem,
        );

        let stream_env = decode_ws_envelope(out_rx.try_recv().expect("stream error frame"));
        match stream_env.frame {
            RelayFrame::A2aStreamEnd {
                stream_id,
                final_seq,
                error: Some(err),
            } => {
                assert_eq!(stream_id, "stream-cap");
                assert_eq!(final_seq, 0);
                assert_eq!(err.http_status, 429);
                assert_eq!(err.status, "RESOURCE_EXHAUSTED");
            }
            other => panic!("expected A2aStreamEnd RESOURCE_EXHAUSTED, got {other:?}"),
        }

        let unary_env = decode_ws_envelope(out_rx.try_recv().expect("unary error frame"));
        match unary_env.frame {
            RelayFrame::A2aResponse {
                stream_id,
                result,
                error: Some(err),
                ..
            } => {
                assert_eq!(stream_id, "unary-cap");
                assert!(result.is_none());
                assert_eq!(err.http_status, 429);
                assert_eq!(err.status, "RESOURCE_EXHAUSTED");
            }
            other => panic!("expected A2aResponse RESOURCE_EXHAUSTED, got {other:?}"),
        }
    }
}
