#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;

    use animus_core::profile::init_profile;
    use animus_protocol::a2a::{error_codes, Message, Part, Role, SendMessageRequest};
    use animus_protocol::{Channel, ProfileConfig};
    use tempfile::TempDir;
    use tokio::sync::mpsc::error::TryRecvError;
    use tokio::sync::{mpsc, Mutex as AsyncMutex};
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::super::a2a_dispatch::{daemon_err_to_a2a, execute_noema_control_op};
    use super::super::frames::{extract_locus_id, extract_request_id};
    use super::super::{
        noema_relay_op_semaphore, try_handle_a2a_noema_send_message, try_handle_relay_noema_frame,
        MAX_CONCURRENT_NOEMA_RELAY_OPS, MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME,
    };
    use crate::error::DaemonError;
    use crate::relay::MAX_RELAY_FRAME_BYTES;
    use crate::state::DaemonState;

    static TEST_SEMAPHORE_LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();

    fn build_test_state() -> (TempDir, Arc<DaemonState>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init_profile");
        let state = DaemonState::new(spec, ProfileConfig::default(), None).expect("state");
        (dir, state)
    }

    fn parse_text_frame(msg: WsMessage) -> (usize, serde_json::Value) {
        match msg {
            WsMessage::Text(text) => {
                let len = text.len();
                let parsed = serde_json::from_str(&text).expect("valid json frame");
                (len, parsed)
            }
            other => panic!("expected text ws frame, got {other:?}"),
        }
    }

    fn sample_a2a_req(
        metadata: Option<BTreeMap<String, serde_json::Value>>,
        parts: Vec<Part>,
    ) -> SendMessageRequest {
        SendMessageRequest {
            tenant: None,
            message: Message {
                message_id: "msg-test-1".to_string(),
                context_id: None,
                task_id: None,
                role: Role::User,
                parts,
                metadata: None,
                extensions: Vec::new(),
                reference_task_ids: Vec::new(),
            },
            configuration: None,
            metadata,
        }
    }

    #[tokio::test]
    async fn relay_noema_semaphore_overload_oversized_and_recovery() {
        let _guard = TEST_SEMAPHORE_LOCK
            .get_or_init(|| AsyncMutex::new(()))
            .lock()
            .await;
        let (_dir, state) = build_test_state();
        let (tx, mut rx) = mpsc::unbounded_channel();

        let sem = noema_relay_op_semaphore();
        let mut permits = Vec::with_capacity(MAX_CONCURRENT_NOEMA_RELAY_OPS);
        for _ in 0..MAX_CONCURRENT_NOEMA_RELAY_OPS {
            let permit = sem
                .clone()
                .try_acquire_owned()
                .expect("acquire permit to saturate semaphore");
            permits.push(permit);
        }
        assert_eq!(sem.available_permits(), 0);

        let envelope_frame = serde_json::json!({
            "type": "noema.envelope",
            "requestId": "req-env-overload",
            "envelope": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &envelope_frame, &tx).await);
        let (env_len, env_reply) =
            parse_text_frame(rx.try_recv().expect("sync envelope overload reply"));
        assert!(env_len <= MAX_RELAY_FRAME_BYTES);
        assert_eq!(env_reply["type"], "noema.envelope.ack");
        assert_eq!(env_reply["requestId"], "req-env-overload");
        assert!(env_reply["ack"].is_null());
        let env_err = env_reply["error"]
            .as_str()
            .expect("envelope overload error string");
        assert!(env_err.contains("overloaded"));

        let spawn_frame = serde_json::json!({
            "type": "noema.spawn",
            "requestId": "req-spawn-overload",
            "request": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &spawn_frame, &tx).await);
        let (spawn_len, spawn_reply) =
            parse_text_frame(rx.try_recv().expect("sync spawn overload reply"));
        assert!(spawn_len <= MAX_RELAY_FRAME_BYTES);
        assert_eq!(spawn_reply["type"], "noema.control.result");
        assert_eq!(spawn_reply["op"], "noema.spawn");
        assert_eq!(spawn_reply["requestId"], "req-spawn-overload");
        assert!(spawn_reply["result"].is_null());
        let spawn_err = spawn_reply["error"]
            .as_str()
            .expect("spawn overload error string");
        assert!(spawn_err.contains("overloaded"));

        let oversized_request_id = "r".repeat(MAX_RELAY_FRAME_BYTES + 1024);
        let oversized_envelope = serde_json::json!({
            "type": "noema.envelope",
            "requestId": oversized_request_id,
            "envelope": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &oversized_envelope, &tx).await);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        let oversized_spawn = serde_json::json!({
            "type": "noema.spawn",
            "requestId": "s".repeat(MAX_RELAY_FRAME_BYTES + 1024),
            "request": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &oversized_spawn, &tx).await);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        drop(permits);
        assert_eq!(sem.available_permits(), MAX_CONCURRENT_NOEMA_RELAY_OPS);

        let recovered_envelope = serde_json::json!({
            "type": "noema.envelope",
            "requestId": "req-env-recovered",
            "envelope": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &recovered_envelope, &tx).await);
        let (_, rec_env_reply) = parse_text_frame(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("recovered envelope reply within timeout")
                .expect("channel open"),
        );
        assert_eq!(rec_env_reply["type"], "noema.envelope.ack");
        assert_eq!(rec_env_reply["requestId"], "req-env-recovered");
        let rec_env_err = rec_env_reply["error"]
            .as_str()
            .expect("invalid payload error after recovery");
        assert!(rec_env_err.contains("invalid noema.envelope payload"));

        let recovered_spawn = serde_json::json!({
            "type": "noema.spawn",
            "requestId": "req-spawn-recovered",
            "request": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &recovered_spawn, &tx).await);
        let (_, rec_spawn_reply) = parse_text_frame(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("recovered spawn reply within timeout")
                .expect("channel open"),
        );
        assert_eq!(rec_spawn_reply["type"], "noema.control.result");
        assert_eq!(rec_spawn_reply["op"], "noema.spawn");
        assert_eq!(rec_spawn_reply["requestId"], "req-spawn-recovered");
        assert!(rec_spawn_reply["error"]
            .as_str()
            .is_none_or(|err| !err.contains("overloaded")));
    }

    #[tokio::test]
    async fn ingest_remote_topology_truncates_loci_at_per_frame_limit() {
        let (_dir, state) = build_test_state();
        let (tx, _rx) = mpsc::unbounded_channel();

        let total = MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME + 40;
        let loci: Vec<serde_json::Value> = (0..total)
            .map(|idx| {
                serde_json::json!({
                    "locusId": format!("remote-locus-{idx}"),
                    "hostId": "remote-host-alpha",
                })
            })
            .collect();
        let topology_frame = serde_json::json!({
            "type": "noema.topology",
            "harnessId": "remote-host-alpha",
            "noema": {
                "loci": loci,
            },
        });

        assert!(try_handle_relay_noema_frame(&state, &topology_frame, &tx).await);

        let control = state.noema.control.read().await;
        assert_eq!(
            control.remote_locus_hosts.len(),
            MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME
        );
        assert_eq!(
            control
                .remote_locus_hosts
                .get("remote-locus-0")
                .map(String::as_str),
            Some("remote-host-alpha")
        );
        let last_included = format!("remote-locus-{}", MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME - 1);
        assert_eq!(
            control
                .remote_locus_hosts
                .get(&last_included)
                .map(String::as_str),
            Some("remote-host-alpha")
        );
        let first_truncated = format!("remote-locus-{MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME}");
        assert!(!control.remote_locus_hosts.contains_key(&first_truncated));
    }

    #[tokio::test]
    async fn ingest_remote_topology_falls_back_to_harness_and_skips_invalid() {
        let (_dir, state) = build_test_state();
        let (tx, _rx) = mpsc::unbounded_channel();

        let frame = serde_json::json!({
            "type": "noema.topology",
            "harnessId": "fallback-host",
            "loci": [
                {"locusId": "loc-blank-host", "hostId": "   "},
                {"hostId": "missing-locus-id"},
                {"locusId": "loc-explicit", "hostId": "explicit-host"}
            ]
        });
        assert!(try_handle_relay_noema_frame(&state, &frame, &tx).await);

        let control = state.noema.control.read().await;
        assert_eq!(
            control
                .remote_locus_hosts
                .get("loc-blank-host")
                .map(String::as_str),
            Some("fallback-host")
        );
        assert_eq!(
            control
                .remote_locus_hosts
                .get("loc-explicit")
                .map(String::as_str),
            Some("explicit-host")
        );
        assert_eq!(control.remote_locus_hosts.len(), 2);
    }

    #[tokio::test]
    async fn a2a_dispatch_validates_envelopes_and_control_ops() {
        let (_dir, state) = build_test_state();

        let non_noema = sample_a2a_req(
            Some(BTreeMap::from([(
                "op".to_string(),
                serde_json::json!("other.op"),
            )])),
            Vec::new(),
        );
        assert!(try_handle_a2a_noema_send_message(&state, &non_noema)
            .await
            .expect("non-noema ok")
            .is_none());

        let missing_data = sample_a2a_req(
            Some(BTreeMap::from([(
                "op".to_string(),
                serde_json::json!("noema.envelope"),
            )])),
            Vec::new(),
        );
        let missing_err = try_handle_a2a_noema_send_message(&state, &missing_data)
            .await
            .expect_err("missing data part must fail");
        assert_eq!(missing_err.code, error_codes::INVALID_PARAMS);

        let bad_promote =
            execute_noema_control_op(&state, "noema.promote", Some("   "), serde_json::json!({}))
                .await
                .expect_err("blank locusId must fail");
        assert!(matches!(bad_promote, DaemonError::BadRequest(_)));

        let bad_retire =
            execute_noema_control_op(&state, "noema.retire", None, serde_json::json!({}))
                .await
                .expect_err("missing locusId must fail");
        assert!(matches!(bad_retire, DaemonError::BadRequest(_)));

        let unsupported =
            execute_noema_control_op(&state, "noema.unknown", None, serde_json::json!({}))
                .await
                .expect_err("unsupported op must fail");
        assert!(matches!(unsupported, DaemonError::BadRequest(_)));
    }

    #[test]
    fn frame_extractors_and_error_mapping_preserve_contracts() {
        assert_eq!(
            extract_request_id(&serde_json::json!({"requestId": "r1", "streamId": "s1"})),
            "r1"
        );
        assert_eq!(
            extract_request_id(&serde_json::json!({"streamId": "s1", "dispatchId": "d1"})),
            "s1"
        );
        assert_eq!(
            extract_request_id(&serde_json::json!({"dispatchId": "d1"})),
            "d1"
        );
        assert!(extract_request_id(&serde_json::json!({})).starts_with("noema-req-"));

        assert_eq!(
            extract_locus_id(&serde_json::json!({"locusId": "top", "request": {"locusId": "req"}})),
            Some("top".to_string())
        );
        assert_eq!(
            extract_locus_id(&serde_json::json!({"request": {"locusId": "req"}})),
            Some("req".to_string())
        );
        assert_eq!(
            extract_locus_id(&serde_json::json!({"payload": {"locusId": "pay"}})),
            Some("pay".to_string())
        );

        assert_eq!(
            daemon_err_to_a2a(DaemonError::BadRequest("x".into())).code,
            error_codes::INVALID_PARAMS
        );
        assert_eq!(
            daemon_err_to_a2a(DaemonError::NotFound("x".into())).code,
            error_codes::TASK_NOT_FOUND
        );
        assert_eq!(
            daemon_err_to_a2a(DaemonError::Conflict("x".into())).code,
            error_codes::UNSUPPORTED_OPERATION
        );
        assert_eq!(
            daemon_err_to_a2a(DaemonError::ServiceUnavailable("x".into())).code,
            error_codes::INTERNAL_ERROR
        );
    }
}
