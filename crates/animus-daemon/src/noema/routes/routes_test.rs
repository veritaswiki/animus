use std::sync::Arc;

use animus_core::noema::{HandshakeInitConfig, NoemaSessionInitiator};
use animus_protocol::{
    Channel, ChannelSpec, GoalRunRequest, LocusRetireRequest, LocusRole, LocusSpawnRequest,
    MeshHostSummary, MeshTransportKind, ANIMUS_VERSION,
};
use axum::extract::State;
use axum::http::{header, Request};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use chrono::Utc;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use super::peer_resolve::{find_static_peer_endpoint, parse_toml_string_literal};
use super::{dispatch_locus_goal, get_noema_topology, post_noema_envelopes, post_noema_handshake};
use crate::crypto::verify_ed25519_b64url;
use crate::error::DaemonError;
use crate::state::DaemonState;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn copy_noema_root_identity(src_spec: &ChannelSpec, dst_spec: &ChannelSpec) -> TestResult {
    let dst_dir = animus_core::profile::noema_dir_for(dst_spec);
    std::fs::create_dir_all(&dst_dir)?;
    let src_file = animus_core::profile::noema_root_identity_file_for(src_spec);
    let dst_file = animus_core::profile::noema_root_identity_file_for(dst_spec);
    std::fs::copy(&src_file, &dst_file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dst_dir, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(&dst_file, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn init_test_daemon_state(
    prefix: &str,
) -> TestResult<(tempfile::TempDir, ChannelSpec, Arc<DaemonState>)> {
    let dir = tempfile::Builder::new().prefix(prefix).tempdir_in("/tmp")?;
    let spec = ChannelSpec::from_profile_dir(
        Channel::Dev,
        dir.path().join(Channel::Dev.profile_dir_name()),
    );
    animus_core::profile::init_profile(&spec, false)?;
    let cfg = animus_core::profile::load_profile(&spec)?.config;
    let state = DaemonState::new(spec.clone(), cfg, None)?;
    Ok((dir, spec, state))
}

#[test]
fn parse_toml_string_literal_valid_and_adversarial_cases() {
    assert_eq!(
        parse_toml_string_literal(r#""https://peer.example.com:8443""#).as_deref(),
        Some("https://peer.example.com:8443")
    );
    assert_eq!(
        parse_toml_string_literal(r#"  "peer-\"alpha\"" # comment "#).as_deref(),
        Some("peer-\"alpha\"")
    );
    assert_eq!(
        parse_toml_string_literal("'https://single.example.com:9000' # inline").as_deref(),
        Some("https://single.example.com:9000")
    );
    assert_eq!(parse_toml_string_literal("''").as_deref(), Some(""));
    assert_eq!(parse_toml_string_literal(r#""""#).as_deref(), Some(""));

    assert_eq!(parse_toml_string_literal(r#""unclosed"#), None);
    assert_eq!(parse_toml_string_literal("'unclosed"), None);
    assert_eq!(parse_toml_string_literal("'"), None);
    assert_eq!(parse_toml_string_literal(r#"""#), None);
    assert_eq!(parse_toml_string_literal(r#""bad\x41escape""#), None);
    assert_eq!(parse_toml_string_literal("https://bare.example.com"), None);
}

#[test]
fn find_static_peer_endpoint_handles_comments_priority_and_empty_endpoints() {
    let toml = r#"
# [[peers]]
# id = "commented-out"
# endpoint = "https://commented.example.com"

[other]
id = "peer-a"
endpoint = "https://wrong.example.com"

[[peers]] # empty endpoint must be skipped
id = "peer-a"
endpoint = "   "

[[peers]] # valid peer-a
id = 'peer-a' # inline comment
endpoint = 'https://a.example.com:7001' # direct

[[peers]]
id = "secondary"
endpoint = "https://secondary.example.com"

[[peers]]
id = "primary"
endpoint = "https://primary.example.com"
"#;

    assert_eq!(
        find_static_peer_endpoint(toml, &["commented-out".to_string()]),
        None
    );
    assert_eq!(
        find_static_peer_endpoint(toml, &["peer-a".to_string()]).as_deref(),
        Some("https://a.example.com:7001")
    );
    assert_eq!(
        find_static_peer_endpoint(toml, &["primary".to_string(), "secondary".to_string()])
            .as_deref(),
        Some("https://primary.example.com")
    );
    assert_eq!(find_static_peer_endpoint(toml, &[]), None);
}

#[tokio::test]
async fn get_noema_topology_and_dispatch_locus_goal_error_paths() -> TestResult {
    let (_dir, _spec, state) = init_test_daemon_state("nmr-")?;
    let snapshot = get_noema_topology(State(Arc::clone(&state))).await.0;
    let expected_prime = state.noema.prime_locus_id().await;
    assert_eq!(snapshot.prime_locus_id, expected_prime);
    assert!(snapshot
        .loci
        .iter()
        .any(|l| l.locus_id == expected_prime && l.role.is_active()));

    let goal_req: GoalRunRequest = serde_json::from_str(r#"{"goal":"test"}"#)?;
    let missing_err = dispatch_locus_goal(&state, "nonexistent-locus", goal_req.clone()).await;
    assert!(matches!(missing_err, Err(DaemonError::NotFound(_))));

    let spawned = state.noema.spawn_loci(LocusSpawnRequest::default()).await?;
    let target_id = spawned
        .spawned
        .first()
        .ok_or("missing spawned locus")?
        .locus_id
        .clone();
    state
        .noema
        .retire_locus(&target_id, LocusRetireRequest::default())
        .await?;

    let retired_err = dispatch_locus_goal(&state, &target_id, goal_req).await;
    assert!(matches!(retired_err, Err(DaemonError::Conflict(_))));

    state.noema.shutdown_all().await;
    Ok(())
}

#[tokio::test]
async fn zero_relay_direct_noema_handshake_and_sealed_envelope_delivery() -> TestResult {
    let (_dir_a, spec_a, state_a) = init_test_daemon_state("nma-")?;
    let dir_b = tempfile::Builder::new().prefix("nmb-").tempdir_in("/tmp")?;
    let spec_b = ChannelSpec::from_profile_dir(
        Channel::Dev,
        dir_b.path().join(Channel::Dev.profile_dir_name()),
    );
    animus_core::profile::init_profile(&spec_b, false)?;

    copy_noema_root_identity(&spec_a, &spec_b)?;
    let cfg_b = animus_core::profile::load_profile(&spec_b)?.config;
    let state_b = Arc::new(DaemonState::new(spec_b, cfg_b, None)?);

    assert!(state_a.noema.relay_sender().await.is_none());
    assert!(state_b.noema.relay_sender().await.is_none());

    let spawned_b = state_b
        .noema
        .spawn_loci(LocusSpawnRequest {
            count: 1,
            role: LocusRole::Fork,
            target_host_id: None,
            parent_locus_id: None,
            spawn_os_process: false,
            capabilities: None,
        })
        .await?;
    let peer_b_locus_id = spawned_b
        .spawned
        .first()
        .ok_or("missing spawned peer b locus")?
        .locus_id
        .clone();

    let shared_prefix = state_a
        .live_core_runtime()
        .compile_ai_memory_frame(None, None, None)?
        .prefix_hash;
    let prime_a_id = state_a.noema.prime_locus_id().await;
    state_a
        .noema
        .sync_cognitive_prefix_hash(Some(&prime_a_id), &shared_prefix)
        .await;
    state_b
        .noema
        .sync_cognitive_prefix_hash(Some(&peer_b_locus_id), &shared_prefix)
        .await;

    let captured_auth: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_mw = Arc::clone(&captured_auth);

    let router_b = Router::new()
        .route("/api/v1/noema/handshake", post(post_noema_handshake))
        .route("/api/v1/noema/envelopes", post(post_noema_envelopes))
        .layer(middleware::from_fn(
            move |req: Request<axum::body::Body>, next: Next| {
                let store = Arc::clone(&captured_mw);
                async move {
                    if let Some(auth) = req
                        .headers()
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                    {
                        store.lock().await.push(auth.to_string());
                    }
                    let resp: Response = next.run(req).await;
                    resp
                }
            },
        ))
        .with_state(Arc::clone(&state_b));

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let peer_b_addr = listener.local_addr()?;
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, router_b).await;
    });

    state_a
        .mesh
        .upsert_remote_host(MeshHostSummary {
            host_id: "peer-b-direct".to_string(),
            hostname: "peer-b.example.com".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            channel: Channel::Dev,
            version: ANIMUS_VERSION.to_string(),
            online: true,
            transport: MeshTransportKind::DirectA2a,
            endpoint_url: Some(format!("http://{peer_b_addr}")),
            last_seen_at: Utc::now().to_rfc3339(),
            agents: Vec::new(),
            active_session_count: 0,
        })
        .await;
    state_a
        .noema
        .upsert_remote_locus_host(peer_b_locus_id.clone(), "peer-b-direct".to_string())
        .await;

    let prime_a = state_a
        .noema
        .get_locus(&prime_a_id)
        .await
        .ok_or("missing prime_a locus")?;
    let session_id = "nsrp-direct-zero-relay-01";
    let now_init = Utc::now().to_rfc3339();
    let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
        &prime_a.keypair,
        HandshakeInitConfig {
            local_lineage_chain: prime_a.lineage_chain.clone(),
            responder_locus_id: &peer_b_locus_id,
            session_id: Some(session_id),
            fencing_epoch: state_a.noema.current_fencing_epoch().await,
            cognitive_prefix_hash: &shared_prefix,
            hybrid_pq_kem_slot: Some("ml-kem-768-reserved-v1"),
            root_ed25519_pk: state_a.noema.root_ed25519_public_key(),
            min_revocation_epoch: 1,
            now_rfc3339: &now_init,
        },
    )?;

    let Json(handshake_ack) =
        post_noema_handshake(State(Arc::clone(&state_a)), Json(init_msg)).await?;
    assert_eq!(handshake_ack.responder_locus_id, peer_b_locus_id);

    let now_complete = Utc::now().to_rfc3339();
    let established = initiator.complete_handshake(&handshake_ack, &now_complete)?;
    prime_a.insert_session(established).await;

    let checkpoint =
        state_a
            .live_core_runtime()
            .export_cognitive_checkpoint(&prime_a_id, 1, Vec::new())?;
    let sealed_envelope = prime_a
        .seal_checkpoint_on_session(session_id, &checkpoint, false)
        .await?;

    let Json(envelope_ack) =
        post_noema_envelopes(State(Arc::clone(&state_a)), Json(sealed_envelope)).await?;
    assert!(envelope_ack.accepted);
    assert!(!envelope_ack.relay_blind);
    assert_eq!(envelope_ack.receiver_locus_id, peer_b_locus_id);

    let auth_headers = captured_auth.lock().await.clone();
    assert_eq!(auth_headers.len(), 2);
    let peer_a_vk = state_a.identity.verifying_key();
    for header_val in &auth_headers {
        let token = header_val
            .strip_prefix("Bearer ")
            .ok_or("expected Bearer JWT")?;
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        assert!(verify_ed25519_b64url(
            &peer_a_vk,
            signing_input.as_bytes(),
            parts[2]
        )?);
    }

    let peer_b_node = state_b
        .noema
        .get_locus(&peer_b_locus_id)
        .await
        .ok_or("missing peer_b node")?;
    assert_eq!(peer_b_node.health_snapshot().await.ratchet_step, 1);

    server_task.abort();
    state_b.noema.shutdown_all().await;
    state_a.noema.shutdown_all().await;
    Ok(())
}
