#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::super::*;

    #[test]
    fn initialize_params_camel_and_snake_and_rejection() {
        let camel: AcpInitializeParams = serde_json::from_value(json!({
            "protocolVersion": 2,
            "clientInfo": { "name": "cli", "version": "1.0.0" },
            "clientCapabilities": { "fs": true }
        }))
        .unwrap();
        let snake: AcpInitializeParams = serde_json::from_value(json!({
            "protocol_version": 2,
            "client_info": { "name": "cli", "version": "1.0.0" },
            "client_capabilities": { "fs": true }
        }))
        .unwrap();
        assert_eq!(camel, snake);

        assert!(serde_json::from_value::<AcpInitializeParams>(json!({
            "clientInfo": { "name": "cli", "version": "1.0.0" }
        }))
        .is_err());
        assert!(serde_json::from_value::<AcpInitializeParams>(json!({
            "protocolVersion": 1
        }))
        .is_err());
        assert!(serde_json::from_value::<AcpInitializeParams>(json!(["not-object"])).is_err());
        assert!(serde_json::from_value::<AcpInitializeParams>(json!(null)).is_err());
    }

    #[test]
    fn initialize_result_and_capabilities_variants_and_helpers() {
        let camel: AcpInitializeResult = serde_json::from_value(json!({
            "protocolVersion": 1,
            "agentInfo": { "name": "agent", "version": "2.0" },
            "agentCapabilities": {
                "loadSession": true,
                "mcpCapabilities": { "http": true, "sse": false },
                "promptCapabilities": { "image": true },
                "sessionCapabilities": { "resume": true },
                "_meta": { "antigravity": { "tier": true, "systemPrompt": { "append": true } } }
            },
            "authMethods": [{ "id": "oauth" }]
        }))
        .unwrap();
        let snake: AcpInitializeResult = serde_json::from_value(json!({
            "protocol_version": 1,
            "agent_info": { "name": "agent", "version": "2.0" },
            "agent_capabilities": {
                "load_session": true,
                "mcp_capabilities": { "http": true, "sse": false },
                "prompt_capabilities": { "image": true },
                "session_capabilities": { "resume": true },
                "meta": { "antigravity": { "tier": true, "system_prompt": { "append": true } } }
            },
            "auth_methods": [{ "id": "oauth" }]
        }))
        .unwrap();
        assert_eq!(camel.protocol_version, snake.protocol_version);
        assert_eq!(camel.agent_info, snake.agent_info);
        assert_eq!(camel.auth_methods, snake.auth_methods);
        assert!(camel.agent_capabilities.supports_http_mcp());
        assert!(camel.agent_capabilities.supports_system_prompt_append());
        assert!(snake.agent_capabilities.supports_system_prompt_append());

        let malformed_meta = AcpAgentCapabilities {
            meta: Some(json!({ "antigravity": "not-an-object" })),
            ..Default::default()
        };
        assert!(!malformed_meta.supports_http_mcp());
        assert!(!malformed_meta.supports_system_prompt_append());

        let wrong_field_meta = AcpAgentCapabilities {
            meta: Some(json!({ "antigravity": { "systemPrompt": { "append": "yes" } } })),
            ..Default::default()
        };
        assert!(!wrong_field_meta.supports_system_prompt_append());

        assert!(serde_json::from_value::<AcpInitializeResult>(json!({})).is_err());
        assert!(serde_json::from_value::<AcpInitializeResult>(json!(42)).is_err());
        assert!(serde_json::from_value::<AcpAgentCapabilities>(json!("bad")).is_err());
    }

    #[test]
    fn session_new_request_to_wire_params_permutations() {
        let base = SessionNewRequest::new("workspace", "http://127.0.0.1:9000/mcp");
        let wire = base.to_wire_params();
        assert_eq!(wire["cwd"], "workspace");
        assert!(wire.get("additionalDirectories").is_none());
        assert_eq!(wire["mcpServers"].as_array().unwrap().len(), 1);
        assert_eq!(wire["mcpServers"][0]["name"], "animus-control-plane");
        assert_eq!(
            wire["_meta"]["antigravity"]["systemPrompt"]["append"],
            DEFAULT_SYSTEM_PROMPT_APPEND
        );

        let custom = SessionNewRequest {
            cwd: "workspace".to_string(),
            additional_directories: vec!["extra-a".to_string()],
            control_plane_mcp_url: None,
            extra_mcp_servers: vec![
                AcpMcpServerSpec::Http {
                    name: "ext-http".to_string(),
                    url: "http://127.0.0.1:9001/mcp".to_string(),
                    headers: vec![AcpHttpHeader {
                        name: "X-Test".to_string(),
                        value: "1".to_string(),
                    }],
                },
                AcpMcpServerSpec::Stdio {
                    name: "ext-stdio".to_string(),
                    command: "mcp-bin".to_string(),
                    args: vec!["--flag".to_string()],
                    env: vec![AcpEnvPair {
                        name: "MODE".to_string(),
                        value: "test".to_string(),
                    }],
                },
            ],
            system_prompt_append: Some("custom prompt".to_string()),
        };
        let wire = custom.to_wire_params();
        assert_eq!(wire["additionalDirectories"], json!(["extra-a"]));
        assert_eq!(wire["mcpServers"].as_array().unwrap().len(), 2);
        assert_eq!(
            wire["_meta"]["antigravity"]["systemPrompt"]["append"],
            "custom prompt"
        );
    }

    #[test]
    fn content_block_and_permission_decision_deserialization() {
        let text: AcpContentBlock =
            serde_json::from_value(json!({ "type": "text", "text": "hello" })).unwrap();
        assert_eq!(text, AcpContentBlock::text("hello"));

        let img_camel: AcpContentBlock = serde_json::from_value(json!({
            "type": "image",
            "data": "YWJj",
            "mimeType": "image/png"
        }))
        .unwrap();
        let img_snake: AcpContentBlock = serde_json::from_value(json!({
            "type": "image",
            "data": "YWJj",
            "mime_type": "image/png"
        }))
        .unwrap();
        assert_eq!(img_camel, img_snake);

        let res: AcpContentBlock = serde_json::from_value(json!({
            "type": "resource",
            "resource": { "uri": "file://doc.txt", "mime_type": "text/plain", "text": "body" }
        }))
        .unwrap();
        assert_eq!(
            res,
            AcpContentBlock::Resource {
                resource: AcpEmbeddedResource {
                    uri: "file://doc.txt".to_string(),
                    mime_type: Some("text/plain".to_string()),
                    text: Some("body".to_string()),
                }
            }
        );

        assert!(serde_json::from_value::<AcpContentBlock>(json!({ "type": "audio" })).is_err());
        assert!(serde_json::from_value::<AcpContentBlock>(json!({ "type": "text" })).is_err());

        let dec_camel: AcpPermissionDecision = serde_json::from_value(json!({
            "outcome": "allow",
            "optionId": "opt-1",
            "meta": { "k": "v" }
        }))
        .unwrap();
        let dec_snake: AcpPermissionDecision = serde_json::from_value(json!({
            "outcome": "allow",
            "option_id": "opt-1",
            "_meta": { "k": "v" }
        }))
        .unwrap();
        assert_eq!(dec_camel, dec_snake);
        assert_eq!(
            dec_camel.meta,
            BTreeMap::from([("k".to_string(), json!("v"))])
        );
    }

    #[test]
    fn parse_params_covers_all_update_variants_and_malformed_inputs() {
        assert!(AcpSessionUpdateEvent::parse_params(&json!({})).is_none());
        assert!(
            AcpSessionUpdateEvent::parse_params(&json!({ "sessionId": 123, "update": {} }))
                .is_none()
        );
        assert!(AcpSessionUpdateEvent::parse_params(&json!({ "sessionId": "s1" })).is_none());

        let msg = AcpSessionUpdateEvent::parse_params(&json!({
            "session_id": "s1",
            "update": { "sessionUpdate": "agent_message_chunk", "content": { "text": "hi" }, "text": "fallback" }
        }))
        .unwrap();
        assert_eq!(
            msg.update,
            AcpSessionUpdate::AgentMessageChunk {
                text: "hi".to_string()
            }
        );

        let thought = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "type": "agent_thought_chunk", "text": "thinking" }
        }))
        .unwrap();
        assert_eq!(
            thought.update,
            AcpSessionUpdate::AgentThoughtChunk {
                text: "thinking".to_string()
            }
        );

        let tool = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "session_update": "tool_call", "id": "tc-1", "toolName": "read", "input": { "a": 1 } }
        }))
        .unwrap();
        assert!(matches!(
            tool.update,
            AcpSessionUpdate::ToolCall { tool_call_id, name, raw_input: Some(_), .. }
            if tool_call_id == "tc-1" && name == "read"
        ));

        let tool_upd = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "tool_call_update", "tool_call_id": "tc-1", "status": "done", "raw_output": { "ok": true } }
        }))
        .unwrap();
        assert!(matches!(
            tool_upd.update,
            AcpSessionUpdate::ToolCallUpdate { status: Some(s), raw_output: Some(_), .. } if s == "done"
        ));

        let usage_obj = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "usage_update", "inputTokens": 100, "contextWindow": 1000, "output_tokens": 50, "cache_read_tokens": 10, "cost": { "amount": 0.25 } }
        }))
        .unwrap();
        assert_eq!(
            usage_obj.update,
            AcpSessionUpdate::UsageUpdate {
                used: 100,
                size: 1000,
                input_tokens: 100,
                output_tokens: 50,
                cache_read_tokens: 10,
                cost: Some(0.25),
            }
        );

        let usage_num = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "usage_update", "used": -5, "cost": 1.5 }
        }))
        .unwrap();
        assert_eq!(
            usage_num.update,
            AcpSessionUpdate::UsageUpdate {
                used: 0,
                size: 0,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cost: Some(1.5),
            }
        );

        let plan = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "plan", "entries": "not-array" }
        }))
        .unwrap();
        assert_eq!(plan.update, AcpSessionUpdate::Plan { entries: vec![] });

        let cfg = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "config_option_update", "options": [1] }
        }))
        .unwrap();
        assert_eq!(
            cfg.update,
            AcpSessionUpdate::ConfigOptionUpdate {
                options: vec![json!(1)]
            }
        );

        let mode = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "current_mode_update", "mode_id": "plan" }
        }))
        .unwrap();
        assert_eq!(
            mode.update,
            AcpSessionUpdate::CurrentModeUpdate {
                mode_id: "plan".to_string()
            }
        );

        let cmds = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "available_commands_update", "commands": ["help"] }
        }))
        .unwrap();
        assert_eq!(
            cmds.update,
            AcpSessionUpdate::AvailableCommandsUpdate {
                commands: vec![json!("help")]
            }
        );

        let unk = AcpSessionUpdateEvent::parse_params(&json!({
            "sessionId": "s1",
            "update": 42
        }))
        .unwrap();
        assert_eq!(
            unk.update,
            AcpSessionUpdate::Unknown {
                update_type: "unknown".to_string(),
                raw: json!(42),
            }
        );
    }
}
