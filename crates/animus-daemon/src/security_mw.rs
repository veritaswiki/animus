//! Defense-in-depth localhost HTTP security & W3C Trace Context (`traceparent`) middleware.
//!
//! Protects `animus-daemon`'s loopback TCP interface against:
//! 1. **DNS Rebinding** — strictly rejects non-loopback `Host` headers (`127.0.0.1`, `localhost`, `[::1]`).
//! 2. **Cross-Site Request Forgery (CSRF)** — rejects non-loopback browser `Origin` headers and
//!    `Sec-Fetch-Site: cross-site` browser requests.
//! 3. **Missing Security Headers** — attaches `X-Content-Type-Options`, `Referrer-Policy`,
//!    `Permissions-Policy`, and default `X-Frame-Options: DENY`.
//! 4. **Distributed Observability** — propagates valid W3C `traceparent` (`00-<32hex>-<16hex>-<2hex>`)
//!    or mints a fresh one on every request/response.

use axum::extract::Request;
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

pub const HEADER_TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");
const HEADER_SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
const HEADER_PERMISSIONS_POLICY: HeaderName = HeaderName::from_static("permissions-policy");

/// Maximum allowed HTTP request body size (2 MiB) to prevent memory-exhaustion DoS.
pub const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Returns `true` if `host` (optional `:port`) refers strictly to a loopback host or UDS pseudo-host.
pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        // IPv6 literal, e.g. `[::1]` or `[::1]:17420`
        if let Some(end) = rest.find(']') {
            let addr = &rest[..end];
            let port_part = &rest[end + 1..];
            let valid_port = port_part.is_empty()
                || port_part
                    .strip_prefix(':')
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
            return addr == "::1" && valid_port;
        }
        return false;
    }
    let (hostname, port_valid) = match trimmed.rsplit_once(':') {
        Some((h, p)) => (h, !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        None => (trimmed, true),
    };
    if !port_valid {
        return false;
    }
    hostname.eq_ignore_ascii_case("localhost")
        || hostname == "127.0.0.1"
        || hostname == "animus.local"
}

/// Returns `true` if an `Origin` header is safe for loopback daemon access.
pub fn is_allowed_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Custom scheme pages from trusted MyGo native desktop widgets are explicitly isolated on `widget://`
    // and never hold direct loopback fetch permissions anyway; allow only explicit loopback HTTP origins.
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

/// Validates W3C Trace Context `traceparent` format: `00-<32 lower hex>-<16 lower hex>-<2 lower hex>`.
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

/// Generates a fresh W3C `traceparent` header value (`00-<32hex>-<16hex>-01`).
pub fn generate_traceparent() -> String {
    let trace_id = Uuid::new_v4().simple().to_string();
    let span_full = Uuid::new_v4().simple().to_string();
    let span_id = &span_full[..16];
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

/// Axum middleware enforcing DNS-rebinding & CSRF defenses plus W3C `traceparent` propagation.
pub async fn security_and_trace_middleware(mut req: Request, next: Next) -> Response {
    let traceparent = req
        .headers()
        .get(&HEADER_TRACEPARENT)
        .and_then(|v| v.to_str().ok())
        .filter(|v| is_valid_traceparent(v))
        .map(|v| v.trim().to_string())
        .unwrap_or_else(generate_traceparent);

    // 1. DNS Rebinding guard: if a Host header is present (TCP HTTP), it must be loopback.
    if let Some(host_val) = req.headers().get(header::HOST) {
        let ok = host_val.to_str().ok().is_some_and(is_loopback_host);
        if !ok {
            return forbidden_problem(
                "dns_rebinding_blocked",
                "rejected non-loopback Host header on local daemon interface",
                &traceparent,
            );
        }
    }

    // 2. Cross-site browser CSRF guard: reject non-loopback Origin headers.
    if let Some(origin_val) = req.headers().get(header::ORIGIN) {
        let ok = origin_val.to_str().ok().is_some_and(is_allowed_origin);
        if !ok {
            return forbidden_problem(
                "cross_origin_blocked",
                "rejected cross-origin browser request to local daemon interface",
                &traceparent,
            );
        }
    }

    // 3. Reject explicit Fetch Metadata cross-site requests from browsers.
    if let Some(sfs) = req
        .headers()
        .get(&HEADER_SEC_FETCH_SITE)
        .and_then(|v| v.to_str().ok())
    {
        if sfs.eq_ignore_ascii_case("cross-site") {
            return forbidden_problem(
                "cross_site_fetch_blocked",
                "rejected Sec-Fetch-Site: cross-site request to local daemon interface",
                &traceparent,
            );
        }
    }

    if let Ok(val) = HeaderValue::from_str(&traceparent) {
        req.headers_mut().insert(HEADER_TRACEPARENT, val);
    }

    let mut resp = next.run(req).await;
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
}
