use animus_core::resilience::RequestPriority;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

pub const HEADER_TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");
const HEADER_PERMISSIONS_POLICY: HeaderName = HeaderName::from_static("permissions-policy");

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

pub(crate) fn is_long_lived_sse_path(path: &str) -> bool {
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

fn problem_response(
    status: StatusCode,
    code: &str,
    title: &str,
    detail: &str,
    traceparent: &str,
    extra_header: Option<(HeaderName, HeaderValue)>,
) -> Response {
    let body = serde_json::json!({
        "type": format!("https://animus.wiki/problems/{code}"),
        "title": title,
        "status": status.as_u16(),
        "detail": detail,
        "traceparent": traceparent,
        "error": {
            "code": code,
            "message": detail,
        }
    });
    let mut resp = (status, axum::Json(body)).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    if let Some((name, val)) = extra_header {
        resp.headers_mut().insert(name, val);
    }
    attach_standard_headers(resp.headers_mut(), traceparent);
    resp
}

pub(crate) fn forbidden_problem(code: &str, detail: &str, traceparent: &str) -> Response {
    problem_response(
        StatusCode::FORBIDDEN,
        code,
        "Forbidden",
        detail,
        traceparent,
        None,
    )
}

pub(crate) fn unauthorized_problem(detail: &str, traceparent: &str) -> Response {
    problem_response(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Unauthorized",
        detail,
        traceparent,
        Some((
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"animus-daemon\""),
        )),
    )
}

pub(crate) fn service_unavailable_problem(detail: &str, traceparent: &str) -> Response {
    problem_response(
        StatusCode::SERVICE_UNAVAILABLE,
        "service_overloaded",
        "Service Unavailable",
        detail,
        traceparent,
        Some((header::RETRY_AFTER, HeaderValue::from_static("1"))),
    )
}

pub(crate) fn attach_standard_headers(headers: &mut HeaderMap, traceparent: &str) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
