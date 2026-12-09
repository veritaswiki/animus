#![forbid(unsafe_code)]

use std::sync::Arc;

use animus_daemon::web_ui::{is_embedded_asset_path, lookup_embedded_asset};
use animus_daemon::{build_router, DaemonState};
use animus_protocol::security::sha256_hex;
use animus_protocol::{Channel, ProfileConfig};
use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use tempfile::tempdir;
use tower::ServiceExt;

const TEST_HOST: &str = "127.0.0.1:17421";

fn test_state_with_auth(auth_required: bool) -> (tempfile::TempDir, Arc<DaemonState>) {
    let dir = tempdir().expect("tempdir");
    let spec = Channel::Dev.spec(dir.path());
    let state = DaemonState::new(spec, ProfileConfig::default(), None).expect("daemon state");
    state.set_local_auth_required(auth_required);
    (dir, state)
}

fn expected_etag_for(path: &str) -> (String, &'static [u8]) {
    let (_, bytes) = lookup_embedded_asset(path).expect("embedded asset should exist");
    (format!("\"{}\"", sha256_hex(bytes)), bytes)
}

fn assert_asset_security_headers(headers: &HeaderMap, expected_etag: &str) {
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(expected_etag)
    );
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-cache")
    );
    assert!(headers
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.contains("default-src 'self'")
                && v.contains("frame-ancestors 'none'")
                && v.contains("object-src 'none'")
        }));
    assert_eq!(
        headers
            .get("cross-origin-opener-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );
    assert_eq!(
        headers
            .get("cross-origin-resource-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );
    assert_eq!(
        headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert!(headers.get(header::LOCATION).is_none());
}

#[tokio::test]
async fn web_ui_serves_assets_and_preserves_404_semantics_for_unknown_routes() {
    let (_dir, state) = test_state_with_auth(false);
    let app = build_router(state);

    let root = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(root.status(), StatusCode::OK);
    let (root_etag, _) = expected_etag_for("/");
    assert_asset_security_headers(root.headers(), &root_etag);

    let head_asset = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri("/api.js")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(head_asset.status(), StatusCode::OK);

    let post_asset = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api.js")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(post_asset.status(), StatusCode::METHOD_NOT_ALLOWED);

    let harnesses = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/harnesses")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(harnesses.status(), StatusCode::NOT_FOUND);

    let unknown_post = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/nonexistent")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unknown_post.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deterministic_etag_if_none_match_304_and_security_headers_across_asset_types() {
    let (_dir, state) = test_state_with_auth(false);
    let app = build_router(state);

    for path in ["/", "/api.js", "/tokens.css", "/favicon.svg"] {
        let (expected_etag, expected_bytes) = expected_etag_for(path);

        let resp_200 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(path)
                    .header(header::HOST, TEST_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_200.status(), StatusCode::OK);
        assert_asset_security_headers(resp_200.headers(), &expected_etag);
        let body = to_bytes(resp_200.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body.as_ref(), expected_bytes);

        let weak_etag = format!("W/{expected_etag}");
        let comma_list = format!("\"0000\", {weak_etag}, \"ffff\"");
        for inm in [
            expected_etag.as_str(),
            weak_etag.as_str(),
            "*",
            comma_list.as_str(),
        ] {
            let resp_304 = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::GET)
                        .uri(path)
                        .header(header::HOST, TEST_HOST)
                        .header(header::IF_NONE_MATCH, inm)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp_304.status(), StatusCode::NOT_MODIFIED);
            assert_asset_security_headers(resp_304.headers(), &expected_etag);
            let body_304 = to_bytes(resp_304.into_body(), usize::MAX).await.unwrap();
            assert!(body_304.is_empty());
        }

        let resp_head_304 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(path)
                    .header(header::HOST, TEST_HOST)
                    .header(header::IF_NONE_MATCH, expected_etag.as_str())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_head_304.status(), StatusCode::NOT_MODIFIED);
        assert_asset_security_headers(resp_head_304.headers(), &expected_etag);

        let resp_mismatch = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(path)
                    .header(header::HOST, TEST_HOST)
                    .header(header::IF_NONE_MATCH, "\"deadbeef\"")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_mismatch.status(), StatusCode::OK);
        assert_asset_security_headers(resp_mismatch.headers(), &expected_etag);
    }
}

#[tokio::test]
async fn path_traversal_and_open_redirect_queries_are_rejected_or_neutralized() {
    let (_dir, state) = test_state_with_auth(false);
    let app = build_router(state);

    for bad in [
        "//evil.example.com",
        "/foo//bar",
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/%2E%2E/Cargo.toml",
        "/%2findex.html",
        "/%5cindex.html",
        "/%5Cindex.html",
        "/index.html%00",
        "/index.html\0",
        "/\x01index.html",
        "/index.html\x7f",
        "index.html",
    ] {
        assert!(!is_embedded_asset_path(bad), "must reject: {bad}");
        assert!(lookup_embedded_asset(bad).is_none());
    }

    for uri in [
        "//evil.example.com",
        "/%2e%2e/Cargo.toml",
        "/%5cindex.html",
        "/index.html%00",
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(header::HOST, TEST_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "uri: {uri}");
        assert!(resp.headers().get(header::LOCATION).is_none());
    }

    for redirect_uri in [
        "/?next=https://evil.example.com",
        "/?redirect=https://evil.example.com",
        "/api.js?next=https://evil.example.com",
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(redirect_uri)
                    .header(header::HOST, TEST_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "uri: {redirect_uri}");
        assert!(resp.headers().get(header::LOCATION).is_none());
    }
}

#[tokio::test]
async fn local_auth_cookie_is_scoped_to_sse_blocks_cross_port_csrf_and_supports_fail_closed_logout()
{
    let (_dir, state) = test_state_with_auth(true);
    let token = state.local_auth_token.clone();
    let app = build_router(state);

    let root = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(root.status(), StatusCode::OK);

    let unauth_api = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/sessions")
                .header(header::HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth_api.status(), StatusCode::UNAUTHORIZED);

    let session_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/session")
                .header(header::HOST, TEST_HOST)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(session_resp.status(), StatusCode::OK);
    assert_eq!(
        session_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let set_cookie = session_resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie header");
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Path=/api/v1/events"));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    let cookie_on_write = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/hot-reload")
                .header(header::HOST, TEST_HOST)
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cookie_on_write.status(), StatusCode::UNAUTHORIZED);

    let cookie_on_sessions = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/sessions")
                .header(header::HOST, TEST_HOST)
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cookie_on_sessions.status(), StatusCode::UNAUTHORIZED);

    let cross_port_sse = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/events")
                .header(header::HOST, TEST_HOST)
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header("sec-fetch-site", "same-site")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_port_sse.status(), StatusCode::UNAUTHORIZED);

    let same_origin_sse = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/events")
                .header(header::HOST, TEST_HOST)
                .header(header::ORIGIN, "http://127.0.0.1:17421")
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(same_origin_sse.status(), StatusCode::OK);

    for (method, uri) in [
        (Method::DELETE, "/api/v1/auth/session"),
        (Method::POST, "/api/v1/auth/logout"),
    ] {
        let unauth_logout = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(uri)
                    .header(header::HOST, TEST_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_logout.status(), StatusCode::UNAUTHORIZED);
        assert!(unauth_logout.headers().get(header::SET_COOKIE).is_none());

        let authed_logout = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(header::HOST, TEST_HOST)
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authed_logout.status(), StatusCode::OK);
        assert_eq!(
            authed_logout
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        let cleared = authed_logout
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .expect("cleared set-cookie");
        assert!(cleared.starts_with("animus_local_token=;"));
        assert!(cleared.contains("HttpOnly"));
        assert!(cleared.contains("SameSite=Strict"));
        assert!(cleared.contains("Path=/api/v1/events"));
        assert!(cleared.contains("Max-Age=0"));
        assert!(authed_logout.headers().get(header::LOCATION).is_none());
    }
}
