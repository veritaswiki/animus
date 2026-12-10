#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Arc;

    use animus_protocol::{AcpConfig, Channel};
    use serde::Deserialize;

    use crate::*;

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

    #[test]
    fn adversarial_agent_flag_guardrail_rejects_obfuscated_variants_and_allows_safe_args() {
        let spec = Channel::Dev.spec(Path::new("/tmp/animus-acp-adv-guard"));
        for raw_args in [
            vec!["--agent".to_string()],
            vec!["-agent".to_string()],
            vec!["--AGENT".to_string()],
            vec!["--Agent=planner".to_string()],
            vec!["-agent=coder".to_string()],
        ] {
            assert!(assert_no_agent_flag(&raw_args).is_err());
            let mut cfg =
                AcpProcessConfig::from_channel_spec(&spec, &AcpConfig::default()).unwrap();
            cfg.extra_args = raw_args;
            assert!(matches!(
                cfg.build_args(),
                Err(AcpError::ForbiddenAgentFlag(_))
            ));
        }

        for safe_args in [
            vec![],
            vec!["--model".to_string(), "gemini-4-neon".to_string()],
            vec!["--label".to_string(), "αβγ-日本語".to_string()],
        ] {
            assert!(assert_no_agent_flag(&safe_args).is_ok());
            let mut cfg =
                AcpProcessConfig::from_channel_spec(&spec, &AcpConfig::default()).unwrap();
            cfg.extra_args = safe_args;
            let built = cfg.build_args().unwrap();
            assert!(assert_no_agent_flag(&built).is_ok());
        }
    }

    #[test]
    fn adversarial_scrub_environment_blocks_case_suffix_and_override_bypasses() {
        let source = vec![
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            ("LANG".to_string(), "C.UTF-8".to_string()),
            ("openai_api_key".to_string(), "dummy-lower".to_string()),
            ("Gemini_Api_Key".to_string(), "dummy-mixed".to_string()),
            (
                "CUSTOM_SERVICE_SECRET".to_string(),
                "dummy-secret".to_string(),
            ),
            ("INTERNAL_AUTH_TOKEN".to_string(), "dummy-token".to_string()),
            ("DB_PASSWORD".to_string(), "dummy-pw".to_string()),
        ];
        let overrides = BTreeMap::from([
            ("CUSTOM_API_KEY".to_string(), "must-block".to_string()),
            ("ANIMUS_CHANNEL".to_string(), "dev".to_string()),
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
        for forbidden in [
            "openai_api_key",
            "Gemini_Api_Key",
            "CUSTOM_SERVICE_SECRET",
            "INTERNAL_AUTH_TOKEN",
            "DB_PASSWORD",
            "CUSTOM_API_KEY",
        ] {
            assert!(!scrubbed.contains_key(forbidden), "leaked key: {forbidden}");
        }
    }

    #[test]
    fn adversarial_transcript_reader_handles_empty_whitespace_and_malformed_jsonl() {
        let dir = tempfile::tempdir().unwrap();

        let empty_path = dir.path().join("empty.jsonl");
        std::fs::write(&empty_path, "").unwrap();
        let empty_summary = TranscriptReader::read_file(&empty_path).unwrap();
        assert_eq!(empty_summary.entries.len(), 0);
        assert_eq!(empty_summary.total_input_tokens, 0);
        assert_eq!(empty_summary.tool_call_count, 0);

        let ws_path = dir.path().join("ws.jsonl");
        std::fs::write(&ws_path, "   \n\t\r\n").unwrap();
        let ws_summary = TranscriptReader::read_file(&ws_path).unwrap();
        assert_eq!(ws_summary.entries.len(), 0);

        let malformed_path = dir.path().join("malformed.jsonl");
        std::fs::write(&malformed_path, "{broken\n[1,2,3]\n\"str\"\n42\n").unwrap();
        let malformed_summary = TranscriptReader::read_file(&malformed_path).unwrap();
        assert_eq!(malformed_summary.entries.len(), 0);
        assert_eq!(malformed_summary.total_output_tokens, 0);
    }
}
