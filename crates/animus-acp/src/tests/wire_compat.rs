#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use animus_protocol::{AcpConfig, Channel};

    use crate::*;

    #[tokio::test]
    async fn agy_1_5_22_verbatim_dual_case_initialize_deserializes_cleanly() {
        // Exact verbatim `initialize` JSON-RPC response captured from live `agy 1.5.22 acp --stdio --process-per-session`.
        const VERBATIM_AGY_1_5_22_INIT_FRAME: &str = r#"{"jsonrpc":"2.0","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"load_session":true,"promptCapabilities":{"image":true,"audio":false,"embeddedContext":true},"sessionCapabilities":{"resume":{},"close":{},"load":{},"list":{},"additionalDirectories":{}},"session_capabilities":{"resume":{},"close":{},"load":{},"list":{},"additionalDirectories":{}},"mcpCapabilities":{"http":true},"mcp_capabilities":{"http":true},"auth":{"logout":{}},"_meta":{"antigravity":{"tier":true,"systemPrompt":{"append":true}}}},"agentInfo":{"name":"Antigravity ACP Server","version":"1.5.22"},"authMethods":[{"id":"oauth-personal","name":"Log in with Google","description":"Log in with your Google account"},{"id":"oauth-business","name":"Log in with Gemini Enterprise","description":"Log in with your Gemini Enterprise account"},{"id":"gemini-api-key","name":"Gemini API key","description":"Use an API key with Gemini Developer API"},{"id":"agent-platform","name":"Gemini Enterprise Agent Platform","description":"Use Gemini Enterprise Agent Platform (formerly Vertex AI) with Application Default Credentials"}]},"id":1}"#;

        let frame: serde_json::Value =
            serde_json::from_str(VERBATIM_AGY_1_5_22_INIT_FRAME).expect("valid JSON-RPC frame");
        let parsed: AcpInitializeResult =
            serde_json::from_value(frame["result"].clone()).expect("dual-case init must parse");
        assert_eq!(parsed.protocol_version, 1);
        assert_eq!(parsed.agent_info.name, "Antigravity ACP Server");
        assert_eq!(parsed.agent_info.version, "1.5.22");
        assert!(parsed.agent_capabilities.load_session);
        assert!(parsed.agent_capabilities.supports_http_mcp());
        assert!(parsed.agent_capabilities.supports_system_prompt_append());
        assert!(parsed.agent_capabilities.prompt_capabilities.is_some());
        assert!(parsed.agent_capabilities.session_capabilities.is_some());
        assert_eq!(parsed.auth_methods.len(), 4);

        // Also exercise through `AcpClient::initialize()` end-to-end.
        let mock = Arc::new(MockAcpTransport::new());
        let init_frame = frame.clone();
        mock.set_responder(move |req| {
            let mut reply = init_frame.clone();
            if let Some(id) = req.get("id").cloned() {
                reply["id"] = id;
            }
            vec![reply]
        });
        let client = AcpClient::from_transport(Arc::clone(&mock) as Arc<dyn AcpTransport>);
        let client_init = client
            .initialize()
            .await
            .expect("AcpClient::initialize must tolerate agy 1.5.22 dual-case payload");
        assert_eq!(client_init, parsed);
        client.close().await.unwrap();
    }

    #[test]
    fn dual_case_and_snake_case_wire_structs_tolerate_coexisting_keys() {
        // 1. Initialize result with BOTH camelCase & snake_case on every single key.
        let dual_init_json = r#"{
            "protocolVersion": 1,
            "protocol_version": 1,
            "agentInfo": {"name": "Antigravity", "version": "1.5.22"},
            "agent_info": {"name": "Antigravity", "version": "1.5.22"},
            "agentCapabilities": {
                "loadSession": true,
                "load_session": true,
                "mcpCapabilities": {"http": true, "sse": false},
                "mcp_capabilities": {"http": true, "sse": false},
                "promptCapabilities": {"image": true},
                "prompt_capabilities": {"image": true},
                "sessionCapabilities": {"resume": {}},
                "session_capabilities": {"resume": {}},
                "_meta": {
                    "antigravity": {
                        "tier": true,
                        "systemPrompt": {"append": true},
                        "system_prompt": {"append": true}
                    }
                }
            },
            "agent_capabilities": {"load_session": false},
            "authMethods": [{"id": "oauth-personal"}],
            "auth_methods": [{"id": "oauth-personal"}]
        }"#;
        let init: AcpInitializeResult =
            serde_json::from_str(dual_init_json).expect("full dual-case initialize should parse");
        assert_eq!(init.protocol_version, 1);
        assert!(init.agent_capabilities.load_session);
        assert!(init.agent_capabilities.supports_http_mcp());
        assert!(init.agent_capabilities.supports_system_prompt_append());
        assert_eq!(init.auth_methods.len(), 1);

        // Snake-case-only initialize payload.
        let snake_init_json = r#"{
            "protocol_version": 1,
            "agent_info": {"name": "SnakeAgent", "version": "1.0.0"},
            "agent_capabilities": {
                "load_session": true,
                "mcp_capabilities": {"http": true},
                "_meta": {"antigravity": {"tier": true, "system_prompt": {"append": true}}}
            },
            "auth_methods": []
        }"#;
        let snake_init: AcpInitializeResult =
            serde_json::from_str(snake_init_json).expect("snake-case initialize should parse");
        assert_eq!(snake_init.agent_info.name, "SnakeAgent");
        assert!(snake_init.agent_capabilities.load_session);
        assert!(snake_init.agent_capabilities.supports_http_mcp());
        assert!(snake_init
            .agent_capabilities
            .supports_system_prompt_append());

        // 2. session/new dual-case & snake-case.
        let dual_sess_new: AcpSessionNewResult = serde_json::from_str(
            r#"{
                "sessionId": "sess-dual-1",
                "session_id": "sess-dual-1",
                "configOptions": [{"id": "model"}],
                "config_options": [{"id": "model"}]
            }"#,
        )
        .expect("dual-case session/new should parse");
        assert_eq!(dual_sess_new.session_id, "sess-dual-1");
        assert_eq!(dual_sess_new.config_options.as_ref().map(Vec::len), Some(1));

        let snake_sess_new: AcpSessionNewResult =
            serde_json::from_str(r#"{"session_id":"sess-snake-2","config_options":[]}"#)
                .expect("snake-case session/new should parse");
        assert_eq!(snake_sess_new.session_id, "sess-snake-2");

        // 3. session/prompt dual-case & snake-case.
        let dual_prompt: AcpSessionPromptResult = serde_json::from_str(
            r#"{"stopReason":"end_turn","stop_reason":"end_turn","usage":{"inputTokens":42}}"#,
        )
        .expect("dual-case session/prompt should parse");
        assert_eq!(dual_prompt.stop_reason, "end_turn");

        let snake_prompt: AcpSessionPromptResult =
            serde_json::from_str(r#"{"stop_reason":"max_tokens"}"#)
                .expect("snake-case session/prompt should parse");
        assert_eq!(snake_prompt.stop_reason, "max_tokens");

        // 4. HeadlessUsage dual-case.
        let dual_usage: HeadlessUsage = serde_json::from_str(
            r#"{
                "input_tokens": 1000,
                "inputTokens": 1000,
                "cache_read_tokens": 750,
                "cacheReadTokens": 750,
                "output_tokens": 120,
                "outputTokens": 120
            }"#,
        )
        .expect("dual-case HeadlessUsage should parse");
        assert_eq!(dual_usage.input_tokens, 1000);
        assert_eq!(dual_usage.cache_read_tokens, 750);
        assert_eq!(dual_usage.output_tokens, 120);

        // 5. AcpPermissionDecision dual-case.
        let dual_perm: AcpPermissionDecision = serde_json::from_str(
            r#"{"outcome":"selected","optionId":"allow_once","option_id":"allow_once"}"#,
        )
        .expect("dual-case AcpPermissionDecision should parse");
        assert_eq!(dual_perm.outcome, "selected");
        assert_eq!(dual_perm.option_id.as_deref(), Some("allow_once"));
    }

    #[tokio::test]
    async fn dual_case_session_update_and_request_permission_roundtrip() {
        // Dual-case `session/update` tool_call + tool_call_update + usage_update + mode/config/commands.
        let tc = AcpSessionUpdateEvent::parse_params(&serde_json::json!({
            "sessionId": "s-1",
            "session_id": "s-1",
            "update": {
                "sessionUpdate": "tool_call",
                "session_update": "tool_call",
                "toolCallId": "tc-99",
                "tool_call_id": "tc-99",
                "toolName": "write_file",
                "tool_name": "write_file",
                "rawInput": { "path": "README.md" },
                "raw_input": { "path": "README.md" }
            }
        }))
        .expect("dual-case tool_call update must parse");
        assert_eq!(tc.session_id, "s-1");
        assert!(matches!(
            tc.update,
            AcpSessionUpdate::ToolCall { ref tool_call_id, ref name, ref raw_input, .. }
                if tool_call_id == "tc-99" && name == "write_file" && raw_input.is_some()
        ));

        let tcu = AcpSessionUpdateEvent::parse_params(&serde_json::json!({
            "session_id": "s-1",
            "update": {
                "session_update": "tool_call_update",
                "tool_call_id": "tc-99",
                "status": "completed",
                "raw_input": { "path": "README.md" },
                "raw_output": { "ok": true }
            }
        }))
        .expect("snake-case tool_call_update must parse");
        assert!(matches!(
            tcu.update,
            AcpSessionUpdate::ToolCallUpdate { ref tool_call_id, ref raw_output, .. }
                if tool_call_id == "tc-99" && raw_output.is_some()
        ));

        let mode = AcpSessionUpdateEvent::parse_params(&serde_json::json!({
            "session_id": "s-1",
            "update": {
                "session_update": "current_mode_update",
                "current_mode_id": "code"
            }
        }))
        .expect("snake-case current_mode_update must parse");
        assert!(matches!(
            mode.update,
            AcpSessionUpdate::CurrentModeUpdate { ref mode_id } if mode_id == "code"
        ));

        // Dual-case `session/request_permission` agent-to-client RPC callback via AcpClient.
        let mock = Arc::new(MockAcpTransport::new());
        let handler = sync_permission_handler(Arc::new(|params: &serde_json::Value| {
            let opt = params["options"][0]
                .get("optionId")
                .or_else(|| params["options"][0].get("option_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("allow_once")
                .to_string();
            AcpPermissionDecision {
                outcome: "selected".to_string(),
                option_id: Some(opt),
                meta: Default::default(),
            }
        }));
        let client = AcpClient::from_transport_with_options(
            Arc::clone(&mock) as Arc<dyn AcpTransport>,
            std::time::Duration::from_secs(5),
            Some(handler),
        );

        mock.push_inbound(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 77,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s-1",
                "session_id": "s-1",
                "toolCall": {
                    "toolCallId": "tc-perm-1",
                    "tool_call_id": "tc-perm-1",
                    "toolName": "edit_file",
                    "tool_name": "edit_file"
                },
                "tool_call": {
                    "tool_call_id": "tc-perm-1",
                    "tool_name": "edit_file"
                },
                "options": [
                    { "optionId": "allow_once", "option_id": "allow_once", "kind": "allow_once" }
                ]
            }
        }));

        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        let sent = mock.sent_messages();
        let reply = sent
            .iter()
            .find(|m| m.get("id") == Some(&serde_json::json!(77)))
            .expect("client must reply to dual-case session/request_permission");
        assert_eq!(reply["result"]["outcome"]["outcome"], "selected");
        assert_eq!(reply["result"]["outcome"]["optionId"], "allow_once");
        client.close().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires live local agy CLI installation"]
    async fn live_agy_initialize_smoke_test() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let mut cfg = AcpProcessConfig::from_channel_spec(&spec, &AcpConfig::default()).unwrap();
        cfg.app_data_dir = "antigravity-acp-live-smoke".to_string();
        let client = AcpClient::spawn(cfg).expect("live agy should spawn");
        let init = client
            .initialize()
            .await
            .expect("AcpClient::initialize must succeed against live agy 1.5.22");
        assert_eq!(init.protocol_version, 1);
        assert!(init.agent_capabilities.load_session);
        assert!(init.agent_capabilities.supports_http_mcp());
        assert!(init.agent_capabilities.supports_system_prompt_append());
        client.close().await.unwrap();
    }

    #[test]
    fn adversarial_session_update_parse_params_rejects_malformed_and_handles_unknown() {
        for payload in [
            serde_json::json!(null),
            serde_json::json!([]),
            serde_json::json!("not-an-object"),
            serde_json::json!({}),
            serde_json::json!({ "sessionId": "sess-1" }),
            serde_json::json!({ "update": { "sessionUpdate": "agent_message_chunk" } }),
            serde_json::json!({ "sessionId": 12345, "update": { "sessionUpdate": "agent_message_chunk" } }),
        ] {
            assert!(
                AcpSessionUpdateEvent::parse_params(&payload).is_none(),
                "expected None for malformed payload: {payload}"
            );
        }

        let unknown = AcpSessionUpdateEvent::parse_params(&serde_json::json!({
            "sessionId": "sess-unknown",
            "update": {
                "sessionUpdate": "future_protocol_event_v99",
                "payload": { "nested": [1, 2, 3] }
            }
        }));
        if let Some(ev) = unknown {
            assert_eq!(ev.session_id, "sess-unknown");
        }
    }
}
