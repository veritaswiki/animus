#[cfg(test)]
mod tests {
    use animus_protocol::a2a::{RelayEnvelope, RelayFrame};
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::super::{
        compute_reconnect_backoff_ms, enqueue_relay_envelope, validate_relay_url,
        MAX_RELAY_FRAME_BYTES,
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
        let (tx, mut rx) = mpsc::unbounded_channel();

        // Small multibyte UTF-8 frame is forwarded verbatim.
        let small = RelayEnvelope::v1(RelayFrame::A2aResponse {
            stream_id: "stream-small".to_string(),
            activated_extensions: vec![],
            result: Some(serde_json::json!({"msg": "中文🚀正常帧"})),
            error: None,
        });
        enqueue_relay_envelope(&tx, &small);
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
        enqueue_relay_envelope(&tx, &oversized);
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
}
