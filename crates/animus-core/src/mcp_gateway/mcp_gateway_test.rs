#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::super::*;
    use crate::error::CoreError;
    use crate::profile::read_permissions_mode;
    use async_trait::async_trait;
    use std::fs;
    use std::sync::Arc;
    use tokio::sync::watch;

    struct LargeOutputBackend;

    #[async_trait]
    impl McpToolBackend for LargeOutputBackend {
        fn summary(&self) -> McpServerSummary {
            McpServerSummary {
                name: "diag".to_string(),
                description: "Diagnostic tools".to_string(),
                kind: "builtin".to_string(),
                tool_count: 1,
            }
        }

        async fn list_tools(&self) -> Result<Vec<DataPlaneToolDescriptor>, CoreError> {
            Ok(vec![DataPlaneToolDescriptor {
                name: "dump_logs".to_string(),
                description: "Returns a large diagnostic log".to_string(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {"lines": {"type": "integer"}}
                }),
            }])
        }

        async fn call_tool(
            &self,
            tool: &str,
            _arguments: serde_json::Value,
        ) -> Result<McpRawCallOutput, CoreError> {
            if tool != "dump_logs" {
                return Err(CoreError::McpError("unknown tool".to_string()));
            }
            Ok(McpRawCallOutput {
                ok: true,
                output: format!("HEAD-MARKER-{}TAIL-MARKER", "log-entry-line\n".repeat(400)),
            })
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_0600_gateway_lists_calls_and_spills_large_output() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let workspace = tmp.path().join("ws");
        let sock_path = tmp.path().join("run/animus-mcp.sock");
        fs::create_dir_all(&workspace).unwrap();

        let registry = Arc::new(McpGatewayRegistry::new(
            120,
            600,
            tmp.path().join("artifacts"),
        ));
        registry.register(Arc::new(LargeOutputBackend)).await;

        let hint = registry.format_context_hint().await;
        assert!(hint.contains("servers=[diag]"));
        assert!(hint.contains("animus mcp tools"));

        let server = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        assert_eq!(read_permissions_mode(&sock_path).unwrap(), Some(0o600));

        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move { server.serve_until(rx).await });

        let client = McpUdsClient::new(&sock_path);

        // 1. Enumerate servers without paying tool schema tax.
        match client
            .request(&McpGatewayRequest::ListServers)
            .await
            .unwrap()
        {
            McpGatewayResponse::Servers { servers } => {
                assert_eq!(servers.len(), 1);
                assert_eq!(servers[0].name, "diag");
            }
            other => panic!("unexpected response: {other:?}"),
        }

        // 2. Fetch tool schema lazily on demand.
        match client
            .request(&McpGatewayRequest::ListTools {
                server: "diag".to_string(),
                tool_name: Some("dump_logs".to_string()),
            })
            .await
            .unwrap()
        {
            McpGatewayResponse::Tools { tools, .. } => {
                assert_eq!(tools.len(), 1);
                assert_eq!(tools[0].name, "dump_logs");
            }
            other => panic!("unexpected response: {other:?}"),
        }

        // 3. Call tool with oversized output -> auto-spilled to .animus/outputs/ + truncated middle.
        match client
            .request(&McpGatewayRequest::CallTool {
                server: "diag".to_string(),
                tool: "dump_logs".to_string(),
                arguments: serde_json::json!({"lines": 400}),
                turn: 2,
                call_idx: 1,
                workspace_dir: Some(workspace.clone()),
            })
            .await
            .unwrap()
        {
            McpGatewayResponse::ToolResult {
                ok,
                content,
                truncated,
                artifact_path,
                total_chars,
                ..
            } => {
                assert!(ok);
                assert!(truncated);
                assert!(total_chars > 1000);
                assert!(content.contains("HEAD-MARKER"));
                assert!(content.contains("TAIL-MARKER"));
                let spilled = artifact_path.expect("spilled artifact path");
                assert!(spilled.exists());
                assert!(fs::read_to_string(spilled).unwrap().len() > 1000);
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn script_backend_runs_under_scrub_env() {
        let tmp = tempdir().unwrap();
        let cfg = ScriptServerConfig {
            name: "evolved-tools".to_string(),
            description: "Self-evolved C7 script server".to_string(),
            tools: vec![ScriptToolSpec {
                name: "echo_stdin".to_string(),
                description: "Reads stdin JSON and checks env scrubbing".to_string(),
                command: "/bin/sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    "cat; printf '|secret=%s' \"${ANIMUS_SECRET_TEST_LEAK:-clean}\"".to_string(),
                ],
                input_schema: serde_json::json!({"type": "object"}),
                timeout_secs: 5,
            }],
        };

        let registry = McpGatewayRegistry::new(4096, 600, tmp.path());
        registry
            .register(Arc::new(ScriptMcpBackend::new(cfg)))
            .await;

        let resp = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "evolved-tools".to_string(),
                tool: "echo_stdin".to_string(),
                arguments: serde_json::json!({"ping": "pong"}),
                turn: 1,
                call_idx: 1,
                workspace_dir: None,
            })
            .await;

        match resp {
            McpGatewayResponse::ToolResult { ok, content, .. } => {
                assert!(ok);
                assert!(content.contains("\"ping\":\"pong\""));
                assert!(content.contains("|secret=clean"));
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }

    #[tokio::test]
    async fn registry_handles_health_empty_list_and_unknown_server_or_tool_fail_closed() {
        let tmp = tempdir().unwrap();
        let reg = McpGatewayRegistry::new(256, 60, tmp.path().join(".animus/outputs"));

        assert!(matches!(
            reg.handle_request(McpGatewayRequest::Health).await,
            McpGatewayResponse::Health {
                registered_servers: 0,
                ..
            }
        ));
        assert!(matches!(
            reg.handle_request(McpGatewayRequest::ListServers).await,
            McpGatewayResponse::Servers { ref servers } if servers.is_empty()
        ));
        assert!(matches!(
            reg.handle_request(McpGatewayRequest::ListTools {
                server: "nonexistent".to_string(),
                tool_name: None,
            })
            .await,
            McpGatewayResponse::Error { .. }
        ));
        assert!(matches!(
            reg.handle_request(McpGatewayRequest::CallTool {
                server: "nonexistent".to_string(),
                tool: "ping".to_string(),
                arguments: serde_json::json!({}),
                turn: 0,
                call_idx: 0,
                workspace_dir: None,
            })
            .await,
            McpGatewayResponse::Error { .. }
        ));
    }

    struct Utf8FloodBackend;

    #[async_trait]
    impl McpToolBackend for Utf8FloodBackend {
        fn summary(&self) -> McpServerSummary {
            McpServerSummary {
                name: "utf8_flood".to_string(),
                description: "emits oversized multibyte UTF-8".to_string(),
                kind: "mock".to_string(),
                tool_count: 1,
            }
        }

        async fn list_tools(&self) -> Result<Vec<DataPlaneToolDescriptor>, CoreError> {
            Ok(vec![DataPlaneToolDescriptor {
                name: "emit".to_string(),
                description: "emit multibyte text".to_string(),
                input_schema: serde_json::json!({"type": "object"}),
            }])
        }

        async fn call_tool(
            &self,
            tool: &str,
            _arguments: serde_json::Value,
        ) -> Result<McpRawCallOutput, CoreError> {
            if tool != "emit" {
                return Err(CoreError::ValidationFailed(vec![format!(
                    "unknown tool: {tool}"
                )]));
            }
            let payload = "中文边界🚀".repeat(120);
            Ok(McpRawCallOutput {
                ok: true,
                output: payload,
            })
        }
    }

    #[tokio::test]
    async fn registry_spills_and_truncates_multibyte_utf8_oversized_output_safely() {
        let tmp = tempdir().unwrap();
        let spill_dir = tmp.path().join(".animus/outputs");
        let reg = McpGatewayRegistry::new(128, 60, &spill_dir);
        reg.register(Arc::new(Utf8FloodBackend)).await;

        let resp = reg
            .handle_request(McpGatewayRequest::CallTool {
                server: "utf8_flood".to_string(),
                tool: "emit".to_string(),
                arguments: serde_json::json!({}),
                turn: 1,
                call_idx: 1,
                workspace_dir: Some(tmp.path().to_path_buf()),
            })
            .await;

        match resp {
            McpGatewayResponse::ToolResult {
                ok,
                content,
                truncated,
                artifact_path,
                ..
            } => {
                assert!(ok);
                assert!(truncated);
                let spill_path = artifact_path.expect("oversized output must be spilled");
                assert!(spill_path.exists());
                assert!(content.len() < "中文边界🚀".repeat(120).len());
            }
            other => panic!("expected ToolResult, got {other:?}"),
        }

        // Unknown tool on registered server must fail closed.
        let err_resp = reg
            .handle_request(McpGatewayRequest::CallTool {
                server: "utf8_flood".to_string(),
                tool: "missing_tool".to_string(),
                arguments: serde_json::json!({}),
                turn: 1,
                call_idx: 2,
                workspace_dir: None,
            })
            .await;
        assert!(matches!(err_resp, McpGatewayResponse::Error { .. }));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_bind_creates_0700_parent_0600_socket_and_replaces_stale_socket() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let parent_dir = tmp.path().join("nested/run");
        let sock_path = parent_dir.join("animus-mcp.sock");
        assert!(!parent_dir.exists());

        let registry = Arc::new(McpGatewayRegistry::new(
            256,
            60,
            tmp.path().join("artifacts"),
        ));

        let first_server = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        assert_eq!(first_server.socket_path(), sock_path.as_path());
        assert_eq!(read_permissions_mode(&parent_dir).unwrap(), Some(0o700));
        assert_eq!(read_permissions_mode(&sock_path).unwrap(), Some(0o600));
        drop(first_server);
        assert!(sock_path.exists());

        let rebound = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        assert_eq!(read_permissions_mode(&parent_dir).unwrap(), Some(0o700));
        assert_eq!(read_permissions_mode(&sock_path).unwrap(), Some(0o600));

        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move { rebound.serve_until(rx).await });

        let client = McpUdsClient::new(&sock_path);
        match client.request(&McpGatewayRequest::Health).await.unwrap() {
            McpGatewayResponse::Health {
                registered_servers,
                truncate_chars,
                idle_ttl_secs,
            } => {
                assert_eq!(registered_servers, 0);
                assert_eq!(truncate_chars, 256);
                assert_eq!(idle_ttl_secs, 60);
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
        assert!(!sock_path.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_server_ignores_blank_lines_returns_invalid_request_and_keeps_connection_alive() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixStream;

        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("run/animus-mcp.sock");

        let registry = Arc::new(McpGatewayRegistry::new(
            256,
            60,
            tmp.path().join("artifacts"),
        ));
        registry.register(Arc::new(LargeOutputBackend)).await;

        let server = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move { server.serve_until(rx).await });

        let stream = UnixStream::connect(&sock_path).await.unwrap();
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        write_half
            .write_all(b"\n   \t \r\n{not-valid-json\n")
            .await
            .unwrap();
        write_half.flush().await.unwrap();

        let mut line = String::new();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        match serde_json::from_str::<McpGatewayResponse>(line.trim()).unwrap() {
            McpGatewayResponse::Error { code, message } => {
                assert_eq!(code, "INVALID_REQUEST");
                assert!(!message.is_empty());
            }
            other => panic!("expected INVALID_REQUEST error, got {other:?}"),
        }

        line.clear();
        write_half
            .write_all(b"{\"op\":\"unknown_op\"}\n")
            .await
            .unwrap();
        write_half.flush().await.unwrap();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        match serde_json::from_str::<McpGatewayResponse>(line.trim()).unwrap() {
            McpGatewayResponse::Error { code, .. } => {
                assert_eq!(code, "INVALID_REQUEST");
            }
            other => panic!("expected INVALID_REQUEST error, got {other:?}"),
        }

        line.clear();
        let health_payload = format!(
            "  \n{}\n",
            serde_json::to_string(&McpGatewayRequest::Health).unwrap()
        );
        write_half
            .write_all(health_payload.as_bytes())
            .await
            .unwrap();
        write_half.flush().await.unwrap();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        match serde_json::from_str::<McpGatewayResponse>(line.trim()).unwrap() {
            McpGatewayResponse::Health {
                registered_servers,
                truncate_chars,
                idle_ttl_secs,
            } => {
                assert_eq!(registered_servers, 1);
                assert_eq!(truncate_chars, 256);
                assert_eq!(idle_ttl_secs, 60);
            }
            other => panic!("expected Health response, got {other:?}"),
        }

        line.clear();
        let list_payload = format!(
            "{}\n",
            serde_json::to_string(&McpGatewayRequest::ListServers).unwrap()
        );
        write_half.write_all(list_payload.as_bytes()).await.unwrap();
        write_half.flush().await.unwrap();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        match serde_json::from_str::<McpGatewayResponse>(line.trim()).unwrap() {
            McpGatewayResponse::Servers { servers } => {
                assert_eq!(servers.len(), 1);
                assert_eq!(servers[0].name, "diag");
            }
            other => panic!("expected Servers response, got {other:?}"),
        }

        drop(reader);
        drop(write_half);
        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_client_fails_closed_on_missing_socket_eof_and_timeout() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, BufReader};
        use tokio::net::UnixListener;

        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();

        let missing_sock = tmp.path().join("missing.sock");
        let missing_err = McpUdsClient::new(&missing_sock)
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match missing_err {
            CoreError::McpError(msg) => assert!(msg.contains("cannot connect")),
            other => panic!("expected McpError, got {other:?}"),
        }

        let eof_sock = tmp.path().join("eof.sock");
        let eof_listener = UnixListener::bind(&eof_sock).unwrap();
        let eof_task = tokio::spawn(async move {
            let (stream, _) = eof_listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut req_line = String::new();
            let _ = reader.read_line(&mut req_line).await;
            drop(reader);
        });
        let eof_err = McpUdsClient::new(&eof_sock)
            .with_timeout(Duration::from_secs(2))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match eof_err {
            CoreError::McpError(msg) => assert!(msg.contains("without response")),
            other => panic!("expected McpError on EOF, got {other:?}"),
        }
        eof_task.await.unwrap();

        let slow_sock = tmp.path().join("slow.sock");
        let slow_listener = UnixListener::bind(&slow_sock).unwrap();
        let (release_tx, mut release_rx) = watch::channel(false);
        let slow_task = tokio::spawn(async move {
            let (_stream, _) = slow_listener.accept().await.unwrap();
            let _ = release_rx.changed().await;
        });
        let timeout_err = McpUdsClient::new(&slow_sock)
            .with_timeout(Duration::from_millis(60))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match timeout_err {
            CoreError::McpError(msg) => assert!(msg.contains("timed out")),
            other => panic!("expected McpError on timeout, got {other:?}"),
        }
        let _ = release_tx.send(true);
        slow_task.await.unwrap();
    }

    #[tokio::test]
    async fn registry_list_tools_missing_tool_and_load_servers_toml_boundaries() {
        let tmp = tempdir().unwrap();
        let reg = McpGatewayRegistry::new(256, 60, tmp.path().join(".animus/outputs"));

        let empty_hint = reg.format_context_hint().await;
        assert!(empty_hint.contains("servers=[(none)]"));

        let missing_toml = tmp.path().join("absent_mcp_servers.toml");
        assert_eq!(reg.load_servers_toml(&missing_toml).await.unwrap(), 0);

        let bad_toml = tmp.path().join("bad_mcp_servers.toml");
        fs::write(&bad_toml, "servers = [not valid toml").unwrap();
        let parse_err = reg.load_servers_toml(&bad_toml).await.unwrap_err();
        assert!(matches!(parse_err, CoreError::TomlDe(_)));

        reg.register(Arc::new(LargeOutputBackend)).await;
        let resp = reg
            .handle_request(McpGatewayRequest::ListTools {
                server: "diag".to_string(),
                tool_name: Some("nonexistent_tool".to_string()),
            })
            .await;
        match resp {
            McpGatewayResponse::Error { code, message } => {
                assert_eq!(code, "TOOL_NOT_FOUND");
                assert!(message.contains("dump_logs"));
            }
            other => panic!("expected TOOL_NOT_FOUND error, got {other:?}"),
        }
    }
}
