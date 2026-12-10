#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use animus_core::noema::{
        HandshakeAcceptConfig, HandshakeInitConfig, NoemaCognitiveCheckpoint, NoemaRatchetSession,
        NoemaSessionInitiator, NoemaSessionResponder,
    };
    use animus_core::CoreError;
    use animus_protocol::{Channel, ChannelSpec, LocusRole};
    use axum::extract::State;
    use axum::http::StatusCode;
    use chrono::Utc;

    use super::super::http::locus_get_health;
    use super::super::process::{
        is_safe_signal_pid, validate_locus_id_segment, MAX_LOCUS_ID_SEGMENT_BYTES,
    };
    use super::super::{
        map_noema_auth_error, LocusNodeRuntime, LocusProcessHandle, MAX_ACTIVE_NSRP_SESSIONS,
    };
    use crate::error::DaemonError;
    use crate::state::DaemonState;

    async fn setup_test_node(prefix: &str) -> (tempfile::TempDir, Arc<LocusNodeRuntime>) {
        let dir = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir_in("/tmp")
            .unwrap();
        let spec = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir.path().join(Channel::Dev.profile_dir_name()),
        );
        animus_core::profile::init_profile(&spec, false).unwrap();
        let config = animus_core::profile::load_profile(&spec).unwrap().config;
        let state = DaemonState::new(spec, config, None).unwrap();
        let prime_id = state.noema.prime_locus_id().await;
        let node = state.noema.get_locus(&prime_id).await.unwrap();
        (dir, node)
    }

    fn establish_session_pair(
        node: &LocusNodeRuntime,
        session_id: &str,
        prefix: &str,
    ) -> (NoemaRatchetSession, NoemaRatchetSession) {
        let now = Utc::now().to_rfc3339();
        let (initiator, init) = NoemaSessionInitiator::initiate_handshake(
            &node.keypair,
            HandshakeInitConfig {
                local_lineage_chain: node.lineage_chain.clone(),
                responder_locus_id: &node.locus_id,
                session_id: Some(session_id),
                fencing_epoch: 1,
                cognitive_prefix_hash: prefix,
                hybrid_pq_kem_slot: None,
                root_ed25519_pk: node.root_ed25519_pk,
                min_revocation_epoch: 1,
                now_rfc3339: &now,
            },
        )
        .unwrap();
        let (resp_session, ack) = NoemaSessionResponder::accept_handshake(
            &init,
            &node.keypair,
            HandshakeAcceptConfig {
                local_lineage_chain: node.lineage_chain.clone(),
                expected_field_root_id: &node.field_root_id,
                root_ed25519_pk: node.root_ed25519_pk,
                min_revocation_epoch: 1,
                min_fencing_epoch: 1,
                expected_cognitive_prefix_hash: prefix,
                hybrid_pq_kem_slot: None,
                now_rfc3339: &now,
            },
        )
        .unwrap();
        let init_session = initiator.complete_handshake(&ack, &now).unwrap();
        (init_session, resp_session)
    }

    fn establish_test_session(node: &LocusNodeRuntime, session_id: &str) -> NoemaRatchetSession {
        let prefix = "a".repeat(64);
        establish_session_pair(node, session_id, &prefix).0
    }

    #[test]
    fn validate_locus_id_segment_rejects_traversal_and_control_chars() {
        let oversized = "a".repeat(MAX_LOCUS_ID_SEGMENT_BYTES + 1);
        let invalid_cases = [
            "",
            ".",
            "..",
            "../escape",
            "a/b",
            "a\\b",
            "locus%2e%2e",
            "locus\0id",
            "locus\nid",
            "locus\tid",
            oversized.as_str(),
        ];

        for candidate in invalid_cases {
            let err = validate_locus_id_segment(candidate).unwrap_err();
            assert!(
                matches!(err, DaemonError::BadRequest(_)),
                "expected BadRequest for {candidate:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn validate_locus_id_segment_accepts_safe_identifiers() {
        let max_len = "z".repeat(MAX_LOCUS_ID_SEGMENT_BYTES);
        for candidate in ["locus-prime-01", "locus_child.2", max_len.as_str()] {
            assert_eq!(validate_locus_id_segment(candidate).unwrap(), candidate);
        }
    }

    #[test]
    fn is_safe_signal_pid_enforces_posix_boundaries() {
        assert!(!is_safe_signal_pid(0));
        assert!(!is_safe_signal_pid(1));
        assert!(!is_safe_signal_pid((i32::MAX as u32) + 1));
        assert!(!is_safe_signal_pid(u32::MAX));
        assert!(is_safe_signal_pid(2));
        assert!(is_safe_signal_pid(4242));
        assert!(is_safe_signal_pid(i32::MAX as u32));
    }

    #[test]
    fn map_noema_auth_error_maps_variants() {
        assert!(matches!(
            map_noema_auth_error(CoreError::NoemaCipherRejected("bad".into())),
            DaemonError::Forbidden(_)
        ));
        assert!(matches!(
            map_noema_auth_error(CoreError::NoemaLineage("lineage".into())),
            DaemonError::Forbidden(_)
        ));
        assert!(matches!(
            map_noema_auth_error(CoreError::NoemaCrypto("crypto".into())),
            DaemonError::BadRequest(_)
        ));
    }

    #[tokio::test]
    async fn insert_session_enforces_fifo_cap_and_updates_in_place() {
        let (_dir, node) = setup_test_node("aloc-").await;

        for idx in 0..MAX_ACTIVE_NSRP_SESSIONS {
            let sid = format!("sess-{idx:04}");
            let session = establish_test_session(&node, &sid);
            node.insert_session(session).await;
        }
        assert_eq!(node.sessions.read().await.len(), MAX_ACTIVE_NSRP_SESSIONS);
        assert!(node.sessions.read().await.contains_key("sess-0000"));

        let refreshed = establish_test_session(&node, "sess-0000");
        node.insert_session(refreshed).await;
        assert_eq!(node.sessions.read().await.len(), MAX_ACTIVE_NSRP_SESSIONS);
        assert!(node.sessions.read().await.contains_key("sess-0000"));
        assert!(node.sessions.read().await.contains_key("sess-0001"));

        let overflow_one = establish_test_session(&node, "sess-overflow-1");
        node.insert_session(overflow_one).await;
        {
            let sessions = node.sessions.read().await;
            assert_eq!(sessions.len(), MAX_ACTIVE_NSRP_SESSIONS);
            assert!(!sessions.contains_key("sess-0000"));
            assert!(sessions.contains_key("sess-0001"));
            assert!(sessions.contains_key("sess-overflow-1"));
        }

        let overflow_two = establish_test_session(&node, "sess-overflow-2");
        node.insert_session(overflow_two).await;
        {
            let sessions = node.sessions.read().await;
            assert_eq!(sessions.len(), MAX_ACTIVE_NSRP_SESSIONS);
            assert!(!sessions.contains_key("sess-0001"));
            assert!(sessions.contains_key("sess-0002"));
            assert!(sessions.contains_key("sess-overflow-2"));
        }
    }

    #[tokio::test]
    async fn concurrent_insert_session_respects_fifo_ceiling() {
        let (_dir, node) = setup_test_node("aloc-conc-").await;
        let mut handles = Vec::new();
        for idx in 0..(MAX_ACTIVE_NSRP_SESSIONS + 32) {
            let n = Arc::clone(&node);
            handles.push(tokio::spawn(async move {
                let s = establish_test_session(&n, &format!("conc-{idx:04}"));
                n.insert_session(s).await;
            }));
        }
        for h in handles {
            h.await.unwrap();
        }
        assert_eq!(node.sessions.read().await.len(), MAX_ACTIVE_NSRP_SESSIONS);
        assert_eq!(
            node.session_order.lock().await.len(),
            MAX_ACTIVE_NSRP_SESSIONS
        );
    }

    #[tokio::test]
    async fn retired_locus_rejects_handshake_and_envelope_and_reports_degraded() {
        let (_dir, node) = setup_test_node("aloc-ret-").await;
        let prefix = node.state.read().await.cognitive_prefix_hash.clone();
        let (mut sender, receiver) = establish_session_pair(&node, "sess-ret", &prefix);
        node.insert_session(receiver).await;

        let now = Utc::now().to_rfc3339();
        let (_init_state, init) = NoemaSessionInitiator::initiate_handshake(
            &node.keypair,
            HandshakeInitConfig {
                local_lineage_chain: node.lineage_chain.clone(),
                responder_locus_id: &node.locus_id,
                session_id: Some("sess-ret-hs"),
                fencing_epoch: 1,
                cognitive_prefix_hash: &prefix,
                hybrid_pq_kem_slot: None,
                root_ed25519_pk: node.root_ed25519_pk,
                min_revocation_epoch: 1,
                now_rfc3339: &now,
            },
        )
        .unwrap();
        let env = sender.seal(b"payload", &prefix, "lineage-1", 1).unwrap();

        {
            let mut st = node.state.write().await;
            st.role = LocusRole::Retired;
            st.healthy = false;
        }

        assert!(matches!(
            node.accept_handshake(&init, 1, 1).await,
            Err(DaemonError::Conflict(_))
        ));
        assert!(matches!(
            node.deliver_envelope(&env, 1).await,
            Err(DaemonError::Conflict(_))
        ));
        let (status, axum::Json(snap)) = locus_get_health(State(Arc::clone(&node))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(snap.status, "degraded");
        assert!(!snap.healthy);
    }

    #[tokio::test]
    async fn unknown_session_returns_forbidden_and_raw_payload_preserves_checkpoint() {
        let (_dir, node) = setup_test_node("aloc-unk-").await;
        let prefix = node.state.read().await.cognitive_prefix_hash.clone();
        let (mut sender, receiver) = establish_session_pair(&node, "sess-known", &prefix);

        let env_missing = sender
            .seal(b"hello-raw", &prefix, "lineage-raw", 1)
            .unwrap();
        assert!(matches!(
            node.deliver_envelope(&env_missing, 1).await,
            Err(DaemonError::Forbidden(_))
        ));
        let dummy_ckpt = NoemaCognitiveCheckpoint {
            checkpoint_id: "ckpt-1".to_string(),
            field_root_id: node.field_root_id.clone(),
            source_locus_id: node.locus_id.clone(),
            fencing_epoch: 1,
            cognitive_prefix_hash: prefix.clone(),
            captured_at: Utc::now().to_rfc3339(),
            memory_frame: animus_protocol::AiMemoryFrame {
                frame_id: "frame-1".to_string(),
                compiled_at: Utc::now().to_rfc3339(),
                max_bytes: 4096,
                used_bytes: 0,
                prefix_hash: prefix.clone(),
                slots: vec![],
                evicted_count: 0,
            },
            active_session_ids: vec![],
            causal_edges: vec![],
            skill_index: vec![],
            self_pr_runs: vec![],
        };
        assert!(matches!(
            node.seal_checkpoint_on_session("missing", &dummy_ckpt, false)
                .await,
            Err(DaemonError::Forbidden(_))
        ));
        assert!(matches!(
            node.open_checkpoint_on_session("missing", &env_missing, &prefix, 1)
                .await,
            Err(DaemonError::Forbidden(_))
        ));

        node.insert_session(receiver).await;
        let (ack, ckpt) = node.deliver_envelope(&env_missing, 1).await.unwrap();
        assert!(ack.accepted);
        assert!(ckpt.is_none());
        assert!(ack
            .decrypted_summary
            .as_deref()
            .unwrap()
            .contains("nsrp-verified 9 bytes"));
        assert!(node.state.read().await.last_checkpoint.is_none());
    }

    #[tokio::test]
    async fn shutdown_aborts_unresponsive_in_process_listener_after_drain_timeout() {
        let (_dir, node) = setup_test_node("aloc-sd-").await;

        let session = establish_test_session(&node, "sess-before-shutdown");
        node.insert_session(session).await;

        let (shutdown_tx, _shutdown_rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(std::future::pending::<()>());
        let abort_probe = task.abort_handle();
        node.process
            .lock()
            .await
            .replace(LocusProcessHandle::InProcessListener { shutdown_tx, task });

        node.shutdown().await;
        for _ in 0..50 {
            if abort_probe.is_finished() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        assert!(abort_probe.is_finished());
        assert_eq!(node.state.read().await.role, LocusRole::Retired);
        assert!(node.sessions.read().await.is_empty());
        assert!(node.session_order.lock().await.is_empty());
    }
}
