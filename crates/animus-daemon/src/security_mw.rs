use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use animus_core::resilience::RequestPriority;
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ed25519_dalek::VerifyingKey;
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

use crate::crypto::{verify_a2a_bearer_jwt, BoundedJtiReplayCache, MAX_JWT_REPLAY_JTI_ENTRIES};
use crate::state::DaemonState;

pub const HEADER_TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");
const HEADER_SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
const HEADER_PERMISSIONS_POLICY: HeaderName = HeaderName::from_static("permissions-policy");

pub const ENV_ANIMUS_LOCAL_AUTH_REQUIRED: &str = "ANIMUS_LOCAL_AUTH_REQUIRED";
pub const LOCAL_AUTH_COOKIE_NAME: &str = "animus_local_token";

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

pub fn parse_local_auth_required_value(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
    })
}

pub fn is_local_auth_required_env() -> bool {
    let val = std::env::var(ENV_ANIMUS_LOCAL_AUTH_REQUIRED).ok();
    parse_local_auth_required_value(val.as_deref())
}

pub fn is_local_auth_exempt_path(path: &str) -> bool {
    path == "/healthz"
        || path == "/.well-known/agent-card.json"
        || path == "/.well-known/agent.json"
}

pub fn is_local_auth_exempt_request(method: &Method, path: &str) -> bool {
    is_local_auth_exempt_path(path)
        || ((method == Method::GET || method == Method::HEAD)
            && crate::web_ui::is_embedded_asset_path(path))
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

pub fn is_peer_bind_host(host: &str, peer_bind_addr: Option<&str>) -> bool {
    let Some(raw_bind) = peer_bind_addr.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(bind_addr) = raw_bind.parse::<SocketAddr>() else {
        return false;
    };
    if bind_addr.ip().is_loopback() || bind_addr.ip().is_unspecified() || bind_addr.port() == 0 {
        return false;
    }
    let trimmed_host = host.trim();
    if trimmed_host.is_empty() {
        return false;
    }
    if let Ok(req_addr) = trimmed_host.parse::<SocketAddr>() {
        return req_addr == bind_addr;
    }
    if matches!(bind_addr.port(), 80 | 443) {
        let stripped = trimmed_host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed_host);
        if let Ok(req_ip) = stripped.parse::<std::net::IpAddr>() {
            return req_ip == bind_addr.ip();
        }
    }
    false
}

fn extract_single_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut auth_iter = headers.get_all(header::AUTHORIZATION).iter();
    let (Some(auth_val), None) = (auth_iter.next(), auth_iter.next()) else {
        return None;
    };
    let raw = auth_val.to_str().ok()?;
    let mut parts = raw.trim().splitn(2, char::is_whitespace);
    let scheme = parts.next()?;
    let token = parts.next().map(str::trim)?;
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() {
        Some(token)
    } else {
        None
    }
}

pub fn verify_local_auth_cookie(headers: &HeaderMap, expected_token: &str) -> bool {
    if expected_token.is_empty() {
        return false;
    }
    for cookie_val in headers.get_all(header::COOKIE) {
        let Ok(raw) = cookie_val.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            if name.trim() == LOCAL_AUTH_COOKIE_NAME
                && constant_time_eq(value.trim().as_bytes(), expected_token.as_bytes())
            {
                return true;
            }
        }
    }
    false
}

pub fn verify_local_auth_credentials(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    expected_token: &str,
) -> bool {
    if verify_bearer_token(headers, expected_token) {
        return true;
    }
    if method == Method::GET && path == "/api/v1/events" && is_same_origin_cookie_request(headers) {
        return verify_local_auth_cookie(headers, expected_token);
    }
    false
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let rest = match origin
        .trim()
        .strip_prefix("http://")
        .or_else(|| origin.trim().strip_prefix("https://"))
    {
        Some(r) => r,
        None => return false,
    };
    rest.eq_ignore_ascii_case(host.trim())
}

pub fn is_same_origin_cookie_request(headers: &HeaderMap) -> bool {
    for sfs_val in headers.get_all(&HEADER_SEC_FETCH_SITE) {
        let Ok(sfs) = sfs_val.to_str() else {
            return false;
        };
        let norm = sfs.trim();
        if !(norm.eq_ignore_ascii_case("same-origin") || norm.eq_ignore_ascii_case("none")) {
            return false;
        }
    }
    if let Some(origin_val) = headers.get(header::ORIGIN) {
        let (Ok(origin), Some(Ok(host))) = (
            origin_val.to_str(),
            headers.get(header::HOST).map(|h| h.to_str()),
        ) else {
            return false;
        };
        if !origin_matches_host(origin, host) {
            return false;
        }
    }
    true
}

pub use animus_protocol::security::constant_time_eq;

pub fn verify_bearer_token(headers: &HeaderMap, expected_token: &str) -> bool {
    if expected_token.is_empty() {
        return false;
    }
    extract_single_bearer_token(headers)
        .is_some_and(|token| constant_time_eq(token.as_bytes(), expected_token.as_bytes()))
}

fn split_host_port_valid(trimmed: &str) -> Option<&str> {
    let (hostname, port_valid) = match trimmed.rsplit_once(':') {
        Some((h, p)) => (h, !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        None => (trimmed, true),
    };
    if port_valid {
        Some(hostname)
    } else {
        None
    }
}

pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let Some(addr) = rest.get(..end) else {
                return false;
            };
            let Some(port_part) = rest.get(end + 1..) else {
                return false;
            };
            let valid_port = port_part.is_empty()
                || port_part
                    .strip_prefix(':')
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
            return addr == "::1" && valid_port;
        }
        return false;
    }
    let Some(hostname) = split_host_port_valid(trimmed) else {
        return false;
    };
    hostname.eq_ignore_ascii_case("localhost") || hostname == "127.0.0.1"
}

pub fn is_allowed_host(host: &str, is_uds: bool) -> bool {
    if is_loopback_host(host) {
        return true;
    }
    if !is_uds {
        return false;
    }
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.starts_with('[') {
        return false;
    }
    split_host_port_valid(trimmed)
        .is_some_and(|hostname| hostname.eq_ignore_ascii_case("animus.local"))
}

pub fn is_allowed_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    let rest = match trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    {
        Some(r) => r,
        None => return false,
    };
    if rest.contains('/') || rest.contains('@') || rest.contains('?') || rest.contains('#') {
        return false;
    }
    is_loopback_host(rest)
}

pub fn classify_request_priority(path: &str) -> RequestPriority {
    if matches!(
        path,
        "/healthz" | "/readyz" | "/api/v1/health" | "/api/v1/metrics" | "/api/v1/approvals"
    ) || path.starts_with("/api/v1/approvals/")
        || (path.starts_with("/api/v1/sessions/") && path.ends_with("/cancel"))
    {
        return RequestPriority::Critical;
    }
    if path.starts_with("/api/v1/evolve/")
        || path == "/api/v1/noema/mitosis"
        || path == "/api/v1/field/mitosis"
    {
        return RequestPriority::Bulk;
    }
    if path.starts_with("/api/v1/memory/") {
        return RequestPriority::Background;
    }
    RequestPriority::Interactive
}

fn is_long_lived_sse_path(path: &str) -> bool {
    path == "/api/v1/events" || path == "/message:stream"
}

pub fn is_valid_traceparent(value: &str) -> bool {
    let mut parts = value.trim().split('-');
    let (Some(ver), Some(trace_id), Some(parent_id), Some(flags), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    ver == "00"
        && trace_id.len() == 32
        && parent_id.len() == 16
        && flags.len() == 2
        && trace_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && parent_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && flags
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && trace_id.bytes().any(|b| b != b'0')
        && parent_id.bytes().any(|b| b != b'0')
}

pub fn generate_traceparent() -> String {
    let trace_id = Uuid::new_v4().simple().to_string();
    let span_full = Uuid::new_v4().simple().to_string();
    let span_id = span_full.get(..16).unwrap_or(span_full.as_str());
    format!("00-{trace_id}-{span_id}-01")
}

fn forbidden_problem(code: &str, detail: &str, traceparent: &str) -> Response {
    let body = serde_json::json!({
        "type": format!("https://animus.wiki/problems/{code}"),
        "title": "Forbidden",
        "status": 403,
        "detail": detail,
        "traceparent": traceparent,
        "error": {
            "code": code,
            "message": detail,
        }
    });
    let mut resp = (StatusCode::FORBIDDEN, axum::Json(body)).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    attach_standard_headers(resp.headers_mut(), traceparent);
    resp
}

fn unauthorized_problem(detail: &str, traceparent: &str) -> Response {
    let body = serde_json::json!({
        "type": "https://animus.wiki/problems/unauthorized",
        "title": "Unauthorized",
        "status": 401,
        "detail": detail,
        "traceparent": traceparent,
        "error": {
            "code": "unauthorized",
            "message": detail,
        }
    });
    let mut resp = (StatusCode::UNAUTHORIZED, axum::Json(body)).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    resp.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Bearer realm=\"animus-daemon\""),
    );
    attach_standard_headers(resp.headers_mut(), traceparent);
    resp
}

fn service_unavailable_problem(detail: &str, traceparent: &str) -> Response {
    let body = serde_json::json!({
        "type": "https://animus.wiki/problems/service_overloaded",
        "title": "Service Unavailable",
        "status": 503,
        "detail": detail,
        "traceparent": traceparent,
        "error": {
            "code": "service_overloaded",
            "message": detail,
        }
    });
    let mut resp = (StatusCode::SERVICE_UNAVAILABLE, axum::Json(body)).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    resp.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    attach_standard_headers(resp.headers_mut(), traceparent);
    resp
}

fn attach_standard_headers(headers: &mut axum::http::HeaderMap, traceparent: &str) {
    headers
        .entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("nosniff"));
    headers
        .entry(header::X_FRAME_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("DENY"));
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert_with(|| HeaderValue::from_static("no-referrer"));
    headers
        .entry(HEADER_PERMISSIONS_POLICY)
        .or_insert_with(|| HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));
    if let Ok(val) = HeaderValue::from_str(traceparent) {
        headers.insert(HEADER_TRACEPARENT, val);
    }
}

pub async fn security_and_trace_middleware(
    State(state): State<Arc<DaemonState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let traceparent = req
        .headers()
        .get(&HEADER_TRACEPARENT)
        .and_then(|v| v.to_str().ok())
        .filter(|v| is_valid_traceparent(v))
        .map(|v| v.trim().to_string())
        .unwrap_or_else(generate_traceparent);

    let is_uds = req.extensions().get::<UdsTransportVerified>().is_some();
    let is_peer_listener = req.extensions().get::<PeerListenerVerified>().is_some();
    let peer_policy = req
        .extensions()
        .get::<Arc<PeerDirectSecurityConfig>>()
        .cloned();

    let mut host_iter = req.headers().get_all(header::HOST).iter();
    let host_str = match (host_iter.next(), host_iter.next()) {
        (Some(host_val), None) => match host_val.to_str() {
            Ok(h) => Some(h.trim().to_string()),
            Err(_) => {
                return forbidden_problem(
                    "dns_rebinding_blocked",
                    "rejected non-UTF8 Host header",
                    &traceparent,
                );
            }
        },
        (None, None) => None,
        _ => {
            return forbidden_problem(
                "dns_rebinding_blocked",
                "rejected duplicate Host header",
                &traceparent,
            );
        }
    };

    let is_local_allowed = !is_peer_listener
        && match host_str.as_deref() {
            Some(h) => is_allowed_host(h, is_uds),
            None => is_uds,
        };
    let is_peer_direct = !is_local_allowed
        && !is_uds
        && host_str.as_deref().is_some_and(|h| {
            peer_policy.as_deref().is_some_and(|p| {
                if is_peer_listener {
                    p.peer_bind_addr
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|addr| h.eq_ignore_ascii_case(addr))
                } else {
                    is_peer_bind_host(h, p.peer_bind_addr.as_deref())
                }
            })
        });

    if !is_local_allowed && !is_peer_direct {
        return forbidden_problem(
            "dns_rebinding_blocked",
            "rejected missing, duplicate, or non-loopback Host header on local daemon interface",
            &traceparent,
        );
    }

    if is_peer_direct {
        if req.headers().contains_key(header::ORIGIN)
            || req.headers().contains_key(&HEADER_SEC_FETCH_SITE)
        {
            return forbidden_problem(
                "peer_browser_request_blocked",
                "rejected browser request carrying Origin or Sec-Fetch-Site on direct peer interface",
                &traceparent,
            );
        }

        let path = req.uri().path();
        if !is_authorized_peer_api_path(path) {
            return forbidden_problem(
                "peer_path_forbidden",
                "requested path is not exposed on direct peer interface",
                &traceparent,
            );
        }

        if !is_readonly_peer_agent_card_request(req.method(), path) {
            let Some(policy) = peer_policy else {
                return unauthorized_problem("peer security policy unavailable", &traceparent);
            };
            let Some(jwt) = extract_single_bearer_token(req.headers()).map(ToString::to_string)
            else {
                return unauthorized_problem(
                    "missing or malformed Ed25519 peer Bearer JWT",
                    &traceparent,
                );
            };
            let (parts, body) = req.into_parts();
            let Ok(body_bytes) = to_bytes(body, MAX_HTTP_BODY_BYTES).await else {
                return forbidden_problem(
                    "peer_body_too_large",
                    "peer request body exceeds maximum allowed size",
                    &traceparent,
                );
            };
            let expected_aud = policy
                .expected_audience
                .clone()
                .unwrap_or_else(|| format!("http://{}", host_str.as_deref().unwrap_or_default()));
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
                    return unauthorized_problem(&err.to_string(), &traceparent);
                }
            };
            drop(replay_guard);
            req = Request::from_parts(parts, Body::from(body_bytes));
            req.extensions_mut().insert(verified);
        }
    } else {
        let mut origin_iter = req.headers().get_all(header::ORIGIN).iter();
        let origin_ok = match (origin_iter.next(), origin_iter.next()) {
            (None, None) => true,
            (Some(origin_val), None) => origin_val.to_str().ok().is_some_and(is_allowed_origin),
            _ => false,
        };
        if !origin_ok {
            return forbidden_problem(
                "cross_origin_blocked",
                "rejected duplicate or cross-origin browser request to local daemon interface",
                &traceparent,
            );
        }

        for sfs_val in req.headers().get_all(&HEADER_SEC_FETCH_SITE) {
            let blocked = match sfs_val.to_str() {
                Ok(sfs) => sfs.trim().eq_ignore_ascii_case("cross-site"),
                Err(_) => true,
            };
            if blocked {
                return forbidden_problem(
                    "cross_site_fetch_blocked",
                    "rejected Sec-Fetch-Site: cross-site request to local daemon interface",
                    &traceparent,
                );
            }
        }

        if !is_uds
            && state.is_local_auth_required()
            && !is_local_auth_exempt_request(req.method(), req.uri().path())
            && !verify_local_auth_credentials(
                req.method(),
                req.uri().path(),
                req.headers(),
                &state.local_auth_token,
            )
        {
            return unauthorized_problem(
                "missing or invalid per-boot Bearer token (read from <profile>/run/daemon.token)",
                &traceparent,
            );
        }
    }

    if let Ok(val) = HeaderValue::from_str(&traceparent) {
        req.headers_mut().insert(HEADER_TRACEPARENT, val);
    }

    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let mut permit = if is_long_lived_sse_path(&path) {
        None
    } else {
        let priority = classify_request_priority(&path);
        match state.adaptive_limiter.try_acquire(priority) {
            Ok(p) => Some(p),
            Err(_) => {
                return service_unavailable_problem(
                    "daemon adaptive concurrency limit reached; retry shortly",
                    &traceparent,
                );
            }
        }
    };

    let started = Instant::now();
    let span = tracing::info_span!(
        "http_req",
        traceparent = %traceparent,
        method = %method,
        path = %path,
    );
    let mut resp = tracing::Instrument::instrument(next.run(req), span).await;
    if resp.status().is_server_error() {
        if let Some(ref mut p) = permit {
            p.mark_overload();
        }
    }
    let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    state.latency_histogram.record_us(elapsed_us.max(1));
    attach_standard_headers(resp.headers_mut(), &traceparent);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_validation_blocks_dns_rebinding() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.0.1:17420"));
        assert!(is_loopback_host("localhost:17421"));
        assert!(is_loopback_host("LOCALHOST"));
        assert!(is_loopback_host("[::1]:17420"));
        assert!(is_loopback_host("[::1]"));
        assert!(!is_loopback_host("evil.attacker.com:17420"));
        assert!(!is_loopback_host("127.0.0.1.evil.com"));
        assert!(!is_loopback_host("192.168.1.10:17420"));
        assert!(!is_loopback_host(""));
    }

    #[test]
    fn origin_validation_blocks_external_browsers() {
        assert!(is_allowed_origin("http://127.0.0.1:17420"));
        assert!(is_allowed_origin("http://localhost:3000"));
        assert!(is_allowed_origin("https://[::1]:8443"));
        assert!(!is_allowed_origin("https://example.com"));
        assert!(!is_allowed_origin("http://127.0.0.1@example.com"));
        assert!(!is_allowed_origin("null"));
    }

    #[test]
    fn traceparent_generation_and_validation_match_w3c_spec() {
        let generated = generate_traceparent();
        assert!(is_valid_traceparent(&generated));
        assert!(is_valid_traceparent(
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
        ));
        assert!(!is_valid_traceparent(
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01"
        ));
        assert!(!is_valid_traceparent("invalid"));
    }

    #[test]
    fn bearer_token_verification_and_exempt_paths_work_in_constant_time() {
        assert!(is_local_auth_exempt_path("/healthz"));
        assert!(is_local_auth_exempt_path("/.well-known/agent-card.json"));
        assert!(!is_local_auth_exempt_path("/api/v1/health"));
        assert!(!is_local_auth_exempt_path("/api/v1/mesh/hosts"));

        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abc", b"abcd"));

        let secret = "0123456789abcdef".repeat(4);
        let mut headers = HeaderMap::new();
        assert!(!verify_bearer_token(&headers, &secret));

        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {secret}")).unwrap(),
        );
        assert!(verify_bearer_token(&headers, &secret));
        assert!(!verify_bearer_token(&headers, &"f".repeat(64)));
    }

    #[test]
    fn bearer_and_local_auth_env_parsing_fail_closed_on_malformed_inputs() {
        assert!(!parse_local_auth_required_value(None));
        assert!(!parse_local_auth_required_value(Some("")));
        assert!(!parse_local_auth_required_value(Some("0")));
        assert!(!parse_local_auth_required_value(Some("false")));
        assert!(parse_local_auth_required_value(Some("1")));
        assert!(parse_local_auth_required_value(Some("TRUE")));
        assert!(parse_local_auth_required_value(Some("  yes ")));

        let mut headers = HeaderMap::new();
        assert!(!verify_bearer_token(&headers, ""));
        assert!(!verify_bearer_token(&headers, "expected-token"));

        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Basic expected-token"),
        );
        assert!(!verify_bearer_token(&headers, "expected-token"));

        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer expected-token-extra"),
        );
        assert!(!verify_bearer_token(&headers, "expected-token"));

        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer expected-token"),
        );
        assert!(verify_bearer_token(&headers, "expected-token"));
        assert!(!verify_bearer_token(&headers, ""));

        assert!(is_local_auth_exempt_path("/healthz"));
        assert!(is_local_auth_exempt_path("/.well-known/agent-card.json"));
        assert!(!is_local_auth_exempt_path("/api/v1/sessions"));
        assert!(!is_local_auth_exempt_path("/healthz/extra"));
    }

    #[test]
    fn host_and_origin_guards_reject_subdomain_spoofing_and_non_loopback_ips() {
        assert!(is_loopback_host("127.0.0.1:4800"));
        assert!(is_loopback_host("localhost:4800"));
        assert!(is_loopback_host("[::1]:4800"));
        assert!(!is_loopback_host("localhost.evil.com:4800"));
        assert!(!is_loopback_host("127.0.0.2:4800"));
        assert!(!is_loopback_host("169.254.169.254"));
        assert!(!is_loopback_host(""));

        assert!(is_allowed_origin("http://127.0.0.1:4800"));
        assert!(is_allowed_origin("http://localhost:3000"));
        assert!(!is_allowed_origin("https://localhost.evil.com"));
        assert!(!is_allowed_origin("null"));
        assert!(!is_allowed_origin("javascript:alert(1)"));
    }

    #[test]
    fn animus_local_is_uds_only_and_duplicate_auth_is_rejected() {
        assert!(!is_loopback_host("animus.local"));
        assert!(!is_allowed_host("animus.local", false));
        assert!(is_allowed_host("animus.local", true));
        assert!(is_allowed_host("animus.local:80", true));
        assert!(!is_allowed_origin("http://animus.local"));
        assert!(!is_allowed_origin("https://animus.local"));

        let mut headers = HeaderMap::new();
        headers.append(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer secret-token"),
        );
        headers.append(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer secret-token"),
        );
        assert!(!verify_bearer_token(&headers, "secret-token"));
    }

    #[test]
    fn priority_classification_matches_route_tiers() {
        assert_eq!(
            classify_request_priority("/healthz"),
            RequestPriority::Critical
        );
        assert_eq!(
            classify_request_priority("/readyz"),
            RequestPriority::Critical
        );
        assert_eq!(
            classify_request_priority("/api/v1/health"),
            RequestPriority::Critical
        );
        assert_eq!(
            classify_request_priority("/api/v1/metrics"),
            RequestPriority::Critical
        );
        assert_eq!(
            classify_request_priority("/api/v1/approvals/apr-1/decide"),
            RequestPriority::Critical
        );
        assert_eq!(
            classify_request_priority("/api/v1/sessions/s-1/cancel"),
            RequestPriority::Critical
        );
        assert_eq!(
            classify_request_priority("/api/v1/evolve/self-improve"),
            RequestPriority::Bulk
        );
        assert_eq!(
            classify_request_priority("/api/v1/noema/mitosis"),
            RequestPriority::Bulk
        );
        assert_eq!(
            classify_request_priority("/api/v1/memory/graph"),
            RequestPriority::Background
        );
        assert_eq!(
            classify_request_priority("/api/v1/sessions/s-1/prompt"),
            RequestPriority::Interactive
        );
    }

    #[test]
    fn local_auth_cookie_and_embedded_asset_exemption_stay_fail_closed() {
        assert!(is_local_auth_exempt_request(&Method::GET, "/"));
        assert!(is_local_auth_exempt_request(&Method::HEAD, "/index.html"));
        assert!(is_local_auth_exempt_request(&Method::GET, "/app.js"));
        assert!(!is_local_auth_exempt_request(&Method::POST, "/"));
        assert!(!is_local_auth_exempt_request(
            &Method::GET,
            "/api/v1/sessions"
        ));
        assert!(!is_local_auth_exempt_request(
            &Method::GET,
            "/api/v1/events"
        ));
        assert!(!is_local_auth_exempt_request(
            &Method::POST,
            "/api/v1/auth/session"
        ));

        let secret = "tok-local-session-secret";
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:17420"));
        assert!(!verify_local_auth_cookie(&headers, secret));
        assert!(!verify_local_auth_credentials(
            &Method::GET,
            "/api/v1/events",
            &headers,
            secret
        ));

        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("other=1; animus_local_token=wrong"),
        );
        assert!(!verify_local_auth_cookie(&headers, secret));

        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("other=1; animus_local_token=tok-local-session-secret"),
        );
        assert!(verify_local_auth_cookie(&headers, secret));
        assert!(verify_local_auth_credentials(
            &Method::GET,
            "/api/v1/events",
            &headers,
            secret
        ));
        assert!(!verify_local_auth_credentials(
            &Method::POST,
            "/api/v1/sessions",
            &headers,
            secret
        ));
        assert!(!verify_local_auth_credentials(
            &Method::GET,
            "/api/v1/sessions",
            &headers,
            secret
        ));

        headers.insert(HEADER_SEC_FETCH_SITE, HeaderValue::from_static("same-site"));
        assert!(!verify_local_auth_credentials(
            &Method::GET,
            "/api/v1/events",
            &headers,
            secret
        ));
        headers.insert(
            HEADER_SEC_FETCH_SITE,
            HeaderValue::from_static("same-origin"),
        );
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:3000"),
        );
        assert!(!verify_local_auth_credentials(
            &Method::GET,
            "/api/v1/events",
            &headers,
            secret
        ));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:17420"),
        );
        assert!(verify_local_auth_credentials(
            &Method::GET,
            "/api/v1/events",
            &headers,
            secret
        ));
        assert!(!verify_local_auth_cookie(&headers, ""));
    }

    #[tokio::test]
    async fn peer_direct_wall_blocks_browser_headers_disallowed_paths_and_enforces_jwt() {
        use animus_core::profile::init_profile;
        use animus_protocol::{Channel, ProfileConfig};
        use axum::middleware;
        use axum::routing::{get, post};
        use axum::{Extension, Router};
        use tempfile::tempdir;
        use tower::ServiceExt;

        use crate::crypto::DeviceIdentity;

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
        let resp = app.clone().oneshot(browser_origin).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let browser_sfs = Request::builder()
            .method(Method::GET)
            .uri("/.well-known/agent.json")
            .header(header::HOST, peer_host)
            .header(&HEADER_SEC_FETCH_SITE, "same-origin")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(browser_sfs).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let card_ok = Request::builder()
            .method(Method::GET)
            .uri("/.well-known/agent.json")
            .header(header::HOST, peer_host)
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(card_ok).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let blocked_path = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/sessions")
            .header(header::HOST, peer_host)
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(blocked_path).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let body = r#"{"jsonrpc":"2.0","method":"message/send"}"#;
        let missing_jwt = Request::builder()
            .method(Method::POST)
            .uri("/a2a")
            .header(header::HOST, peer_host)
            .body(Body::from(body))
            .unwrap();
        let resp = app.clone().oneshot(missing_jwt).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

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
        let resp = app.clone().oneshot(valid_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let replay_req = Request::builder()
            .method(Method::POST)
            .uri("/a2a")
            .header(header::HOST, peer_host)
            .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
            .body(Body::from(body))
            .unwrap();
        let resp = app.clone().oneshot(replay_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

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
        let resp = app.oneshot(tamper_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
}
