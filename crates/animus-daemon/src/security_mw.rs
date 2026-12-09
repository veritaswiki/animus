mod host_origin;
mod local_auth;
mod peer_wall;
mod problem;

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

use crate::state::DaemonState;

pub use host_origin::{is_allowed_host, is_allowed_origin, is_loopback_host, is_peer_bind_host};
pub use local_auth::{
    constant_time_eq, is_local_auth_exempt_path, is_local_auth_exempt_request,
    is_local_auth_required_env, is_same_origin_cookie_request, parse_local_auth_required_value,
    verify_bearer_token, verify_local_auth_cookie, verify_local_auth_credentials,
    ENV_ANIMUS_LOCAL_AUTH_REQUIRED, LOCAL_AUTH_COOKIE_NAME,
};
pub use peer_wall::{
    is_authorized_peer_api_path, is_readonly_peer_agent_card_request, PeerDirectSecurityConfig,
    PeerListenerVerified, UdsTransportVerified, MAX_HTTP_BODY_BYTES,
};
pub use problem::{
    classify_request_priority, generate_traceparent, is_valid_traceparent, HEADER_TRACEPARENT,
};

use peer_wall::enforce_peer_direct_request;
use problem::{
    attach_standard_headers, forbidden_problem, is_long_lived_sse_path,
    service_unavailable_problem, unauthorized_problem,
};

pub(crate) const HEADER_SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

fn extract_host_header(req: &Request, traceparent: &str) -> Result<Option<String>, Response> {
    let mut host_iter = req.headers().get_all(header::HOST).iter();
    match (host_iter.next(), host_iter.next()) {
        (Some(host_val), None) => match host_val.to_str() {
            Ok(h) => Ok(Some(h.trim().to_string())),
            Err(_) => Err(forbidden_problem(
                "dns_rebinding_blocked",
                "rejected non-UTF8 Host header",
                traceparent,
            )),
        },
        (None, None) => Ok(None),
        _ => Err(forbidden_problem(
            "dns_rebinding_blocked",
            "rejected duplicate Host header",
            traceparent,
        )),
    }
}

fn enforce_local_request(
    state: &DaemonState,
    req: &Request,
    is_uds: bool,
    traceparent: &str,
) -> Result<(), Response> {
    let mut origin_iter = req.headers().get_all(header::ORIGIN).iter();
    let origin_ok = match (origin_iter.next(), origin_iter.next()) {
        (None, None) => true,
        (Some(origin_val), None) => origin_val.to_str().ok().is_some_and(is_allowed_origin),
        _ => false,
    };
    if !origin_ok {
        return Err(forbidden_problem(
            "cross_origin_blocked",
            "rejected duplicate or cross-origin browser request to local daemon interface",
            traceparent,
        ));
    }

    for sfs_val in req.headers().get_all(&HEADER_SEC_FETCH_SITE) {
        let blocked = match sfs_val.to_str() {
            Ok(sfs) => sfs.trim().eq_ignore_ascii_case("cross-site"),
            Err(_) => true,
        };
        if blocked {
            return Err(forbidden_problem(
                "cross_site_fetch_blocked",
                "rejected Sec-Fetch-Site: cross-site request to local daemon interface",
                traceparent,
            ));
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
        return Err(unauthorized_problem(
            "missing or invalid per-boot Bearer token (read from <profile>/run/daemon.token)",
            traceparent,
        ));
    }

    Ok(())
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

    let host_str = match extract_host_header(&req, &traceparent) {
        Ok(h) => h,
        Err(resp) => return resp,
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
        req = match enforce_peer_direct_request(req, peer_policy, host_str.as_deref(), &traceparent)
            .await
        {
            Ok(verified_req) => verified_req,
            Err(resp) => return resp,
        };
    } else if let Err(resp) = enforce_local_request(&state, &req, is_uds, &traceparent) {
        return resp;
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
    use axum::http::HeaderMap;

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
}
