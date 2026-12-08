use std::sync::Arc;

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

fn normalize_asset_path(raw: &str) -> Option<&str> {
    if raw == "/" || raw.is_empty() {
        return Some("/index.html");
    }
    if !raw.starts_with('/') || raw.contains("..") || raw.contains('\\') || raw.contains('\0') {
        return None;
    }
    Some(raw)
}

pub fn lookup_embedded_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    let norm = normalize_asset_path(path)?;
    let idx = EMBEDDED_WEB_ASSETS
        .binary_search_by_key(&norm, |(route, _, _)| *route)
        .ok()?;
    let (_, mime, bytes) = EMBEDDED_WEB_ASSETS.get(idx)?;
    Some((*mime, *bytes))
}

pub fn is_embedded_asset_path(path: &str) -> bool {
    lookup_embedded_asset(path).is_some()
}

fn build_asset_response(mime: &'static str, bytes: &'static [u8], head_only: bool) -> Response {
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
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(HEADER_COOP, HeaderValue::from_static("same-origin"));
    headers.insert(HEADER_CORP, HeaderValue::from_static("same-origin"));
    if mime.starts_with("text/html") {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(HTML_CSP),
        );
    }
    resp
}

pub async fn serve_web_root() -> Response {
    match lookup_embedded_asset("/index.html") {
        Some((mime, bytes)) => build_asset_response(mime, bytes, false),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn serve_web_asset(method: Method, uri: Uri) -> Response {
    let Some((mime, bytes)) = lookup_embedded_asset(uri.path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if method == Method::GET {
        build_asset_response(mime, bytes, false)
    } else if method == Method::HEAD {
        build_asset_response(mime, bytes, true)
    } else {
        (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, HeaderValue::from_static("GET, HEAD"))],
        )
            .into_response()
    }
}

pub async fn post_local_auth_session(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
) -> Response {
    if !state.is_local_auth_required() {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "authenticated": true,
                "authRequired": false,
            })),
        )
            .into_response();
    }
    if !verify_bearer_token(&headers, &state.local_auth_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "authenticated": false,
                "error": "missing or invalid Bearer token",
            })),
        )
            .into_response();
    }
    let cookie_val = format!(
        "{LOCAL_AUTH_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/api/v1/events",
        state.local_auth_token
    );
    let Ok(val) = HeaderValue::from_str(&cookie_val) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "authenticated": false,
                "error": "failed to encode session cookie",
            })),
        )
            .into_response();
    };
    let mut resp = (
        StatusCode::OK,
        Json(serde_json::json!({
            "authenticated": true,
            "authRequired": true,
        })),
    )
        .into_response();
    resp.headers_mut().insert(header::SET_COOKIE, val);
    resp
}

pub fn web_ui_router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/", get(serve_web_root))
        .route("/api/v1/auth/session", post(post_local_auth_session))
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
    }
}
