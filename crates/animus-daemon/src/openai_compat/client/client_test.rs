use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn sample_payload() -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: "test-model".to_string(),
        messages: vec![ChatMessage {
            role: "user".to_string(),
            content: Some("hi".to_string()),
            tool_calls: None,
            tool_call_id: None,
        }],
        tools: Vec::new(),
        tool_choice: None,
        reasoning_effort: None,
        stream: Some(true),
    }
}

async fn spawn_mock_http_server(
    content_type: &'static str,
    chunks: Vec<Vec<u8>>,
) -> Result<String, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut req_buf = [0u8; 4096];
            let _ = socket.read(&mut req_buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            );
            let _ = socket.write_all(header.as_bytes()).await;
            for chunk in chunks {
                let prefix = format!("{:x}\r\n", chunk.len());
                let _ = socket.write_all(prefix.as_bytes()).await;
                let _ = socket.write_all(&chunk).await;
                let _ = socket.write_all(b"\r\n").await;
                let _ = socket.flush().await;
            }
            let _ = socket.write_all(b"0\r\n\r\n").await;
            let _ = socket.shutdown().await;
        }
    });
    Ok(format!("http://{addr}/v1/chat/completions"))
}

async fn spawn_raw_http_server(raw_response: String) -> Result<String, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut req_buf = [0u8; 4096];
            let _ = socket.read(&mut req_buf).await;
            let _ = socket.write_all(raw_response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    Ok(format!("http://{addr}/v1/chat/completions"))
}

#[test]
fn build_completions_url_normalizes_and_rejects_invalid_schemes() {
    assert_eq!(
        build_completions_url("https://api.example.com/v1/")
            .ok()
            .as_deref(),
        Some("https://api.example.com/v1/chat/completions")
    );
    assert_eq!(
        build_completions_url("http://127.0.0.1:8080/v1/chat/completions/")
            .ok()
            .as_deref(),
        Some("http://127.0.0.1:8080/v1/chat/completions")
    );
    assert!(matches!(
        build_completions_url("ftp://example.com/v1"),
        Err(DaemonError::BadRequest(_))
    ));
    assert!(matches!(
        build_completions_url("file:///etc/passwd"),
        Err(DaemonError::BadRequest(_))
    ));
    assert!(matches!(
        build_completions_url("   "),
        Err(DaemonError::BadRequest(_))
    ));
    assert!(matches!(
        build_completions_url("http://[::1"),
        Err(DaemonError::BadRequest(_))
    ));
}

#[test]
fn redact_secret_handles_empty_and_repeated_secrets() {
    assert_eq!(redact_secret("hello world", ""), "hello world");
    assert_eq!(
        redact_secret("err=sk-test-123 and sk-test-123", "sk-test-123"),
        "err=[REDACTED] and [REDACTED]"
    );
    assert_eq!(redact_secret("clean", "sk-test-123"), "clean");
}

#[tokio::test]
async fn stream_parses_sse_text_thinking_tool_calls_and_usage(
) -> Result<(), Box<dyn std::error::Error>> {
    let chunks = vec![
        b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan \"}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"content\":\"world\",\"tool_calls\":[{\"index\":0,\"id\":\"tc_1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"a.txt\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":8,\"total_tokens\":20}}\n\n".to_vec(),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let endpoint = spawn_mock_http_server("text/event-stream", chunks).await?;
    let client = build_http_client(5_000)?;
    let (_tx, mut cancel_rx) = watch::channel(false);

    let mut events = Vec::new();
    let outcome = send_chat_completion_stream(
        &client,
        &endpoint,
        "",
        &sample_payload(),
        256 * 1024,
        &mut cancel_rx,
        |ev| events.push(ev),
    )
    .await?;

    assert!(outcome.streamed_text);
    assert!(outcome.streamed_thinking);
    assert_eq!(
        events,
        vec![
            StreamEvent::ThinkingDelta("plan ".to_string()),
            StreamEvent::TextDelta("Hello ".to_string()),
            StreamEvent::TextDelta("world".to_string()),
        ]
    );
    let choice = outcome.response.choices.first().ok_or("missing choice")?;
    assert_eq!(choice.message.content.as_deref(), Some("Hello world"));
    assert_eq!(choice.finish_reason.as_deref(), Some("tool_calls"));
    let calls = choice
        .message
        .tool_calls
        .as_ref()
        .ok_or("missing tool_calls")?;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "tc_1");
    assert_eq!(calls[0].function.name, "read_file");
    assert_eq!(calls[0].function.arguments, "{\"path\":\"a.txt\"}");
    assert_eq!(
        outcome.response.usage,
        Some(ChatUsage {
            prompt_tokens: 12,
            completion_tokens: 8,
            total_tokens: 20,
        })
    );
    Ok(())
}

#[tokio::test]
async fn stream_falls_back_to_non_streaming_json() -> Result<(), Box<dyn std::error::Error>> {
    let body = serde_json::json!({
        "choices": [{
            "message": { "content": "plain reply" },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 5, "completion_tokens": 3, "total_tokens": 8 }
    })
    .to_string();
    let endpoint = spawn_mock_http_server("application/json", vec![body.into_bytes()]).await?;
    let client = build_http_client(5_000)?;
    let (_tx, mut cancel_rx) = watch::channel(false);
    let outcome = send_chat_completion_stream(
        &client,
        &endpoint,
        "",
        &sample_payload(),
        64 * 1024,
        &mut cancel_rx,
        |_| {},
    )
    .await?;
    assert!(!outcome.streamed_text);
    assert_eq!(
        outcome
            .response
            .choices
            .first()
            .and_then(|c| c.message.content.as_deref()),
        Some("plain reply")
    );
    Ok(())
}

#[tokio::test]
async fn sse_handles_split_utf8_crlf_comments_sparse_tools_and_eof_without_newline(
) -> Result<(), Box<dyn std::error::Error>> {
    let part1 =
        b": keep-alive\r\ndata:   \r\ndata: {\"choices\":[{\"delta\":{\"content\":\"hi \xF0\x9F"
            .to_vec();
    let part2 = b"\x9A\x80\",\"tool_calls\":[{\"index\":42,\"function\":{\"name\":\"b\",\"arguments\":\"{}\"}}]}}]}\r\n".to_vec();
    let part3 = b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":3,\"function\":{\"name\":\"a\",\"arguments\":\"{}\"}}]}}]}".to_vec();

    let endpoint = spawn_mock_http_server("text/event-stream", vec![part1, part2, part3]).await?;
    let client = build_http_client(5_000)?;
    let (_tx, mut cancel_rx) = watch::channel(false);
    let outcome = send_chat_completion_stream(
        &client,
        &endpoint,
        "",
        &sample_payload(),
        64 * 1024,
        &mut cancel_rx,
        |_| {},
    )
    .await?;
    let choice = outcome.response.choices.first().ok_or("missing choice")?;
    assert_eq!(choice.message.content.as_deref(), Some("hi 🚀"));
    let calls = choice.message.tool_calls.as_ref().ok_or("missing tools")?;
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].id, "call_0");
    assert_eq!(calls[0].kind, "function");
    assert_eq!(calls[0].function.name, "a");
    assert_eq!(calls[1].id, "call_1");
    assert_eq!(calls[1].function.name, "b");
    Ok(())
}

#[tokio::test]
async fn denies_redirects_oversized_responses_and_redacts_http_errors(
) -> Result<(), Box<dyn std::error::Error>> {
    let client = build_http_client(5_000)?;
    let (_tx, mut cancel_rx) = watch::channel(false);

    let redir_url = spawn_raw_http_server(
        "HTTP/1.1 302 Found\r\nLocation: https://evil.example.com\r\nContent-Length: 0\r\n\r\n"
            .to_string(),
    )
    .await?;
    let err = send_chat_completion_stream(
        &client,
        &redir_url,
        "sk-secret-xyz",
        &sample_payload(),
        4096,
        &mut cancel_rx,
        |_| {},
    )
    .await;
    assert!(matches!(err, Err(DaemonError::SecurityViolation(_))));

    let err_body = format!("upstream leaked sk-secret-xyz {}", "x".repeat(700));
    let err_url = spawn_raw_http_server(format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{}",
        err_body.len(),
        err_body
    ))
    .await?;
    let err = send_chat_completion_stream(
        &client,
        &err_url,
        "sk-secret-xyz",
        &sample_payload(),
        4096,
        &mut cancel_rx,
        |_| {},
    )
    .await;
    match err {
        Err(DaemonError::ServiceUnavailable(msg)) => {
            assert!(!msg.contains("sk-secret-xyz"));
            assert!(msg.contains("[REDACTED]"));
            assert!(msg.len() < 600);
        }
        other => panic!("expected redacted ServiceUnavailable, got {other:?}"),
    }

    let huge_url = spawn_raw_http_server(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 999999\r\n\r\n{}"
            .to_string(),
    )
    .await?;
    let err = send_chat_completion_stream(
        &client,
        &huge_url,
        "",
        &sample_payload(),
        1024,
        &mut cancel_rx,
        |_| {},
    )
    .await;
    assert!(matches!(err, Err(DaemonError::ServiceUnavailable(_))));
    Ok(())
}

#[tokio::test]
async fn rejects_oversized_sse_line_malformed_sse_and_precancelled_turn(
) -> Result<(), Box<dyn std::error::Error>> {
    let client = build_http_client(5_000)?;
    let (tx, mut cancel_rx) = watch::channel(true);
    let err = send_chat_completion_stream(
        &client,
        "http://127.0.0.1:9/v1/chat/completions",
        "",
        &sample_payload(),
        4096,
        &mut cancel_rx,
        |_| {},
    )
    .await;
    assert!(matches!(err, Err(DaemonError::ServiceUnavailable(m)) if m.contains("cancelled")));
    drop(tx);

    let (_tx2, mut cancel_rx2) = watch::channel(false);
    let bad_sse_url =
        spawn_mock_http_server("text/event-stream", vec![b"data: {not json}\n\n".to_vec()]).await?;
    let err = send_chat_completion_stream(
        &client,
        &bad_sse_url,
        "sk-sse-key",
        &sample_payload(),
        4096,
        &mut cancel_rx2,
        |_| {},
    )
    .await;
    assert!(
        matches!(err, Err(DaemonError::ServiceUnavailable(m)) if m.contains("invalid SSE JSON"))
    );

    let long_line = format!("data: {}\n", "a".repeat(2048));
    let long_sse_url =
        spawn_mock_http_server("text/event-stream", vec![long_line.into_bytes()]).await?;
    let err = send_chat_completion_stream(
        &client,
        &long_sse_url,
        "",
        &sample_payload(),
        4096,
        &mut cancel_rx2,
        |_| {},
    )
    .await;
    assert!(err.is_err());
    Ok(())
}
