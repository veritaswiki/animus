use axum::http::{header, HeaderMap, Method};

pub use animus_protocol::security::constant_time_eq;

use super::HEADER_SEC_FETCH_SITE;

pub const ENV_ANIMUS_LOCAL_AUTH_REQUIRED: &str = "ANIMUS_LOCAL_AUTH_REQUIRED";
pub const LOCAL_AUTH_COOKIE_NAME: &str = "animus_local_token";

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

pub(crate) fn extract_single_bearer_token(headers: &HeaderMap) -> Option<&str> {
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

pub fn verify_bearer_token(headers: &HeaderMap, expected_token: &str) -> bool {
    if expected_token.is_empty() {
        return false;
    }
    extract_single_bearer_token(headers)
        .is_some_and(|token| constant_time_eq(token.as_bytes(), expected_token.as_bytes()))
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

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let trimmed = origin.trim();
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
    let mut origin_iter = headers.get_all(header::ORIGIN).iter();
    match (origin_iter.next(), origin_iter.next()) {
        (None, None) => true,
        (Some(origin_val), None) => {
            let mut host_iter = headers.get_all(header::HOST).iter();
            let (Some(host_val), None) = (host_iter.next(), host_iter.next()) else {
                return false;
            };
            let (Ok(origin), Ok(host)) = (origin_val.to_str(), host_val.to_str()) else {
                return false;
            };
            origin_matches_host(origin, host)
        }
        _ => false,
    }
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

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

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

        headers.append(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {secret}")).unwrap(),
        );
        assert!(!verify_bearer_token(&headers, &secret));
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

        let mut dup_origin = headers.clone();
        dup_origin.append(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:17420"),
        );
        assert!(!is_same_origin_cookie_request(&dup_origin));

        let mut dup_host = headers.clone();
        dup_host.append(header::HOST, HeaderValue::from_static("127.0.0.1:17420"));
        assert!(!is_same_origin_cookie_request(&dup_host));

        assert!(!origin_matches_host(
            "http://127.0.0.1:17420/path",
            "127.0.0.1:17420"
        ));
        assert!(!origin_matches_host(
            "http://evil@127.0.0.1:17420",
            "127.0.0.1:17420"
        ));
    }
}
