use std::collections::HashMap;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::http::{header, Method};
use axum::response::Response;
use ed25519_dalek::VerifyingKey;
use tokio::sync::Mutex as AsyncMutex;

use crate::crypto::{verify_a2a_bearer_jwt, BoundedJtiReplayCache, MAX_JWT_REPLAY_JTI_ENTRIES};

use super::local_auth::extract_single_bearer_token;
use super::problem::{forbidden_problem, unauthorized_problem};
use super::HEADER_SEC_FETCH_SITE;

pub const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct UdsTransportVerified;

#[derive(Debug, Clone, Copy)]
pub struct PeerListenerVerified;

#[derive(Debug, Clone)]
pub struct PeerDirectSecurityConfig {
    pub peer_bind_addr: Option<String>,
    pub trusted_peers: HashMap<String, VerifyingKey>,
    pub expected_audience: Option<String>,
    pub replay_cache: Arc<AsyncMutex<BoundedJtiReplayCache>>,
}

impl Default for PeerDirectSecurityConfig {
    fn default() -> Self {
        Self {
            peer_bind_addr: None,
            trusted_peers: HashMap::new(),
            expected_audience: None,
            replay_cache: Arc::new(AsyncMutex::new(BoundedJtiReplayCache::new(
                MAX_JWT_REPLAY_JTI_ENTRIES,
            ))),
        }
    }
}

pub fn is_readonly_peer_agent_card_request(method: &Method, path: &str) -> bool {
    (method == Method::GET || method == Method::HEAD)
        && (path == "/.well-known/agent.json" || path == "/.well-known/agent-card.json")
}

pub fn is_authorized_peer_api_path(path: &str) -> bool {
    path == "/.well-known/agent.json"
        || path == "/.well-known/agent-card.json"
        || path == "/a2a"
        || path.starts_with("/a2a/")
        || path.starts_with("/api/v1/mesh/")
        || path.starts_with("/api/v1/noema/")
}

pub(crate) async fn enforce_peer_direct_request(
    mut req: Request,
    peer_policy: Option<Arc<PeerDirectSecurityConfig>>,
    host_str: Option<&str>,
    traceparent: &str,
) -> Result<Request, Response> {
    if req.headers().contains_key(header::ORIGIN)
        || req.headers().contains_key(&HEADER_SEC_FETCH_SITE)
    {
        return Err(forbidden_problem(
            "peer_browser_request_blocked",
            "rejected browser request carrying Origin or Sec-Fetch-Site on direct peer interface",
            traceparent,
        ));
    }

    let path = req.uri().path();
    if !is_authorized_peer_api_path(path) {
        return Err(forbidden_problem(
            "peer_path_forbidden",
            "requested path is not exposed on direct peer interface",
            traceparent,
        ));
    }

    if !is_readonly_peer_agent_card_request(req.method(), path) {
        let Some(policy) = peer_policy else {
            return Err(unauthorized_problem(
                "peer security policy unavailable",
                traceparent,
            ));
        };
        let Some(jwt) = extract_single_bearer_token(req.headers()).map(ToString::to_string) else {
            return Err(unauthorized_problem(
                "missing or malformed Ed25519 peer Bearer JWT",
                traceparent,
            ));
        };
        let (parts, body) = req.into_parts();
        let Ok(body_bytes) = to_bytes(body, MAX_HTTP_BODY_BYTES).await else {
            return Err(forbidden_problem(
                "peer_body_too_large",
                "peer request body exceeds maximum allowed size",
                traceparent,
            ));
        };
        let expected_aud = policy
            .expected_audience
            .clone()
            .unwrap_or_else(|| format!("http://{}", host_str.unwrap_or_default()));
        let mut replay_guard = policy.replay_cache.lock().await;
        let verified = match verify_a2a_bearer_jwt(
            &jwt,
            &policy.trusted_peers,
            &expected_aud,
            &body_bytes,
            &mut replay_guard,
        ) {
            Ok(claims) => claims,
            Err(err) => {
                return Err(unauthorized_problem(&err.to_string(), traceparent));
            }
        };
        drop(replay_guard);
        req = Request::from_parts(parts, Body::from(body_bytes));
        req.extensions_mut().insert(verified);
    }

    Ok(req)
}

#[cfg(test)]
mod tests {
    use animus_core::profile::init_profile;
    use animus_protocol::{Channel, ProfileConfig};
    use axum::http::StatusCode;
    use axum::middleware;
    use axum::routing::{get, post};
    use axum::{Extension, Router};
    use tempfile::tempdir;
    use tower::ServiceExt;

    use crate::crypto::DeviceIdentity;
    use crate::security_mw::security_and_trace_middleware;
    use crate::state::DaemonState;

    use super::*;

    #[tokio::test]
    async fn peer_direct_wall_blocks_browser_headers_disallowed_paths_and_enforces_jwt() {
        let dir = tempdir().unwrap();
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).unwrap();
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();

        let peer_identity = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
        let mut trusted = HashMap::new();
        trusted.insert("peer-alpha".to_string(), peer_identity.verifying_key());
        let peer_host = "192.168.50.10:17421";
        let policy = Arc::new(PeerDirectSecurityConfig {
            peer_bind_addr: Some(peer_host.to_string()),
            trusted_peers: trusted,
            expected_audience: Some(format!("http://{peer_host}")),
            replay_cache: Arc::new(AsyncMutex::new(BoundedJtiReplayCache::new(64))),
        });

        let app = Router::new()
            .route("/.well-known/agent.json", get(|| async { "card" }))
            .route("/a2a", post(|body: String| async move { body }))
            .route("/api/v1/mesh/dispatch", post(|| async { "ok" }))
            .route("/api/v1/sessions", get(|| async { "sessions" }))
            .layer(middleware::from_fn_with_state(
                Arc::clone(&state),
                security_and_trace_middleware,
            ))
            .layer(Extension(policy))
            .with_state(state);

        let browser_origin = Request::builder()
            .method(Method::GET)
            .uri("/.well-known/agent.json")
            .header(header::HOST, peer_host)
            .header(header::ORIGIN, "http://127.0.0.1:17420")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(browser_origin).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let browser_sfs = Request::builder()
            .method(Method::GET)
            .uri("/.well-known/agent.json")
            .header(header::HOST, peer_host)
            .header(&HEADER_SEC_FETCH_SITE, "same-origin")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(browser_sfs).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let card_ok = Request::builder()
            .method(Method::GET)
            .uri("/.well-known/agent.json")
            .header(header::HOST, peer_host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(card_ok).await.unwrap().status(),
            StatusCode::OK
        );

        let blocked_path = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/sessions")
            .header(header::HOST, peer_host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(blocked_path).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let body = r#"{"jsonrpc":"2.0","method":"message/send"}"#;
        let missing_jwt = Request::builder()
            .method(Method::POST)
            .uri("/a2a")
            .header(header::HOST, peer_host)
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(missing_jwt).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let jwt = peer_identity
            .sign_a2a_bearer_jwt(
                "peer-alpha",
                &format!("http://{peer_host}"),
                body.as_bytes(),
                60,
            )
            .unwrap();
        let valid_req = Request::builder()
            .method(Method::POST)
            .uri("/a2a")
            .header(header::HOST, peer_host)
            .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(valid_req).await.unwrap().status(),
            StatusCode::OK
        );

        let replay_req = Request::builder()
            .method(Method::POST)
            .uri("/a2a")
            .header(header::HOST, peer_host)
            .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(replay_req).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let tamper_jwt = peer_identity
            .sign_a2a_bearer_jwt(
                "peer-alpha",
                &format!("http://{peer_host}"),
                body.as_bytes(),
                60,
            )
            .unwrap();
        let tamper_req = Request::builder()
            .method(Method::POST)
            .uri("/a2a")
            .header(header::HOST, peer_host)
            .header(header::AUTHORIZATION, format!("Bearer {tamper_jwt}"))
            .body(Body::from(r#"{"tampered":true}"#))
            .unwrap();
        assert_eq!(
            app.oneshot(tamper_req).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
}
