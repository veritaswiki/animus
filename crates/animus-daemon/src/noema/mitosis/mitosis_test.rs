#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    use animus_protocol::{MitosisStage, MitosisUpgradeRun};
    use axum::http::{header, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::super::http::{
        build_mitosis_http_client, post_json_checked, read_bounded_json,
        read_bounded_response_bytes, MAX_NOEMA_HTTP_ERROR_BYTES, MAX_NOEMA_HTTP_RESPONSE_BYTES,
    };
    use super::super::prepare::push_step;
    use crate::error::DaemonError;

    async fn spawn_raw_http_server(raw_response: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 4096];
                let _ = stream.read(&mut req_buf).await;
                let _ = stream.write_all(&raw_response).await;
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://{addr}/test")
    }

    #[tokio::test]
    async fn mitosis_http_client_rejects_302_redirect_without_following() {
        let target_hit = Arc::new(AtomicBool::new(false));
        let target_hit_clone = Arc::clone(&target_hit);

        let app = Router::new()
            .route(
                "/redirect",
                post(|| async { (StatusCode::FOUND, [(header::LOCATION, "/target")]) }),
            )
            .route(
                "/target",
                get({
                    let hit = Arc::clone(&target_hit_clone);
                    move || {
                        let hit = Arc::clone(&hit);
                        async move {
                            hit.store(true, Ordering::SeqCst);
                            Json(serde_json::json!({ "ok": true }))
                        }
                    }
                })
                .post(move || {
                    let hit = Arc::clone(&target_hit_clone);
                    async move {
                        hit.store(true, Ordering::SeqCst);
                        Json(serde_json::json!({ "ok": true }))
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let http = build_mitosis_http_client().unwrap();
        let result: Result<serde_json::Value, DaemonError> = post_json_checked(
            &http,
            &format!("http://{addr}/redirect"),
            &serde_json::json!({ "ping": 1 }),
        )
        .await;

        assert!(matches!(result, Err(DaemonError::ServiceUnavailable(_))));
        assert!(!target_hit.load(Ordering::SeqCst));
        server.abort();
    }

    #[tokio::test]
    async fn bounded_response_reader_rejects_oversized_content_length() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let oversized_len = MAX_NOEMA_HTTP_RESPONSE_BYTES + 1;

        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.flush().await;
            }
        });

        let http = build_mitosis_http_client().unwrap();
        let resp = http
            .get(format!("http://{addr}/oversized-cl"))
            .send()
            .await
            .unwrap();
        let err = read_bounded_response_bytes(resp, MAX_NOEMA_HTTP_RESPONSE_BYTES, "test-cl")
            .await
            .unwrap_err();
        assert!(
            matches!(err, DaemonError::ServiceUnavailable(msg) if msg.contains("Content-Length"))
        );
        server.abort();
    }

    #[tokio::test]
    async fn bounded_response_reader_rejects_oversized_chunked_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                if stream.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let chunk_payload = vec![b'x'; 16 * 1024];
                let chunk_prefix = format!("{:x}\r\n", chunk_payload.len());
                for _ in 0..66 {
                    if stream.write_all(chunk_prefix.as_bytes()).await.is_err() {
                        return;
                    }
                    if stream.write_all(&chunk_payload).await.is_err() {
                        return;
                    }
                    if stream.write_all(b"\r\n").await.is_err() {
                        return;
                    }
                }
                let _ = stream.write_all(b"0\r\n\r\n").await;
                let _ = stream.flush().await;
            }
        });

        let http = build_mitosis_http_client().unwrap();
        let resp = http
            .get(format!("http://{addr}/oversized-chunked"))
            .send()
            .await
            .unwrap();
        assert!(resp.content_length().is_none());
        let err = read_bounded_json::<serde_json::Value>(
            resp,
            MAX_NOEMA_HTTP_RESPONSE_BYTES,
            "test-chunked",
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DaemonError::ServiceUnavailable(msg) if msg.contains("exceeds")));
        server.abort();
    }

    #[tokio::test]
    async fn post_json_checked_maps_error_statuses_to_exact_daemon_errors() {
        type ErrorMatcher = fn(&DaemonError) -> bool;
        let http = build_mitosis_http_client().unwrap();
        let cases: &[(u16, &str, ErrorMatcher)] = &[
            (400, "bad input", |e| {
                matches!(e, DaemonError::BadRequest(_))
            }),
            (403, "denied", |e| matches!(e, DaemonError::Forbidden(_))),
            (404, "missing", |e| matches!(e, DaemonError::NotFound(_))),
            (409, "epoch clash", |e| {
                matches!(e, DaemonError::Conflict(_))
            }),
            (502, "bad gateway", |e| {
                matches!(e, DaemonError::ServiceUnavailable(_))
            }),
        ];

        for &(code, body, matcher) in cases {
            let raw = format!(
                "HTTP/1.1 {code} ERR\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes();
            let url = spawn_raw_http_server(raw).await;
            let res: Result<serde_json::Value, DaemonError> =
                post_json_checked(&http, &url, &serde_json::json!({ "ping": "x" })).await;
            let err = res.unwrap_err();
            assert!(matcher(&err), "HTTP {code} mapped unexpectedly: {err:?}");
            assert!(err.to_string().contains(body));
        }
    }

    #[tokio::test]
    async fn post_json_checked_caps_oversized_error_body_and_preserves_status() {
        let http = build_mitosis_http_client().unwrap();
        let huge_body = "é".repeat(MAX_NOEMA_HTTP_ERROR_BYTES * 2);
        let mut raw = format!(
            "HTTP/1.1 409 Conflict\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            huge_body.len()
        )
        .into_bytes();
        raw.extend_from_slice(huge_body.as_bytes());

        let url = spawn_raw_http_server(raw).await;
        let res: Result<serde_json::Value, DaemonError> =
            post_json_checked(&http, &url, &serde_json::json!({ "ping": "x" })).await;

        match res {
            Err(DaemonError::Conflict(msg)) => {
                assert!(msg.contains("[truncated]"));
                assert!(msg.len() <= MAX_NOEMA_HTTP_ERROR_BYTES + 128);
            }
            other => panic!("expected DaemonError::Conflict, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn bounded_response_reader_accepts_exact_limit_and_rejects_limit_plus_one() {
        let http = build_mitosis_http_client().unwrap();
        let limit = 64usize;

        let mut exact_raw =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {limit}\r\nConnection: close\r\n\r\n")
                .into_bytes();
        exact_raw.extend_from_slice(&vec![b'a'; limit]);
        let exact_url = spawn_raw_http_server(exact_raw).await;
        let exact_resp = http.get(&exact_url).send().await.unwrap();
        let exact_bytes = read_bounded_response_bytes(exact_resp, limit, "exact-limit")
            .await
            .unwrap();
        assert_eq!(exact_bytes.len(), limit);

        let over_len = limit + 1;
        let mut over_raw =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {over_len}\r\nConnection: close\r\n\r\n")
                .into_bytes();
        over_raw.extend_from_slice(&vec![b'b'; over_len]);
        let over_url = spawn_raw_http_server(over_raw).await;
        let over_resp = http.get(&over_url).send().await.unwrap();
        let over_res = read_bounded_response_bytes(over_resp, limit, "over-limit").await;
        assert!(matches!(over_res, Err(DaemonError::ServiceUnavailable(_))));
    }

    #[tokio::test]
    async fn bounded_json_reader_returns_internal_error_on_malformed_json() {
        let http = build_mitosis_http_client().unwrap();
        let body = b"{\"ok\": ";
        let mut raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);

        let url = spawn_raw_http_server(raw).await;
        let resp = http.get(&url).send().await.unwrap();
        let res: Result<serde_json::Value, DaemonError> =
            read_bounded_json(resp, 1024, "malformed-json").await;
        assert!(matches!(res, Err(DaemonError::Internal(_))));
    }

    #[test]
    fn push_step_updates_stage_timestamp_epoch_and_monotonic_count() {
        let mut run = MitosisUpgradeRun {
            run_id: "mitosis-test-1".to_string(),
            field_root_id: "field-1".to_string(),
            stage: MitosisStage::Preparing,
            primary_locus_id: "primary-1".to_string(),
            shadow_locus_id: None,
            active_sovereign_locus_id: "primary-1".to_string(),
            start_epoch: 1,
            current_epoch: 1,
            checkpoint_envelope_id: None,
            delta_envelope_id: None,
            dropped_requests: 0,
            handover_latency_ms: 0,
            rolled_back: false,
            steps: Vec::new(),
            started_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            summary: String::new(),
        };

        push_step(
            &mut run,
            MitosisStage::Preparing,
            7,
            Instant::now(),
            "prepared".to_string(),
        );
        assert_eq!(run.stage, MitosisStage::Preparing);
        assert_eq!(run.steps.len(), 1);
        assert_eq!(run.steps[0].fencing_epoch, 7);

        push_step(
            &mut run,
            MitosisStage::ShadowSpawning,
            8,
            Instant::now(),
            "spawned".to_string(),
        );
        assert_eq!(run.stage, MitosisStage::ShadowSpawning);
        assert_eq!(run.steps.len(), 2);
        assert_eq!(run.steps[1].fencing_epoch, 8);
    }
}
