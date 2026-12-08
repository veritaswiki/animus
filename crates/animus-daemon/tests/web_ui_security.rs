#![forbid(unsafe_code)]

use std::sync::Arc;

use animus_daemon::{build_router, DaemonState};
use animus_protocol::{Channel, ProfileConfig};
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use tempfile::tempdir;
use tower::ServiceExt;

fn test_state_with_auth(auth_required: bool) -> (tempfile::TempDir, Arc<DaemonState>) {
    let dir = tempdir().expect("tempdir");
    let spec = Channel::Dev.spec(dir.path());
    let state = DaemonState::new(spec, ProfileConfig::default(), None).expect("daemon state");
    state.set_local_auth_required(auth_required);
    (dir, state)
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
                .header(header::HOST, "127.0.0.1:17421")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(root.status(), StatusCode::OK);
    assert!(root
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("default-src 'self'")));
    assert_eq!(
        root.headers()
            .get("cross-origin-opener-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );
    assert_eq!(
        root.headers()
            .get("cross-origin-resource-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );

    let head_asset = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri("/api.js")
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unknown_post.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn local_auth_cookie_is_scoped_to_sse_and_blocks_cross_port_csrf() {
    let (_dir, state) = test_state_with_auth(true);
    let token = state.local_auth_token.clone();
    let app = build_router(state);

    let root = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/")
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(session_resp.status(), StatusCode::OK);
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
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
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
                .header(header::HOST, "127.0.0.1:17421")
                .header(header::ORIGIN, "http://127.0.0.1:17421")
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(same_origin_sse.status(), StatusCode::OK);
}
