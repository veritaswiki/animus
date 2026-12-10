#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::sync::Arc;

    use animus_core::profile::{init_profile, write_private_file};
    use animus_protocol::a2a::{
        extensions, Message, Part, PartContent, Role, SendMessageRequest, SendMessageResponse,
    };
    use animus_protocol::{
        AcpProviderKind, Channel, HubApprovalAttestation, HubApprovalAttestationPayload,
        MeshControlAction, MeshDispatchRequest, MeshDispatchStatus, MeshHostSummary,
        MeshTransportKind, ProfileConfig, TaskState, ANIMUS_VERSION,
    };
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::super::direct::{dispatch_direct_a2a_peer, validate_mesh_path_segment};
    use crate::a2a_client::A2aClient;
    use crate::crypto::{sha256_b64url, verify_ed25519_b64url, DeviceIdentity};
    use crate::error::DaemonError;
    use crate::server::start_dual_server;
    use crate::state::DaemonState;

    fn build_test_state() -> (tempfile::TempDir, Arc<DaemonState>) {
        let dir = tempdir().expect("create temp profile dir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init test profile");
        let state =
            DaemonState::new(spec, ProfileConfig::default(), None).expect("build daemon state");
        (dir, state)
    }

    #[test]
    fn validate_mesh_path_segment_allows_valid_and_rejects_traversal() {
        let max_len = "a".repeat(128);
        for valid in [
            "host-1",
            "node_01.prod",
            "sess-abc_123.v2",
            max_len.as_str(),
        ] {
            assert!(
                validate_mesh_path_segment("host_id", valid).is_ok(),
                "expected valid segment: {valid}"
            );
        }

        let too_long = "a".repeat(129);
        for invalid in [
            "",
            ".",
            "..",
            "../etc",
            "a..b",
            "host/evil",
            "host?x=1",
            "host#frag",
            "host name",
            too_long.as_str(),
        ] {
            let err = validate_mesh_path_segment("session_id", invalid)
                .expect_err("expected invalid segment to fail");
            assert!(
                matches!(err, DaemonError::BadRequest(_)),
                "expected BadRequest for '{invalid}', got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn zero_relay_loopback_direct_mesh_jwt_a2a_executor_and_peer_approvals() {
        let dir_a = tempfile::Builder::new()
            .prefix("zr-a-")
            .tempdir_in("/tmp")
            .expect("dir a");
        let spec_a = Channel::Dev.spec(dir_a.path());
        init_profile(&spec_a, false).expect("init a");
        let state_a = DaemonState::new(spec_a, ProfileConfig::default(), None).expect("state a");
        let srv_a = start_dual_server(Arc::clone(&state_a), "127.0.0.1:0")
            .await
            .expect("srv a");

        let dir_b = tempfile::Builder::new()
            .prefix("zr-b-")
            .tempdir_in("/tmp")
            .expect("dir b");
        let spec_b = Channel::Stable.spec(dir_b.path());
        init_profile(&spec_b, false).expect("init b");

        let bin_dir = tempfile::tempdir().expect("bin dir");
        let exec_script = bin_dir.path().join("exec-provider.sh");
        fs::write(&exec_script, "#!/bin/sh\nprintf 'REAL_EXEC:%s' \"$1\"\n").expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exec_script, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        let readonly_peer = DeviceIdentity::ephemeral(Channel::Dev).expect("readonly peer");
        let rogue_peer = DeviceIdentity::ephemeral(Channel::Dev).expect("rogue peer");
        let peers_toml = format!(
            "\n[[peers]]\nid = \"{}\"\nkey_id = \"{}\"\npublic_key_b64 = \"{}\"\ncapabilities = [\"dispatch\", \"approve\"]\nenabled = true\n\n[[peers]]\nid = \"peer-readonly\"\nkey_id = \"{}\"\npublic_key_b64 = \"{}\"\ncapabilities = [\"dispatch\"]\nenabled = true\n",
            state_a.harness_id,
            state_a.identity.key_id(),
            state_a.identity.public_key_b64url(),
            readonly_peer.key_id(),
            readonly_peer.public_key_b64url(),
        );
        let existing_cfg = fs::read_to_string(&spec_b.config_file).unwrap_or_default();
        write_private_file(&spec_b.config_file, &format!("{existing_cfg}{peers_toml}"))
            .expect("write peers toml");

        let mut cfg_b = ProfileConfig::default();
        cfg_b.a2a.enabled = false;
        cfg_b.acp.default_provider = AcpProviderKind::Custom;
        cfg_b.acp.custom_providers =
            BTreeMap::from([("custom".to_string(), exec_script.display().to_string())]);
        let state_b = DaemonState::new(spec_b, cfg_b, None).expect("state b");
        let srv_b = start_dual_server(Arc::clone(&state_b), "127.0.0.1:0")
            .await
            .expect("srv b");
        let url_b = format!("http://{}", srv_b.http_addr);

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let spy_addr = listener.local_addr().expect("spy addr");
        let expected_vk = state_a.identity.verifying_key();
        let expected_iss = format!("harness:{}", state_a.harness_id);
        let spy_task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut raw_bytes = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                let n = socket.read(&mut tmp).await.expect("read");
                assert!(n > 0);
                raw_bytes.extend_from_slice(&tmp[..n]);
                if let Some(pos) = raw_bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
            };
            let head = String::from_utf8_lossy(&raw_bytes[..header_end]).into_owned();
            let content_len = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            while raw_bytes.len() < header_end + 4 + content_len {
                let n = socket.read(&mut tmp).await.expect("read body");
                if n == 0 {
                    break;
                }
                raw_bytes.extend_from_slice(&tmp[..n]);
            }
            let body =
                String::from_utf8_lossy(&raw_bytes[header_end + 4..header_end + 4 + content_len])
                    .into_owned();
            let auth_line = head
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                .expect("authorization header present");
            let token = auth_line
                .split_once(':')
                .map(|(_, v)| v.trim())
                .and_then(|v| v.strip_prefix("Bearer "))
                .expect("bearer jwt");
            let parts: Vec<&str> = token.split('.').collect();
            assert_eq!(parts.len(), 3);
            let signing_input = format!("{}.{}", parts[0], parts[1]);
            assert!(
                verify_ed25519_b64url(&expected_vk, signing_input.as_bytes(), parts[2])
                    .expect("verify jwt")
            );
            let claims: serde_json::Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).expect("decode claims"))
                    .expect("json claims");
            assert_eq!(claims["iss"], expected_iss);
            assert_eq!(claims["b256"], sha256_b64url(body.as_bytes()));

            let resp_body = serde_json::json!({
                "dispatchId": "disp-spy-1",
                "hostId": "spy-peer",
                "agentId": "spy-peer:custom",
                "provider": "custom",
                "sessionId": "sess-spy-1",
                "status": "completed",
                "reply": "SPY_OK",
                "genuiCards": [],
                "latencyMs": 1
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        });

        let spy_peer = MeshHostSummary {
            host_id: "spy-peer".to_string(),
            hostname: "spy".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            channel: Channel::Dev,
            version: ANIMUS_VERSION.to_string(),
            online: true,
            transport: MeshTransportKind::DirectA2a,
            endpoint_url: Some(format!("http://{spy_addr}")),
            last_seen_at: "2026-01-01T00:00:00Z".to_string(),
            agents: Vec::new(),
            active_session_count: 0,
        };
        let spy_req = MeshDispatchRequest {
            target_host_id: "spy-peer".to_string(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("jwt-bound-payload".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        };
        let spy_resp = dispatch_direct_a2a_peer(&state_a, &spy_peer, &spy_req, None, false)
            .await
            .expect("spy dispatch");
        assert_eq!(spy_resp.reply.as_deref(), Some("SPY_OK"));
        spy_task.await.expect("spy assertions");

        let mut peer_b = state_b.mesh.local_host_summary(&state_b).await;
        peer_b.transport = MeshTransportKind::DirectA2a;
        peer_b.endpoint_url = Some(url_b.clone());
        let direct_req = MeshDispatchRequest {
            target_host_id: state_b.harness_id.clone(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("hello-zero-relay".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        };
        let direct_resp = dispatch_direct_a2a_peer(&state_a, &peer_b, &direct_req, None, false)
            .await
            .expect("direct mesh dispatch");
        assert_eq!(direct_resp.status, MeshDispatchStatus::Completed);
        assert_eq!(
            direct_resp.reply.as_deref(),
            Some("REAL_EXEC:hello-zero-relay")
        );

        let a2a =
            A2aClient::new().with_identity(state_a.harness_id.clone(), state_a.identity.clone());
        let a2a_req = SendMessageRequest {
            tenant: Some(state_b.harness_id.clone()),
            message: Message {
                message_id: "msg-zr-1".to_string(),
                context_id: Some("ctx-zr-1".to_string()),
                task_id: None,
                role: Role::User,
                parts: vec![Part::text("from-a2a-executor")],
                metadata: None,
                extensions: vec![extensions::GENUI_V1.to_string()],
                reference_task_ids: Vec::new(),
            },
            configuration: None,
            metadata: None,
        };
        let SendMessageResponse::Task(exec_task) = a2a
            .send_message_http(&url_b, &a2a_req)
            .await
            .expect("a2a send_message")
        else {
            panic!("expected Task");
        };
        assert_eq!(exec_task.status.state, TaskState::Completed);
        let agent_text = exec_task
            .status
            .message
            .as_ref()
            .and_then(|m| {
                m.parts.iter().find_map(|p| match &p.content {
                    PartContent::Text(t) => Some(t.as_str()),
                    _ => None,
                })
            })
            .unwrap_or("");
        assert_eq!(agent_text, "REAL_EXEC:from-a2a-executor");

        assert!(state_b.relay_status.read().await.hub_pub_key_b64.is_none());
        let guarded_req = SendMessageRequest {
            tenant: None,
            message: Message {
                message_id: "msg-zr-guard-1".to_string(),
                context_id: Some("ctx-zr-guard".to_string()),
                task_id: None,
                role: Role::User,
                parts: vec![Part::data(
                    serde_json::json!({
                        "requireApproval": true,
                        "action": "evolution.apply_diff",
                        "summary": "Zero-relay peer approval",
                        "diff": "+allow_peer = true"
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
        let SendMessageResponse::Task(paused) = a2a
            .send_message_http(&url_b, &guarded_req)
            .await
            .expect("guarded challenge")
        else {
            panic!("expected INPUT_REQUIRED task");
        };
        assert_eq!(paused.status.state, TaskState::InputRequired);
        let chal = match &paused.status.message.as_ref().expect("chal msg").parts[0].content {
            PartContent::Data(v) => v.clone(),
            _ => panic!("expected challenge data"),
        };
        let approval_id = chal["approvalId"].as_str().expect("approvalId").to_string();
        let diff_sha = chal["diffSha256"].as_str().expect("diffSha256").to_string();
        let nonce = chal["nonce"].as_str().expect("nonce").to_string();

        let sign_att = |signer: &DeviceIdentity, key_id: &str, approver_sub: &str| {
            let mut att = HubApprovalAttestation {
                payload: HubApprovalAttestationPayload {
                    approval_id: approval_id.clone(),
                    task_id: paused.id.clone(),
                    diff_sha256: diff_sha.clone(),
                    decision: "approve".to_string(),
                    approver_sub: approver_sub.to_string(),
                    nonce: nonce.clone(),
                    issued_at: chrono::Utc::now()
                        .format("%Y-%m-%dT%H:%M:%S.000Z")
                        .to_string(),
                    expires_at: (chrono::Utc::now() + chrono::Duration::seconds(300))
                        .format("%Y-%m-%dT%H:%M:%S.000Z")
                        .to_string(),
                },
                key_id: key_id.to_string(),
                alg: "EdDSA".to_string(),
                signature: String::new(),
            };
            att.signature = signer.sign_b64url(&att.canonical_signing_bytes());
            att
        };

        let make_resume = |att: Option<HubApprovalAttestation>| SendMessageRequest {
            tenant: None,
            message: Message {
                message_id: format!("msg-res-{}", uuid::Uuid::new_v4().simple()),
                context_id: paused.context_id.clone(),
                task_id: Some(paused.id.clone()),
                role: Role::User,
                parts: vec![Part::data(
                    serde_json::json!({
                        "approvalId": approval_id,
                        "decision": "approve",
                        "diffSha256": diff_sha,
                        "nonce": nonce,
                        "attestation": att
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

        assert!(a2a
            .send_message_http(&url_b, &make_resume(None))
            .await
            .is_err());

        let readonly_att = sign_att(&readonly_peer, readonly_peer.key_id(), "peer-readonly");
        assert!(a2a
            .send_message_http(&url_b, &make_resume(Some(readonly_att)))
            .await
            .is_err());

        let forged_att = sign_att(&rogue_peer, state_a.identity.key_id(), &state_a.harness_id);
        assert!(a2a
            .send_message_http(&url_b, &make_resume(Some(forged_att)))
            .await
            .is_err());

        let valid_att = sign_att(
            &state_a.identity,
            state_a.identity.key_id(),
            &state_a.harness_id,
        );
        let SendMessageResponse::Task(resumed) = a2a
            .send_message_http(&url_b, &make_resume(Some(valid_att)))
            .await
            .expect("authorized peer approval should succeed")
        else {
            panic!("expected completed task");
        };
        assert_eq!(resumed.status.state, TaskState::Completed);

        srv_a.shutdown().await;
        srv_b.shutdown().await;
    }

    #[tokio::test]
    async fn direct_mesh_rejects_replayed_and_tampered_bearer_jwt_fail_closed() {
        use std::collections::HashMap;

        use axum::body::Body;
        use axum::http::{header, Request, StatusCode};
        use axum::routing::post;
        use axum::{middleware, Extension, Router};
        use tokio::sync::Mutex as AsyncMutex;
        use tower::ServiceExt;

        use crate::crypto::{BoundedJtiReplayCache, MAX_JWT_REPLAY_JTI_ENTRIES};
        use crate::security_mw::{
            security_and_trace_middleware, PeerDirectSecurityConfig, PeerListenerVerified,
        };

        let (_dir_a, state_a) = build_test_state();
        let (_dir_b, state_b) = build_test_state();
        let mut trusted_peers = HashMap::new();
        trusted_peers.insert(state_a.harness_id.clone(), state_a.identity.verifying_key());

        let expected_aud = "http://127.0.0.1:17421/api/v1/mesh/dispatch";
        let peer_cfg = Arc::new(PeerDirectSecurityConfig {
            peer_bind_addr: Some("127.0.0.1:17421".to_string()),
            trusted_peers,
            expected_audience: Some(expected_aud.to_string()),
            replay_cache: Arc::new(AsyncMutex::new(BoundedJtiReplayCache::new(
                MAX_JWT_REPLAY_JTI_ENTRIES,
            ))),
        });

        let app = Router::new()
            .route("/api/v1/mesh/dispatch", post(|| async { StatusCode::OK }))
            .layer(middleware::from_fn_with_state(
                Arc::clone(&state_b),
                security_and_trace_middleware,
            ))
            .layer(Extension(PeerListenerVerified))
            .layer(Extension(peer_cfg));

        let req_payload = MeshDispatchRequest {
            target_host_id: state_b.harness_id.clone(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("ping".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        };
        let body_bytes = serde_json::to_vec(&req_payload).unwrap();
        let valid_jwt = state_a
            .identity
            .sign_a2a_bearer_jwt(&state_a.harness_id, expected_aud, &body_bytes, 60)
            .unwrap();

        let mk_req = |jwt: &str, body: Vec<u8>| {
            Request::builder()
                .method("POST")
                .uri("/api/v1/mesh/dispatch")
                .header(header::HOST, "127.0.0.1:17421")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .body(Body::from(body))
                .unwrap()
        };

        let ok_resp = app
            .clone()
            .oneshot(mk_req(&valid_jwt, body_bytes.clone()))
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);

        let replay_resp = app
            .clone()
            .oneshot(mk_req(&valid_jwt, body_bytes.clone()))
            .await
            .unwrap();
        assert_eq!(replay_resp.status(), StatusCode::UNAUTHORIZED);

        let fresh_jwt = state_a
            .identity
            .sign_a2a_bearer_jwt(&state_a.harness_id, expected_aud, &body_bytes, 60)
            .unwrap();
        let mut tampered_payload = req_payload;
        tampered_payload.prompt = Some("tampered-body".to_string());
        let tampered_bytes = serde_json::to_vec(&tampered_payload).unwrap();

        let tampered_resp = app
            .oneshot(mk_req(&fresh_jwt, tampered_bytes))
            .await
            .unwrap();
        assert_eq!(tampered_resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn direct_mesh_rejects_missing_endpoint_and_traversal_segments_before_network() {
        let (_dir, state) = build_test_state();
        let base_req = MeshDispatchRequest {
            target_host_id: "peer-valid-1".to_string(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: Some("sess-valid-1".to_string()),
            action: MeshControlAction::Prompt,
            prompt: Some("status".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        };
        let mk_peer = |host_id: &str, endpoint_url: Option<&str>| MeshHostSummary {
            host_id: host_id.to_string(),
            hostname: "node".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            channel: Channel::Dev,
            version: ANIMUS_VERSION.to_string(),
            online: true,
            transport: MeshTransportKind::DirectA2a,
            endpoint_url: endpoint_url.map(ToString::to_string),
            last_seen_at: "2026-01-01T00:00:00Z".to_string(),
            agents: Vec::new(),
            active_session_count: 0,
        };

        assert!(matches!(
            dispatch_direct_a2a_peer(
                &state,
                &mk_peer("peer-valid-1", None),
                &base_req,
                None,
                false
            )
            .await,
            Err(DaemonError::ServiceUnavailable(_))
        ));
        assert!(matches!(
            dispatch_direct_a2a_peer(
                &state,
                &mk_peer("peer-valid-1", Some("   \t\n  ")),
                &base_req,
                None,
                false
            )
            .await,
            Err(DaemonError::ServiceUnavailable(_))
        ));

        for bad_host in ["../evil", "peer/evil", "peer?inject=1", "peer#frag"] {
            assert!(matches!(
                dispatch_direct_a2a_peer(
                    &state,
                    &mk_peer(bad_host, Some("http://127.0.0.1:1")),
                    &base_req,
                    None,
                    true
                )
                .await,
                Err(DaemonError::BadRequest(_))
            ));
        }

        let valid_peer = mk_peer("peer-valid-1", Some("http://127.0.0.1:1"));
        for bad_sid in ["../evil", "sess/evil", "sess?inject=1", "sess%2e%2e"] {
            let mut bad_req = base_req.clone();
            bad_req.session_id = Some(bad_sid.to_string());
            assert!(matches!(
                dispatch_direct_a2a_peer(&state, &valid_peer, &bad_req, None, true).await,
                Err(DaemonError::BadRequest(_))
            ));
        }
    }
}
