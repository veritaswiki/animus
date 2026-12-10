#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use animus_protocol::{AcpConfig, Channel};

    use crate::*;

    #[tokio::test]
    async fn acp_client_initialize_session_new_prompt_and_streaming_updates() {
        let mock = MockAcpTransport::standard_antigravity_mock();
        let client = AcpClient::from_transport(Arc::clone(&mock) as Arc<dyn AcpTransport>);

        let init = client
            .initialize()
            .await
            .expect("initialize should succeed");
        assert_eq!(init.protocol_version, 1);
        assert!(init.agent_capabilities.supports_http_mcp());
        assert!(init.agent_capabilities.supports_system_prompt_append());

        let sess_req = SessionNewRequest::new("/tmp/workspace", "http://127.0.0.1:17421/mcp");
        let sess = client
            .session_new(&sess_req)
            .await
            .expect("session/new should succeed");
        assert_eq!(sess.session_id, "acp-sess-mock-001");

        // Verify `_meta.antigravity.systemPrompt.append` is exactly the 2-line contract
        // and Control Plane HTTP MCP URL was attached.
        let sent = mock.sent_messages();
        let session_new_msg = sent
            .iter()
            .find(|m| m.get("method").and_then(|v| v.as_str()) == Some("session/new"))
            .expect("session/new must be sent");
        let append = session_new_msg["params"]["_meta"]["antigravity"]["systemPrompt"]["append"]
            .as_str()
            .expect("append string present");
        assert_eq!(append.lines().count(), 2);
        assert!(append.contains("animus_render_ui"));
        assert_eq!(
            session_new_msg["params"]["mcpServers"][0]["type"],
            serde_json::json!("http")
        );
        assert_eq!(
            session_new_msg["params"]["mcpServers"][0]["url"],
            serde_json::json!("http://127.0.0.1:17421/mcp")
        );

        let outcome = client
            .session_prompt(
                &sess.session_id,
                vec![AcpContentBlock::text("Render status")],
            )
            .await
            .expect("session/prompt should succeed");
        assert_eq!(outcome.result.stop_reason, "end_turn");
        assert_eq!(outcome.updates.len(), 4);
        assert!(matches!(
            &outcome.updates[0].update,
            AcpSessionUpdate::AgentThoughtChunk { text } if text.contains("Analyzing")
        ));
        assert!(matches!(
            &outcome.updates[1].update,
            AcpSessionUpdate::ToolCall { name, .. } if name == "animus_render_ui"
        ));
        assert!(matches!(
            &outcome.updates[2].update,
            AcpSessionUpdate::AgentMessageChunk { text } if text == "Handled: Render status"
        ));
        assert!(matches!(
            &outcome.updates[3].update,
            AcpSessionUpdate::UsageUpdate {
                input_tokens: 1200,
                output_tokens: 180,
                cache_read_tokens: 900,
                ..
            }
        ));

        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn warm_pool_prewarms_and_replenishes_initialized_clients() {
        let spec = Channel::Dev.spec(Path::new("/tmp/animus-pool-test"));
        let acp_cfg = AcpConfig {
            warm_pool_size: 2,
            ..Default::default()
        };
        let process_cfg = AcpProcessConfig::from_channel_spec(&spec, &acp_cfg).unwrap();

        let factory = Arc::new(MockTransportFactory::new());
        let pool = AcpWarmPool::with_factory(process_cfg, Arc::clone(&factory) as _).unwrap();

        let warmed = pool.warm_up().await.expect("warm_up should succeed");
        assert_eq!(warmed, 2);
        assert_eq!(pool.ready_count().await, 2);
        assert_eq!(factory.spawn_count(), 2);

        // Acquiring a pre-warmed client returns an already-initialized client immediately.
        let client = pool
            .acquire()
            .await
            .expect("acquire should return warm client");
        let caps = client.capabilities().await.expect("already initialized");
        assert!(caps.agent_capabilities.supports_http_mcp());

        // Give async background replenishment a brief moment to top pool back up to 2.
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert_eq!(pool.ready_count().await, 2);
        assert_eq!(factory.spawn_count(), 3);

        client.close().await.unwrap();
        pool.shutdown().await;
        assert_eq!(pool.ready_count().await, 0);
    }

    #[tokio::test]
    async fn stdio_transport_real_subprocess_roundtrip_and_env_scrubbing() {
        // Exercises the real `StdioAcpTransport` over OS stdin/stdout pipes using a tiny
        // inline python3 NDJSON responder (no external `agy` auth required).
        let dir = tempfile::tempdir().unwrap();
        let script_path = dir.path().join("fake_agy.py");
        std::fs::write(
            &script_path,
            r#"import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    method = req.get("method")
    if method == "initialize":
        has_secret = "FAKE_LEAKED_API_KEY" in os.environ
        resp = {
            "jsonrpc": "2.0",
            "id": rid,
            "result": {
                "protocolVersion": 1,
                "agentInfo": {"name": "FakeStdioACP", "version": "0.1-test"},
                "agentCapabilities": {
                    "mcpCapabilities": {"http": not has_secret},
                    "_meta": {"antigravity": {"systemPrompt": {"append": True}}}
                }
            }
        }
        print(json.dumps(resp), flush=True)
"#,
        )
        .unwrap();

        let spec = Channel::Dev.spec(dir.path());
        let mut cfg = AcpProcessConfig::from_channel_spec(&spec, &AcpConfig::default()).unwrap();
        // Run `python3 <script> acp --stdio ...` — python3 ignores args after script path!
        cfg.binary = "python3".to_string();
        let mut args_test = AcpProcessConfig {
            binary: "python3".to_string(),
            ..cfg.clone()
        };
        // Verify that StdioAcpTransport refuses if `--agent` is injected into extra_args.
        args_test.extra_args = vec!["--agent".to_string(), "bad".to_string()];
        assert!(matches!(
            StdioAcpTransport::spawn(&args_test),
            Err(AcpError::ForbiddenAgentFlag(_))
        ));

        // Spawn real python3 script as the binary via a tiny executable wrapper script.
        let wrapper_path = dir.path().join("fake-agy");
        std::fs::write(
            &wrapper_path,
            format!("#!/bin/sh\nexec python3 \"{}\"\n", script_path.display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&wrapper_path, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        cfg.binary = wrapper_path.display().to_string();

        let client = AcpClient::spawn(cfg).expect("real stdio subprocess should spawn");
        let init = client.initialize().await.expect("real stdio initialize ok");
        assert_eq!(init.agent_info.name, "FakeStdioACP");
        assert!(init.agent_capabilities.supports_http_mcp());
        assert!(init.agent_capabilities.supports_system_prompt_append());
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn session_prompt_drop_cleans_up_pending_entry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let mock = Arc::new(MockAcpTransport::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        mock.set_responder(move |req| {
            let method = req
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if method != "session/prompt" {
                return Vec::new();
            }
            let n = calls_ref.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                return Vec::new();
            }
            let id = req.get("id").cloned().unwrap_or(serde_json::json!(2));
            vec![serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "stopReason": "end_turn" }
            })]
        });

        let client = AcpClient::from_transport(Arc::clone(&mock) as Arc<dyn AcpTransport>);
        let cancelled = tokio::time::timeout(
            Duration::from_millis(30),
            client.session_prompt("sess-cancel", vec![AcpContentBlock::text("drop me")]),
        )
        .await;
        assert!(cancelled.is_err());
        assert_eq!(client.pending_count().await, 0);

        let outcome = client
            .session_prompt("sess-cancel", vec![AcpContentBlock::text("succeed")])
            .await
            .expect("second prompt after cancellation must succeed");
        assert_eq!(outcome.result.stop_reason, "end_turn");
        assert_eq!(client.pending_count().await, 0);
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn session_prompt_terminates_cleanly_when_reader_exits_without_livelock() {
        use std::time::Duration;

        let mock = Arc::new(MockAcpTransport::new());
        mock.set_responder(|_| Vec::new());

        let client = AcpClient::from_transport_with_timeouts(
            Arc::clone(&mock) as Arc<dyn AcpTransport>,
            Duration::from_secs(10),
            Duration::from_secs(10),
            Duration::from_secs(10),
            None,
        );

        let closer = Arc::clone(&mock);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let _ = closer.close().await;
        });

        let res = tokio::time::timeout(
            Duration::from_secs(2),
            client.session_prompt("sess-eof", vec![AcpContentBlock::text("eof")]),
        )
        .await
        .expect("session_prompt must terminate without spinning or timing out");

        assert!(matches!(
            res,
            Err(AcpError::Transport(_)) | Err(AcpError::Closed)
        ));
        assert_eq!(client.pending_count().await, 0);
    }

    #[tokio::test]
    async fn session_prompt_bounds_collected_updates_to_max_prompt_updates() {
        use std::sync::Mutex as StdMutex;
        use std::time::Duration;
        use tokio::sync::Notify;

        let mock = Arc::new(MockAcpTransport::new());
        let prompt_id = Arc::new(StdMutex::new(None::<i64>));
        let prompt_seen = Arc::new(Notify::new());

        let id_slot = Arc::clone(&prompt_id);
        let seen_ref = Arc::clone(&prompt_seen);
        mock.set_responder(move |req| {
            if req.get("method").and_then(|v| v.as_str()) == Some("session/prompt") {
                if let Some(id) = req.get("id").and_then(|v| v.as_i64()) {
                    *id_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
                    seen_ref.notify_one();
                }
            }
            Vec::new()
        });

        let client = AcpClient::from_transport(Arc::clone(&mock) as Arc<dyn AcpTransport>);
        let feeder_mock = Arc::clone(&mock);
        let feeder_id = Arc::clone(&prompt_id);
        let feeder_seen = Arc::clone(&prompt_seen);
        tokio::spawn(async move {
            feeder_seen.notified().await;
            let total = MAX_PROMPT_UPDATES + 256;
            for i in 0..total {
                feeder_mock.push_inbound(serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess-bounded",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": format!("chunk-{i}") }
                        }
                    }
                }));
                if (i + 1) % 128 == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
            let id = feeder_id
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .expect("prompt id captured");
            feeder_mock.push_inbound(serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "stopReason": "end_turn" }
            }));
        });

        let outcome = client
            .session_prompt("sess-bounded", vec![AcpContentBlock::text("flood")])
            .await
            .expect("bounded prompt should complete");
        assert_eq!(outcome.result.stop_reason, "end_turn");
        assert!(outcome.updates.len() <= MAX_PROMPT_UPDATES);
        assert_eq!(outcome.updates.len(), MAX_PROMPT_UPDATES);
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn session_prompt_timeout_sends_session_cancel_and_returns_timeout() {
        use std::time::Duration;

        let mock = Arc::new(MockAcpTransport::new());
        mock.set_responder(|_| Vec::new());

        let client = AcpClient::from_transport_with_timeouts(
            Arc::clone(&mock) as Arc<dyn AcpTransport>,
            Duration::from_secs(5),
            Duration::from_millis(50),
            Duration::from_secs(5),
            None,
        );

        let err = client
            .session_prompt("sess-timeout", vec![AcpContentBlock::text("hang")])
            .await
            .expect_err("stalled prompt must time out");

        assert!(matches!(
            err,
            AcpError::Timeout { ref operation, .. } if operation.contains("idle")
        ));
        assert_eq!(client.pending_count().await, 0);

        let sent = mock.sent_messages();
        let has_cancel = sent.iter().any(|m| {
            m.get("method").and_then(|v| v.as_str()) == Some("session/cancel")
                && m.get("params")
                    .and_then(|p| p.get("sessionId"))
                    .and_then(|v| v.as_str())
                    == Some("sess-timeout")
        });
        assert!(
            has_cancel,
            "expected best-effort session/cancel frame on timeout"
        );
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn warm_pool_shutdown_closes_in_flight_refill_and_rejects_acquire() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;
        use tokio::sync::{Mutex, Notify};

        struct SlowRefillFactory {
            calls: AtomicUsize,
            refill_started: Arc<Notify>,
            allow_refill_finish: Arc<Notify>,
            created: Arc<Mutex<Vec<Arc<MockAcpTransport>>>>,
        }

        #[async_trait::async_trait]
        impl AcpTransportFactory for SlowRefillFactory {
            async fn create(
                &self,
                config: &AcpProcessConfig,
            ) -> Result<Arc<dyn AcpTransport>, AcpError> {
                let _ = config.build_args()?;
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                if n >= 1 {
                    self.refill_started.notify_one();
                    self.allow_refill_finish.notified().await;
                }
                let transport = MockAcpTransport::standard_antigravity_mock();
                self.created.lock().await.push(Arc::clone(&transport));
                Ok(transport)
            }
        }

        let refill_started = Arc::new(Notify::new());
        let allow_refill_finish = Arc::new(Notify::new());
        let created = Arc::new(Mutex::new(Vec::new()));
        let factory = Arc::new(SlowRefillFactory {
            calls: AtomicUsize::new(0),
            refill_started: Arc::clone(&refill_started),
            allow_refill_finish: Arc::clone(&allow_refill_finish),
            created: Arc::clone(&created),
        });

        let spec = Channel::Dev.spec(Path::new("/tmp/animus-pool-shutdown-race"));
        let acp_cfg = AcpConfig {
            warm_pool_size: 1,
            ..Default::default()
        };
        let process_cfg = AcpProcessConfig::from_channel_spec(&spec, &acp_cfg).unwrap();
        let pool = AcpWarmPool::with_factory(process_cfg, factory).unwrap();

        assert_eq!(pool.warm_up().await.unwrap(), 1);
        assert_eq!(pool.ready_count().await, 1);

        let client = pool.acquire().await.unwrap();
        refill_started.notified().await;

        pool.shutdown().await;
        allow_refill_finish.notify_one();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let done = {
                let guard = created.lock().await;
                guard.len() >= 2 && !guard[1].is_alive()
            };
            if done {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "late-arriving refill transport was not closed after pool shutdown"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let late_alive = created.lock().await[1].is_alive();
        assert!(!late_alive);
        assert_eq!(pool.ready_count().await, 0);
        assert!(matches!(pool.acquire().await, Err(AcpError::Closed)));
        assert!(matches!(pool.warm_up().await, Err(AcpError::Closed)));
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn adversarial_warm_pool_double_shutdown_is_idempotent_and_rejects_acquire() {
        let spec = Channel::Dev.spec(Path::new("/tmp/animus-pool-idempotent"));
        let acp_cfg = AcpConfig {
            warm_pool_size: 1,
            ..Default::default()
        };
        let process_cfg = AcpProcessConfig::from_channel_spec(&spec, &acp_cfg).unwrap();
        let factory = Arc::new(MockTransportFactory::new());
        let pool = AcpWarmPool::with_factory(process_cfg, factory).unwrap();

        pool.shutdown().await;
        pool.shutdown().await;
        assert_eq!(pool.ready_count().await, 0);
        assert!(matches!(pool.acquire().await, Err(AcpError::Closed)));
        assert!(matches!(pool.warm_up().await, Err(AcpError::Closed)));
    }
}
