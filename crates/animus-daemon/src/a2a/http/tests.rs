#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use animus_protocol::a2a::{
        error_codes, JsonRpcId, Message, Part, Role, StreamResponse, A2A_HEADER_EXTENSIONS,
        A2A_HEADER_VERSION, A2A_MEDIA_TYPE, A2A_WIRE_VERSION,
    };
    use axum::body::to_bytes;
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use axum::response::IntoResponse;
    use serde::Serialize;
    use tokio::sync::broadcast;

    use super::super::super::a2a_error;
    use super::super::wire::{
        apply_a2a_service_headers, build_a2a_sse_stream, extract_extensions, extract_version,
        http_a2a_error_response, http_json_response, is_valid_host_header, parse_list_tasks_params,
    };

    struct FailingSerialize;

    impl Serialize for FailingSerialize {
        fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            Err(serde::ser::Error::custom("boom"))
        }
    }

    fn sample_terminal_message() -> StreamResponse {
        StreamResponse::Message(Message {
            message_id: "m1".to_string(),
            role: Role::Agent,
            parts: vec![Part::text("done")],
            context_id: None,
            task_id: None,
            reference_task_ids: Vec::new(),
            extensions: Vec::new(),
            metadata: None,
        })
    }

    #[test]
    fn extract_version_prefers_header_and_handles_non_utf8() {
        let mut headers = HeaderMap::new();
        let mut query = BTreeMap::new();
        assert_eq!(extract_version(&headers, &query), None);

        query.insert(A2A_HEADER_VERSION.to_string(), "0.9".to_string());
        assert_eq!(extract_version(&headers, &query).as_deref(), Some("0.9"));

        headers.insert(A2A_HEADER_VERSION, HeaderValue::from_static("1.0"));
        assert_eq!(extract_version(&headers, &query).as_deref(), Some("1.0"));

        let bad = HeaderValue::from_bytes(&[0xff, 0xfe]).expect("raw bytes");
        headers.insert(A2A_HEADER_VERSION, bad);
        assert_eq!(extract_version(&headers, &query).as_deref(), Some("0.9"));
    }

    #[test]
    fn extract_extensions_collects_valid_headers_and_skips_non_utf8() {
        let mut headers = HeaderMap::new();
        headers.append(A2A_HEADER_EXTENSIONS, HeaderValue::from_static("ext:a"));
        headers.append(
            A2A_HEADER_EXTENSIONS,
            HeaderValue::from_bytes(&[0xff]).expect("raw"),
        );
        headers.append(A2A_HEADER_EXTENSIONS, HeaderValue::from_static("ext:b"));
        assert_eq!(
            extract_extensions(&headers),
            vec!["ext:a".to_string(), "ext:b".to_string()]
        );
    }

    #[test]
    fn apply_a2a_service_headers_handles_empty_multiple_and_invalid_values() {
        let mut h = HeaderMap::new();
        apply_a2a_service_headers(&mut h, &[]);
        assert_eq!(
            h.get(A2A_HEADER_VERSION).and_then(|v| v.to_str().ok()),
            Some(A2A_WIRE_VERSION)
        );
        assert!(h.get(A2A_HEADER_EXTENSIONS).is_none());

        let mut h2 = HeaderMap::new();
        apply_a2a_service_headers(&mut h2, &["a".to_string(), "b".to_string()]);
        assert_eq!(
            h2.get(A2A_HEADER_EXTENSIONS).and_then(|v| v.to_str().ok()),
            Some("a,b")
        );

        let mut h3 = HeaderMap::new();
        apply_a2a_service_headers(&mut h3, &["bad\r\nheader".to_string()]);
        assert!(h3.get(A2A_HEADER_EXTENSIONS).is_none());
    }

    #[test]
    fn is_valid_host_header_blocks_injection_vectors() {
        assert!(is_valid_host_header("127.0.0.1:8080"));
        assert!(is_valid_host_header("example.com"));
        assert!(is_valid_host_header("[::1]:8080"));
        assert!(!is_valid_host_header(""));
        assert!(!is_valid_host_header("evil.com/path"));
        assert!(!is_valid_host_header("evil.com?x=1"));
        assert!(!is_valid_host_header("evil.com#frag"));
        assert!(!is_valid_host_header("user@example.com"));
        assert!(!is_valid_host_header("evil.com\\x"));
        assert!(!is_valid_host_header("evil.com extra"));
    }

    #[test]
    fn parse_list_tasks_params_handles_valid_and_malformed_query_values() {
        let mut q = BTreeMap::new();
        q.insert("contextId".to_string(), "ctx-1".to_string());
        q.insert("status".to_string(), "working".to_string());
        q.insert("pageSize".to_string(), "25".to_string());
        q.insert("pageToken".to_string(), "tok".to_string());
        q.insert("historyLength".to_string(), "5".to_string());
        q.insert("includeArtifacts".to_string(), "true".to_string());

        let parsed = parse_list_tasks_params(&q);
        assert_eq!(parsed["contextId"], "ctx-1");
        assert_eq!(parsed["status"], "working");
        assert_eq!(parsed["pageSize"], 25);
        assert_eq!(parsed["pageToken"], "tok");
        assert_eq!(parsed["historyLength"], 5);
        assert_eq!(parsed["includeArtifacts"], true);

        let mut bad = BTreeMap::new();
        bad.insert("pageSize".to_string(), "abc".to_string());
        bad.insert("historyLength".to_string(), "999999999999999".to_string());
        bad.insert("includeArtifacts".to_string(), "yes".to_string());
        let parsed_bad = parse_list_tasks_params(&bad);
        assert!(parsed_bad.get("pageSize").is_none());
        assert!(parsed_bad.get("historyLength").is_none());
        assert!(parsed_bad.get("includeArtifacts").is_none());
    }

    #[tokio::test]
    async fn http_json_and_error_responses_preserve_wire_contract() {
        let err = a2a_error(
            error_codes::METHOD_NOT_FOUND,
            404,
            "NOT_FOUND",
            "missing",
            "METHOD_NOT_FOUND",
            "a2a-protocol.org",
        );
        let resp = http_a2a_error_response(err);
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some(A2A_MEDIA_TYPE)
        );
        let body = to_bytes(resp.into_body(), 16 * 1024).await.expect("bytes");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(json["error"]["code"], 404);

        let bad_status_err = a2a_error(0, 9999, "INTERNAL", "bad", "INTERNAL", "animus.wiki");
        let resp500 = http_a2a_error_response(bad_status_err);
        assert_eq!(resp500.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let ser_fail = http_json_response(StatusCode::OK, HeaderMap::new(), &FailingSerialize);
        assert_eq!(ser_fail.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn build_a2a_sse_stream_terminates_on_closing_event_and_wraps_jsonrpc() {
        let (tx, rx) = broadcast::channel(4);
        let sse = build_a2a_sse_stream(
            vec![sample_terminal_message()],
            Some(rx),
            Some(JsonRpcId::Number(7)),
        );
        drop(tx);
        let resp = sse.into_response();
        let bytes = to_bytes(resp.into_body(), 64 * 1024)
            .await
            .expect("sse bytes");
        let text = String::from_utf8(bytes.to_vec()).expect("utf8");
        assert!(text.contains("\"jsonrpc\":\"2.0\""));
        assert!(text.contains("\"id\":7"));
    }
}
