#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::super::executor::read_bounded_stream;
    use super::super::*;

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    struct EvalVerdict {
        ok: bool,
    }

    fn test_env() -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        if let Some(path) = std::env::var_os("PATH") {
            env.insert("PATH".to_string(), path.to_string_lossy().into_owned());
        }
        env
    }

    #[test]
    fn build_args_validates_inputs_and_optional_flags() {
        let empty_bin = HeadlessEvalRunner::new("   ");
        let req = HeadlessEvalRequest::new("check", serde_json::json!({"type": "object"}));
        assert!(matches!(
            empty_bin.build_args(&req),
            Err(AcpError::InvalidConfig(_))
        ));

        let runner = HeadlessEvalRunner::new("gemini");
        let empty_prompt = HeadlessEvalRequest::new("  ", serde_json::json!({}));
        assert!(matches!(
            runner.build_args(&empty_prompt),
            Err(AcpError::InvalidConfig(_))
        ));

        let mut bad_extra = HeadlessEvalRequest::new("ok", serde_json::json!({}));
        bad_extra.extra_args = vec!["--agent".to_string(), "x".to_string()];
        assert!(runner.build_args(&bad_extra).is_err());

        let mut full = HeadlessEvalRequest::new("eval", serde_json::json!({"type": "boolean"}));
        full.model = Some("m1".to_string());
        full.effort = Some("high".to_string());
        full.sandbox = false;
        full.timeout_secs = 0;
        full.additional_dirs = vec![PathBuf::from("/tmp/a")];
        full.extra_args = vec!["--flag".to_string()];
        let args = runner.build_args(&full).expect("build_args");
        assert!(args.contains(&"--model".to_string()));
        assert!(args.contains(&"--effort".to_string()));
        assert!(!args.contains(&"--sandbox".to_string()));
        assert!(!args.contains(&"--print-timeout".to_string()));
        assert!(args.contains(&"--add-dir".to_string()));
        assert!(args.contains(&"--flag".to_string()));
    }

    #[tokio::test]
    async fn run_structured_handles_wire_variants_null_fallback_and_errors() {
        let req = HeadlessEvalRequest::new("eval", serde_json::json!({}));

        let mock_snake = Arc::new(MockCommandExecutor::with_stdout(
            r#"{"structured_output":{"ok":true},"usage":{"input_tokens":10,"cache_read_tokens":2,"output_tokens":5}}"#,
        ));
        let res: HeadlessEvalResult<EvalVerdict> =
            HeadlessEvalRunner::with_executor("bin", mock_snake)
                .run_structured(&req)
                .await
                .expect("snake");
        assert_eq!(res.structured_output, EvalVerdict { ok: true });
        assert_eq!(res.usage.input_tokens, 10);
        assert_eq!(res.usage.cache_read_tokens, 2);
        assert_eq!(res.usage.output_tokens, 5);

        let mock_camel = Arc::new(MockCommandExecutor::with_stdout(
            r#"{"structuredOutput":{"ok":false},"usage":{"inputTokens":3,"cacheReadTokens":1,"outputTokens":4}}"#,
        ));
        let res: HeadlessEvalResult<EvalVerdict> =
            HeadlessEvalRunner::with_executor("bin", mock_camel)
                .run_structured(&req)
                .await
                .expect("camel");
        assert_eq!(res.structured_output, EvalVerdict { ok: false });
        assert_eq!(res.usage.input_tokens, 3);

        let mock_null_fallback = Arc::new(MockCommandExecutor::with_stdout(
            r#"{"structured_output":null,"result":"{\"ok\":true}"}"#,
        ));
        let res: HeadlessEvalResult<EvalVerdict> =
            HeadlessEvalRunner::with_executor("bin", mock_null_fallback)
                .run_structured(&req)
                .await
                .expect("null fallback to result string");
        assert_eq!(res.structured_output, EvalVerdict { ok: true });

        let mock_result_obj = Arc::new(MockCommandExecutor::with_stdout(
            r#"{"result":{"ok":true},"usage":"malformed"}"#,
        ));
        let res: HeadlessEvalResult<EvalVerdict> =
            HeadlessEvalRunner::with_executor("bin", mock_result_obj)
                .run_structured(&req)
                .await
                .expect("result object");
        assert_eq!(res.usage, HeadlessUsage::default());

        let mock_raw = Arc::new(MockCommandExecutor::with_stdout(r#"{"ok":true}"#));
        let res: HeadlessEvalResult<EvalVerdict> =
            HeadlessEvalRunner::with_executor("bin", mock_raw)
                .run_structured(&req)
                .await
                .expect("raw fallback");
        assert_eq!(res.structured_output, EvalVerdict { ok: true });

        let mock_fail = Arc::new(MockCommandExecutor::with_failure(2, "boom"));
        let err = HeadlessEvalRunner::with_executor("bin", mock_fail)
            .run_structured::<EvalVerdict>(&req)
            .await
            .expect_err("nonzero exit");
        assert!(matches!(
            err,
            AcpError::HeadlessFailed {
                exit_code: Some(2),
                ..
            }
        ));

        let mock_bad_json = Arc::new(MockCommandExecutor::with_stdout("not json"));
        assert!(HeadlessEvalRunner::with_executor("bin", mock_bad_json)
            .run_structured::<EvalVerdict>(&req)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn read_bounded_stream_enforces_exact_cap_and_none() {
        let empty = read_bounded_stream::<&[u8]>(None, "stdout", 4)
            .await
            .expect("none");
        assert!(empty.is_empty());

        let exact = read_bounded_stream(Some(&b"1234"[..]), "stdout", 4)
            .await
            .expect("exact");
        assert_eq!(exact, b"1234");

        let over = read_bounded_stream(Some(&b"12345"[..]), "stdout", 4)
            .await
            .expect_err("over cap");
        assert!(matches!(over, AcpError::Transport(_)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tokio_command_executor_returns_normal_json_output_unchanged() {
        let exec = TokioCommandExecutor;
        let args = vec![
            "-c".to_string(),
            "printf '%s' '{\"verdict\":\"ok\",\"count\":3}'".to_string(),
        ];
        let output = exec
            .execute("/bin/sh", &args, &test_env(), None, Duration::from_secs(5))
            .await
            .expect("normal command should succeed");
        assert_eq!(output.exit_code, Some(0));
        let parsed: serde_json::Value =
            serde_json::from_str(&output.stdout).expect("stdout must be valid json");
        assert_eq!(parsed["verdict"], "ok");
        assert_eq!(parsed["count"], 3);
        assert!(output.stderr.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tokio_command_executor_rejects_oversized_stdout_and_stderr() {
        let exec = TokioCommandExecutor;
        let env = test_env();

        let stdout_args = vec![
            "-c".to_string(),
            "dd if=/dev/zero bs=65536 count=144 2>/dev/null".to_string(),
        ];
        let stdout_err = exec
            .execute("/bin/sh", &stdout_args, &env, None, Duration::from_secs(10))
            .await
            .expect_err("oversized stdout must be rejected");
        assert!(matches!(
            stdout_err,
            AcpError::Transport(ref msg) if msg.contains("stdout")
        ));

        let stderr_args = vec![
            "-c".to_string(),
            "dd if=/dev/zero bs=65536 count=144 1>&2 2>/dev/null".to_string(),
        ];
        let stderr_err = exec
            .execute("/bin/sh", &stderr_args, &env, None, Duration::from_secs(10))
            .await
            .expect_err("oversized stderr must be rejected");
        assert!(matches!(
            stderr_err,
            AcpError::Transport(ref msg) if msg.contains("stderr")
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tokio_command_executor_kills_child_on_timeout() {
        let exec = TokioCommandExecutor;
        let args = vec!["-c".to_string(), "sleep 5".to_string()];
        let err = exec
            .execute(
                "/bin/sh",
                &args,
                &test_env(),
                None,
                Duration::from_millis(50),
            )
            .await
            .expect_err("sleeping command must time out");
        assert!(matches!(err, AcpError::Timeout { .. }));
    }
}
