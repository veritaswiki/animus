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
}
