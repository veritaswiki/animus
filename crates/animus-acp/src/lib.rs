//! Isolated Antigravity ACP runtime, warm session pool, zero-API headless evaluator,
#![forbid(unsafe_code)]
//! and `transcript.jsonl` telemetry reader for Animus.
//!
//! Enforces three non-negotiable architectural invariants:
//! 1. Always pass `--process-per-session` to unlock native Streamable HTTP MCP (`mcpCapabilities.http: true`).
//! 2. Always isolate `--gemini-dir` and `--app-data-dir` per [`animus_protocol::Channel`].
//! 3. NEVER pass `--agent <custom>` (hard-code assertion against quota-consumption traps).

pub mod auth;
pub mod client;
pub mod config;
pub mod error;
pub mod headless;
pub mod protocol;
pub mod providers;
pub mod transcript;
pub mod transport;
mod wire;

pub use auth::{build_effective_search_path, fallback_binary_dirs, inspect_gemini_auth_state};
pub use client::{
    sync_permission_handler, AcpClient, AcpPromptOutcome, AcpWarmPool, AsyncPermissionHandler,
    PermissionFuture, PermissionHandler, MAX_PROMPT_UPDATES,
};
pub use config::{assert_no_agent_flag, scrub_environment, AcpLaunchSpec, AcpProcessConfig};
pub use error::AcpError;
pub use headless::{
    CommandExecutor, CommandOutput, HeadlessEvalRequest, HeadlessEvalResult, HeadlessEvalRunner,
    HeadlessUsage, TokioCommandExecutor,
};
#[cfg(any(test, feature = "test-support"))]
pub use headless::{MockCommandExecutor, RecordedInvocation};
pub use protocol::{
    AcpAgentCapabilities, AcpAgentInfo, AcpClientInfo, AcpContentBlock, AcpEmbeddedResource,
    AcpEnvPair, AcpHttpHeader, AcpInitializeParams, AcpInitializeResult, AcpMcpCapabilities,
    AcpMcpServerSpec, AcpPermissionDecision, AcpSessionNewResult, AcpSessionPromptResult,
    AcpSessionUpdate, AcpSessionUpdateEvent, AntigravityMetaCapabilities,
    AntigravitySystemPromptCapability, SessionNewRequest, DEFAULT_SYSTEM_PROMPT_APPEND,
};
pub use providers::{
    discover_local_agents, discover_local_agents_with_path, resolve_provider_binary,
    sanitize_version_output, validate_provider_args, AcpProviderRegistry, AcpProviderSpec,
    ProviderRouteDecision, ENV_ANIMUS_ACP_PROVIDER,
};
pub use transcript::{TranscriptEntry, TranscriptReader, TranscriptSummary, TranscriptToolCall};
pub use transport::{AcpTransport, AcpTransportFactory, StdioAcpTransport, StdioTransportFactory};
#[cfg(any(test, feature = "test-support"))]
pub use transport::{MockAcpTransport, MockResponder, MockTransportFactory};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Arc;

    use animus_protocol::{AcpConfig, Channel};
    use serde::Deserialize;

    use super::*;

    #[test]
    fn launch_spec_isolates_dirs_and_never_includes_agent_flag() {
        let spec = Channel::Dev.spec(Path::new("/tmp/animus-acp-test"));
        let launch = AcpProcessConfig::from_channel_spec(&spec, &AcpConfig::default())
            .unwrap()
            .to_launch_spec()
            .unwrap();

        assert_eq!(launch.binary, "agy");
        assert!(launch.args.contains(&"--process-per-session".to_string()));
        assert!(launch.args.contains(&"--gemini-dir".to_string()));
        assert!(launch.args.contains(&"antigravity-acp-dev".to_string()));
        assert!(!launch.args.iter().any(|a| a == "--agent"));
    }

    #[test]
    fn hard_guardrail_rejects_custom_agent_flag_variants() {
        let spec = Channel::Stable.spec(Path::new("/tmp/animus-acp-guard"));
        for bad_args in [
            vec!["--agent".to_string(), "custom".to_string()],
            vec!["--agent=custom".to_string()],
            vec!["-agent".to_string(), "foo".to_string()],
            vec!["--AGENT=bar".to_string()],
        ] {
            let mut cfg = AcpProcessConfig::from_channel_spec(&spec, &AcpConfig::default())
                .expect("base config valid");
            cfg.extra_args = bad_args;
            let err = cfg
                .build_args()
                .expect_err("must reject any --agent CLI flag");
            assert!(matches!(err, AcpError::ForbiddenAgentFlag(_)));
        }

        // Disabling the boolean guardrail itself must also fail.
        let raw_cfg = AcpConfig {
            forbid_custom_agent_flag: false,
            ..Default::default()
        };
        assert!(AcpProcessConfig::from_channel_spec(&spec, &raw_cfg).is_err());
    }

    #[test]
    fn environment_scrubbing_removes_secrets_and_preserves_safe_vars() {
        let source = vec![
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            ("HOME".to_string(), "/tmp/test-home".to_string()),
            ("OPENAI_API_KEY".to_string(), "redacted-dummy".to_string()),
            ("GEMINI_API_KEY".to_string(), "dummy-gemini".to_string()),
            ("GOOGLE_AUTH_SESSION".to_string(), "dummy-auth".to_string()),
            ("AWS_SECRET_ACCESS_KEY".to_string(), "dummy-aws".to_string()),
            ("GITHUB_TOKEN".to_string(), "dummy-gh".to_string()),
            (
                "CF_ACCESS_CLIENT_SECRET".to_string(),
                "dummy-cf".to_string(),
            ),
            ("LANG".to_string(), "en_US.UTF-8".to_string()),
            ("LC_ALL".to_string(), "C.UTF-8".to_string()),
        ];
        let overrides = BTreeMap::from([
            ("ANIMUS_CHANNEL".to_string(), "dev".to_string()),
            (
                "GEMINI_OAUTH_TOKEN".to_string(),
                "must-not-bypass-override".to_string(),
            ),
            ("CF_ACCESS_CLIENT_ID".to_string(), "must-block".to_string()),
        ]);
        let scrubbed = scrub_environment(source, &[], &overrides);

        assert_eq!(
            scrubbed.get("PATH").map(String::as_str),
            Some("/usr/bin:/bin")
        );
        assert_eq!(
            scrubbed.get("ANIMUS_CHANNEL").map(String::as_str),
            Some("dev")
        );
        assert_eq!(scrubbed.get("LC_ALL").map(String::as_str), Some("C.UTF-8"));
        assert!(!scrubbed.contains_key("OPENAI_API_KEY"));
        assert!(!scrubbed.contains_key("GEMINI_API_KEY"));
        assert!(!scrubbed.contains_key("GEMINI_OAUTH_TOKEN"));
        assert!(!scrubbed.contains_key("GOOGLE_AUTH_SESSION"));
        assert!(!scrubbed.contains_key("AWS_SECRET_ACCESS_KEY"));
        assert!(!scrubbed.contains_key("GITHUB_TOKEN"));
        assert!(!scrubbed.contains_key("CF_ACCESS_CLIENT_ID"));
        assert!(!scrubbed.contains_key("CF_ACCESS_CLIENT_SECRET"));
    }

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
    async fn headless_eval_runner_enforces_schema_scrub_env_and_forbids_agent() {
        #[derive(Debug, Deserialize, PartialEq)]
        struct AttributionResult {
            verdict: String,
            cue: String,
            confidence: f64,
        }

        let mock_exec = Arc::new(MockCommandExecutor::with_stdout(
            serde_json::json!({
                "structured_output": {
                    "verdict": "attributed",
                    "cue": "missing Stop hook",
                    "confidence": 0.92
                },
                "usage": {
                    "input_tokens": 4200,
                    "cache_read_tokens": 3100,
                    "output_tokens": 210
                }
            })
            .to_string(),
        ));

        let runner = HeadlessEvalRunner::with_executor("agy", Arc::clone(&mock_exec) as _);
        let schema = serde_json::json!({
            "type": "object",
            "required": ["verdict", "cue", "confidence"],
            "properties": {
                "verdict": { "type": "string" },
                "cue": { "type": "string" },
                "confidence": { "type": "number" }
            }
        });
        let req = HeadlessEvalRequest::new("Evaluate trace causality", schema);
        let res = runner
            .run_structured::<AttributionResult>(&req)
            .await
            .expect("headless eval should parse structured output");

        assert_eq!(res.structured_output.verdict, "attributed");
        assert_eq!(res.usage.input_tokens, 4200);
        assert_eq!(res.usage.cache_read_tokens, 3100);
        assert_eq!(res.usage.output_tokens, 210);

        let invocations = mock_exec.invocations();
        assert_eq!(invocations.len(), 1);
        assert!(invocations[0].args.contains(&"-p".to_string()));
        assert!(invocations[0].args.contains(&"--output-format".to_string()));
        assert!(invocations[0].args.contains(&"--json-schema".to_string()));
        assert!(!invocations[0].args.iter().any(|a| a.starts_with("--agent")));

        // Verify `--agent` is rejected in headless eval too.
        let mut bad_req = HeadlessEvalRequest::new("Bad", serde_json::json!({"type": "object"}));
        bad_req.extra_args = vec!["--agent".to_string(), "forbidden".to_string()];
        let err = runner
            .run_structured::<serde_json::Value>(&bad_req)
            .await
            .expect_err("must reject --agent");
        assert!(matches!(err, AcpError::ForbiddenAgentFlag(_)));
    }

    #[test]
    fn transcript_reader_extracts_exact_tokens_thinking_and_tool_calls() {
        let jsonl = concat!(
            "{\"type\":\"PLANNER_RESPONSE\",\"model\":\"gemini-4-neon\",\"input_tokens\":10000,\"cache_read_tokens\":8000,\"output_tokens\":450,\"thinking\":\"Checking tests\",\"tool_calls\":[{\"id\":\"tc-1\",\"name\":\"run_command\",\"args\":{\"CommandLine\":\"cargo test\"}}]}\n",
            "{partial truncated line that should be ignored\n",
            "{\"stepType\":\"CORTEX_STEP_TYPE_PLANNER_RESPONSE\",\"plannerResponse\":{\"model\":\"gemini-4-neon\",\"usage\":{\"inputTokens\":14500,\"cacheReadTokens\":12100,\"outputTokens\":320},\"thinking\":\"Rendering Tier 1 card\",\"toolCalls\":[{\"toolCallId\":\"tc-2\",\"toolName\":\"animus_render_ui\",\"arguments\":{\"mode\":\"card_schema\"}}]}}\n"
        );

        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("transcript.jsonl");
        std::fs::write(&file_path, jsonl).unwrap();

        let summary = TranscriptReader::read_file(&file_path).expect("transcript should parse");
        assert_eq!(summary.entries.len(), 2);
        assert_eq!(summary.planner_turns, 2);
        assert_eq!(summary.total_input_tokens, 24_500);
        assert_eq!(summary.total_cache_read_tokens, 20_100);
        assert_eq!(summary.total_output_tokens, 770);
        assert_eq!(summary.latest_input_tokens, 14_500);
        assert_eq!(summary.latest_cache_read_tokens, 12_100);
        assert_eq!(summary.tool_call_count, 2);
        assert_eq!(
            summary.entries[0].thinking.as_deref(),
            Some("Checking tests")
        );
        assert_eq!(summary.entries[1].tool_calls[0].name, "animus_render_ui");

        let meter = summary.to_context_meter("sess-42", 1_000_000, 500_000);
        assert_eq!(meter.turn, 2);
        assert_eq!(meter.input_tokens, 14_500);
        assert_eq!(meter.cache_read_tokens, 12_100);
        assert!(!meter.rollover_recommended);
        assert!(meter.format_meter_line().starts_with("[animus-meter]"));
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
}
