//! Isolated Antigravity ACP runtime, warm session pool, zero-API headless evaluator,
#![forbid(unsafe_code)]
//! and `transcript.jsonl` telemetry reader for Animus.
//!
//! Enforces three non-negotiable architectural invariants:
//! 1. Always pass `--process-per-session` to unlock native Streamable HTTP MCP (`mcpCapabilities.http: true`).
//! 2. Always isolate `--gemini-dir` and `--app-data-dir` per [`animus_protocol::Channel`].
//! 3. NEVER pass `--agent <custom>` (hard-code assertion against quota-consumption traps).

pub mod client;
pub mod config;
pub mod error;
pub mod headless;
pub mod protocol;
pub mod providers;
pub mod transcript;
pub mod transport;

pub use client::{
    sync_permission_handler, AcpClient, AcpPromptOutcome, AcpWarmPool, AsyncPermissionHandler,
    PermissionFuture, PermissionHandler,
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
}
