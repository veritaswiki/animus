use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::security_mw::{verify_bearer_token, LOCAL_AUTH_COOKIE_NAME};
use crate::state::DaemonState;

include!(concat!(env!("OUT_DIR"), "/web_app_assets.rs"));

const HEADER_COOP: HeaderName = HeaderName::from_static("cross-origin-opener-policy");
const HEADER_CORP: HeaderName = HeaderName::from_static("cross-origin-resource-policy");
const HTML_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' wss: https:; frame-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'self'; form-action 'self'";

static EMBEDDED_WEB_ETAGS: OnceLock<Vec<String>> = OnceLock::new();

fn embedded_etags() -> &'static [String] {
    EMBEDDED_WEB_ETAGS
        .get_or_init(|| {
            EMBEDDED_WEB_ASSETS
                .iter()
                .map(|(_, _, bytes)| {
                    format!("\"{}\"", animus_protocol::security::sha256_hex(bytes))
                })
                .collect()
        })
        .as_slice()
}

fn has_encoded_traversal(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut idx = 0;
    while let Some(&b) = bytes.get(idx) {
        if b == b'%' {
            if let (Some(&h1), Some(&h2)) = (bytes.get(idx + 1), bytes.get(idx + 2)) {
                let pair = [h1.to_ascii_lowercase(), h2.to_ascii_lowercase()];
                if matches!(
                    pair,
                    [b'2', b'e'] | [b'2', b'f'] | [b'5', b'c'] | [b'0', b'0']
                ) {
                    return true;
                }
            }
        }
        idx += 1;
    }
    false
}

fn normalize_asset_path(raw: &str) -> Option<&str> {
    if raw == "/" || raw.is_empty() {
        return Some("/index.html");
    }
    if !raw.starts_with('/')
        || raw.contains("//")
        || raw.contains("..")
        || raw.contains('\\')
        || raw.contains('\0')
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f)
        || has_encoded_traversal(raw)
    {
        return None;
    }
    Some(raw)
}

fn lookup_embedded_asset_with_etag(
    path: &str,
) -> Option<(&'static str, &'static [u8], &'static str)> {
    let norm = normalize_asset_path(path)?;
    let idx = EMBEDDED_WEB_ASSETS
        .binary_search_by_key(&norm, |(route, _, _)| *route)
        .ok()?;
    let (_, mime, bytes) = EMBEDDED_WEB_ASSETS.get(idx)?;
    let etag = embedded_etags().get(idx)?.as_str();
    Some((*mime, *bytes, etag))
}

pub fn lookup_embedded_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    let (mime, bytes, _) = lookup_embedded_asset_with_etag(path)?;
    Some((mime, bytes))
}

pub fn is_embedded_asset_path(path: &str) -> bool {
    lookup_embedded_asset(path).is_some()
}

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|val| val.to_str().ok())
        .flat_map(|raw| raw.split(','))
        .any(|item| {
            let candidate = item.trim();
            if candidate == "*" {
                return true;
            }
            let normalized = candidate.strip_prefix("W/").unwrap_or(candidate);
            normalized == etag
        })
}

fn apply_asset_headers(headers: &mut HeaderMap, etag: &str) {
    if let Ok(etag_val) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, etag_val);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(HTML_CSP),
    );
    headers.insert(HEADER_COOP, HeaderValue::from_static("same-origin"));
    headers.insert(HEADER_CORP, HeaderValue::from_static("same-origin"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

fn build_asset_response(
    mime: &'static str,
    bytes: &'static [u8],
    etag: &'static str,
    req_headers: &HeaderMap,
    head_only: bool,
) -> Response {
    if if_none_match_matches(req_headers, etag) {
        let mut resp = (StatusCode::NOT_MODIFIED, Body::empty()).into_response();
        apply_asset_headers(resp.headers_mut(), etag);
        return resp;
    }
    let mut resp = if head_only {
        (StatusCode::OK, Body::empty()).into_response()
    } else {
        (StatusCode::OK, bytes).into_response()
    };
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if let Ok(len_val) = HeaderValue::from_str(&bytes.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, len_val);
    }
    apply_asset_headers(headers, etag);
    resp
}

fn serve_asset_for_path(method: Method, headers: &HeaderMap, path: &str) -> Response {
    let Some((mime, bytes, etag)) = lookup_embedded_asset_with_etag(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if method == Method::GET {
        build_asset_response(mime, bytes, etag, headers, false)
    } else if method == Method::HEAD {
        build_asset_response(mime, bytes, etag, headers, true)
    } else {
        (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, HeaderValue::from_static("GET, HEAD"))],
        )
            .into_response()
    }
}

pub async fn serve_web_root(method: Method, headers: HeaderMap) -> Response {
    serve_asset_for_path(method, &headers, "/index.html")
}

pub async fn serve_web_asset(method: Method, headers: HeaderMap, uri: Uri) -> Response {
    serve_asset_for_path(method, &headers, uri.path())
}

fn no_store_json_response(status: StatusCode, body: serde_json::Value) -> Response {
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub async fn post_local_auth_session(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
) -> Response {
    if !state.is_local_auth_required() {
        return no_store_json_response(
            StatusCode::OK,
            serde_json::json!({
                "authenticated": true,
                "authRequired": false,
            }),
        );
    }
    if !verify_bearer_token(&headers, &state.local_auth_token) {
        return no_store_json_response(
            StatusCode::UNAUTHORIZED,
            serde_json::json!({
                "authenticated": false,
                "error": "missing or invalid Bearer token",
            }),
        );
    }
    let cookie_val = format!(
        "{LOCAL_AUTH_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/api/v1/events",
        state.local_auth_token
    );
    let Ok(val) = HeaderValue::from_str(&cookie_val) else {
        return no_store_json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({
                "authenticated": false,
                "error": "failed to encode session cookie",
            }),
        );
    };
    let mut resp = no_store_json_response(
        StatusCode::OK,
        serde_json::json!({
            "authenticated": true,
            "authRequired": true,
        }),
    );
    resp.headers_mut().insert(header::SET_COOKIE, val);
    resp
}

pub async fn delete_local_auth_session(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
) -> Response {
    if state.is_local_auth_required() && !verify_bearer_token(&headers, &state.local_auth_token) {
        return no_store_json_response(
            StatusCode::UNAUTHORIZED,
            serde_json::json!({
                "authenticated": false,
                "error": "missing or invalid Bearer token",
            }),
        );
    }
    let cookie_val = format!(
        "{LOCAL_AUTH_COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/api/v1/events; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT"
    );
    let Ok(val) = HeaderValue::from_str(&cookie_val) else {
        return no_store_json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({
                "authenticated": false,
                "error": "failed to encode session cookie",
            }),
        );
    };
    let mut resp = no_store_json_response(
        StatusCode::OK,
        serde_json::json!({
            "authenticated": false,
            "cleared": true,
        }),
    );
    resp.headers_mut().insert(header::SET_COOKIE, val);
    resp
}

pub fn web_ui_router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/", get(serve_web_root))
        .route(
            "/api/v1/auth/session",
            post(post_local_auth_session).delete(delete_local_auth_session),
        )
        .route("/api/v1/auth/logout", post(delete_local_auth_session))
        .fallback(serve_web_asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_web_assets_include_app_and_shared_files_only() {
        assert!(lookup_embedded_asset("/").is_some());
        assert!(lookup_embedded_asset("/index.html").is_some());
        assert!(lookup_embedded_asset("/app.js").is_some());
        assert!(lookup_embedded_asset("/api.js").is_some());
        assert!(lookup_embedded_asset("/tokens.css").is_some());
        assert!(lookup_embedded_asset("/favicon.svg").is_some());
        assert!(lookup_embedded_asset("/theme.js").is_some());
        assert!(lookup_embedded_asset("/genui-policy.js").is_some());
        assert!(lookup_embedded_asset("/_headers").is_none());
        assert!(lookup_embedded_asset("/api/v1/harnesses").is_none());
        assert!(lookup_embedded_asset("/../Cargo.toml").is_none());
        assert!(lookup_embedded_asset("//evil.example.com").is_none());
        assert!(lookup_embedded_asset("/%2e%2e/Cargo.toml").is_none());
        assert!(lookup_embedded_asset("/%5cindex.html").is_none());
        assert!(lookup_embedded_asset("/index.html%00").is_none());
    }
}
