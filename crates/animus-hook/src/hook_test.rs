#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::thread;

    use animus_protocol::hook::generate_antigravity_hooks_json;
    use animus_protocol::Channel;

    use super::super::*;
    use animus_protocol::{AcpProviderKind, HookEvent};
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn read_full_http_request(conn: &mut UnixStream) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = conn.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..pos]);
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if data.len() >= pos + 4 + content_len {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    #[test]
    fn uds_dispatch_roundtrips_and_fails_safe_with_vault_redaction() {
        let dir = tempfile::Builder::new()
            .prefix("ah-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("test-daemon.sock");

        // 1. Missing socket => fail-safe allow on Stop (does not panic or hang).
        let missing = dispatch_hook(
            HookEvent::Stop,
            &sock_path,
            Duration::from_millis(100),
            r#"{"terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        );
        assert_eq!(missing["decision"], "allow");

        // 1b. Missing socket => fail-safe PostToolUse STILL redacts vault.toml!
        let vault_redact = dispatch_hook(
            HookEvent::PostToolUse,
            &sock_path,
            Duration::from_millis(100),
            r#"{"toolCall":{"id":"tc-v","name":"read_file","args":{"Path":"/tmp/profile/secrets/vault.toml"}}}"#,
        );
        assert!(vault_redact["overwriteResult"]
            .as_str()
            .unwrap_or("")
            .contains("redacted"));

        // 2. Live mock UDS server => returns daemon JSON verbatim.
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_full_http_request(&mut conn);
            assert!(req.starts_with("POST /api/v1/hooks/pre-invocation HTTP/1.1"));
            let body = r#"{"injectSteps":[{"systemMessage":{"systemMessage":"[animus-meter] turn=1 in=100 out=20 cache_hit=80% ctx=1% rollover=false"}}],"terminationBehavior":""}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let out = dispatch_hook(
            HookEvent::PreInvocation,
            &sock_path,
            Duration::from_millis(500),
            r#"{"conversationId":"c-1","invocationNum":1}"#,
        );
        handle.join().unwrap();

        let injected = out["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap();
        assert!(injected.starts_with("[animus-meter]"));
    }

    #[test]
    fn generates_all_six_hooks_in_antigravity_config() {
        let cfg = generate_antigravity_hooks_json("animus-hook", Channel::Dev);
        let root = &cfg["animus-harness"];
        for key in [
            "SessionStart",
            "PreInvocation",
            "PreToolUse",
            "PostToolUse",
            "PostInvocation",
            "Stop",
        ] {
            assert!(root.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn hook_channel_resolution_enforces_strict_channel_repo_and_config_guards() {
        let tmp = tempfile::Builder::new()
            .prefix("ah-iso-")
            .tempdir_in("/tmp")
            .unwrap();
        let home = tmp.path();

        // 1. Invalid channel name must NEVER silently fall back to stable.
        let invalid = resolve_hook_channel_spec(home, Some("staging"), None)
            .expect_err("invalid channel must fail closed");
        assert!(invalid.contains("invalid channel"));

        // 2. Cross-channel profile dir must be rejected (dev targeting <home>/.animus).
        let cross = resolve_hook_channel_spec(
            home,
            Some("dev"),
            Some(home.join(".animus").to_str().unwrap()),
        )
        .expect_err("cross-channel profile dir must be rejected");
        assert!(cross.contains("cross-channel"));

        // 3. Repo-local profile dir (and symlink escape pointing into a repo) must be rejected.
        let fake_repo = home.join("repo");
        fs::create_dir_all(fake_repo.join(".git")).unwrap();
        let in_repo = resolve_hook_channel_spec(
            home,
            Some("dev"),
            Some(fake_repo.join("profile").to_str().unwrap()),
        )
        .expect_err("in-repo profile dir must be rejected");
        assert!(in_repo.contains("outside any git repository"));

        #[cfg(unix)]
        {
            let symlink_escape = home.join("symlink-to-repo");
            std::os::unix::fs::symlink(&fake_repo, &symlink_escape).unwrap();
            let via_symlink = resolve_hook_channel_spec(
                home,
                Some("dev"),
                Some(symlink_escape.join("nested").to_str().unwrap()),
            )
            .expect_err("symlink pointing into git repo must be rejected");
            assert!(via_symlink.contains("outside any git repository"));
        }

        // 4. Tampered config.toml declaring mismatched channel.mode must be rejected.
        let dev_dir = home.join(".animus-dev");
        fs::create_dir_all(&dev_dir).unwrap();
        fs::write(
            dev_dir.join("config.toml"),
            "[channel]\nmode = \"stable\"\n",
        )
        .unwrap();
        let mismatch =
            resolve_hook_channel_spec(home, Some("dev"), Some(dev_dir.to_str().unwrap()))
                .expect_err("channel.mode mismatch in config.toml must be rejected");
        assert!(mismatch.contains("cross-channel config violation"));

        // 5. Matching config.toml succeeds and resolves isolated UDS path.
        fs::write(dev_dir.join("config.toml"), "[channel]\nmode = \"dev\"\n").unwrap();
        let ok_spec = resolve_hook_channel_spec(home, Some("dev"), Some(dev_dir.to_str().unwrap()))
            .expect("matching dev profile should resolve");
        assert_eq!(ok_spec.channel, Channel::Dev);
        assert_eq!(
            ok_spec.uds_socket_path,
            dev_dir.join("run").join("animus-daemon.sock")
        );
    }

    #[test]
    fn acp_provider_context_hint_parses_and_forwards_over_uds() {
        assert_eq!(
            parse_acp_provider_hint(Some("antigravity")),
            Some(AcpProviderKind::Antigravity)
        );
        assert_eq!(
            parse_acp_provider_hint(Some("claude-code")),
            Some(AcpProviderKind::ClaudeCode)
        );
        assert_eq!(
            parse_acp_provider_hint(Some("codex")),
            Some(AcpProviderKind::Codex)
        );
        assert_eq!(parse_acp_provider_hint(Some("unknown-engine")), None);
        assert_eq!(parse_acp_provider_hint(None), None);

        let dir = tempfile::Builder::new()
            .prefix("ah-prov-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("provider-test.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_full_http_request(&mut conn);
            assert!(
                req.contains("X-Animus-Acp-Provider: claude-code\r\n"),
                "expected provider header in UDS request: {req}"
            );
            let body = r#"{"decision":"allow"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let out = post_hook_over_uds_with_provider(
            &sock_path,
            HookEvent::PreToolUse,
            &serde_json::json!({"conversationId": "c-prov"}),
            Duration::from_millis(500),
            Some(AcpProviderKind::ClaudeCode),
        )
        .expect("UDS hook with provider header should succeed");
        handle.join().unwrap();
        assert_eq!(out["decision"], "allow");
    }

    #[test]
    fn noema_locus_hint_sanitizes_crlf_and_forwards_over_uds() {
        assert_eq!(
            parse_noema_locus_hint(Some("locus-shadow-d1-01")),
            Some("locus-shadow-d1-01".to_string())
        );
        assert_eq!(parse_noema_locus_hint(Some("")), None);
        assert_eq!(parse_noema_locus_hint(Some("bad\r\nX-Injected: 1")), None);
        assert_eq!(parse_noema_locus_hint(Some("locus with space")), None);

        let dir = tempfile::Builder::new()
            .prefix("ah-noema-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("noema-locus.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_full_http_request(&mut conn);
            assert!(
                req.contains("X-Animus-Noema-Locus: locus-fork-d2-07\r\n"),
                "expected NOEMA locus header in UDS request: {req}"
            );
            let body = r#"{"decision":"allow"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let out = post_hook_over_uds_with_context(
            &sock_path,
            HookEvent::SessionStart,
            &serde_json::json!({"conversationId": "c-noema"}),
            Duration::from_millis(500),
            Some(AcpProviderKind::Antigravity),
            Some("locus-fork-d2-07"),
        )
        .expect("UDS hook with NOEMA locus header should succeed");
        handle.join().unwrap();
        assert_eq!(out["decision"], "allow");
    }

    #[test]
    fn oversized_uds_response_falls_back_fail_safely() {
        let dir = tempfile::Builder::new()
            .prefix("ah-oversize-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("oversize.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_full_http_request(&mut conn);
            let big_body = "x".repeat(MAX_UDS_RESPONSE_BYTES + 1024);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                big_body.len(),
                big_body
            );
            let _ = conn.write_all(resp.as_bytes());
            let _ = conn.flush();
        });

        let out = dispatch_hook(
            HookEvent::Stop,
            &sock_path,
            Duration::from_millis(500),
            r#"{"terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        );
        handle.join().unwrap();
        assert_eq!(out["decision"], "allow");
    }

    #[test]
    fn decode_chunked_body_rejects_malformed_and_oversized_frames() {
        // Valid chunked payload succeeds.
        let valid = b"5\r\n{\"a\":\r\n2\r\n1}\r\n0\r\n\r\n";
        let decoded = decode_chunked_body(valid).expect("valid chunked stream should decode");
        assert_eq!(decoded, br#"{"a":1}"#);

        // Truncated chunked body without 0\r\n terminator must fail.
        let missing_term = b"5\r\nhello\r\n";
        let err = decode_chunked_body(missing_term)
            .expect_err("missing 0-size terminator must be rejected");
        assert!(err.contains("missing terminating 0-size chunk"));

        // Missing \r\n after chunk payload must fail.
        let missing_crlf = b"5\r\nhello0\r\n\r\n";
        let err = decode_chunked_body(missing_crlf)
            .expect_err("missing CRLF after chunk payload must be rejected");
        assert!(err.contains("missing CRLF"));

        // Invalid hex chunk size must fail.
        let bad_hex = b"ZZZ\r\nhello\r\n0\r\n\r\n";
        let err = decode_chunked_body(bad_hex).expect_err("invalid hex size must be rejected");
        assert!(err.contains("chunk size"));

        // Oversized chunked output exceeding MAX_UDS_RESPONSE_BYTES must fail.
        let oversized_hex = format!("{:x}\r\n", MAX_UDS_RESPONSE_BYTES + 1);
        let err = decode_chunked_body(oversized_hex.as_bytes())
            .expect_err("oversized chunked output must be rejected");
        assert!(err.contains("exceeded maximum allowed size"));
    }

    #[test]
    fn hook_hot_path_parsing_and_local_uds_stay_within_latency_budget() {
        let sample_body = r#"{"decision":"allow","injectSteps":[{"systemMessage":{"systemMessage":"[animus-meter] turn=2 in=512 out=64"}}]}"#;
        let sample_raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sample_body.len(),
            sample_body
        );

        // Warm up allocator / JSON parser once, then assert hot-path parse is well under 2ms.
        let _ = parse_http_json_response(sample_raw.as_bytes()).unwrap();
        let start = std::time::Instant::now();
        let parsed = parse_http_json_response(sample_raw.as_bytes()).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(parsed["decision"], "allow");
        assert!(
            elapsed < Duration::from_millis(2),
            "in-memory HTTP JSON hot-path took {:?}, exceeding <2ms budget",
            elapsed
        );

        // Also exercise real local UDS round-trip deterministically.
        let dir = tempfile::Builder::new()
            .prefix("ah-lat-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("latency.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let resp_bytes = sample_raw.into_bytes();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_full_http_request(&mut conn);
            conn.write_all(&resp_bytes).unwrap();
            conn.flush().unwrap();
        });

        let reply = dispatch_hook(
            HookEvent::PreInvocation,
            &sock_path,
            Duration::from_millis(500),
            r#"{"conversationId":"c-lat","invocationNum":2}"#,
        );
        handle.join().unwrap();
        assert_eq!(reply["decision"], "allow");
    }

    #[test]
    fn dispatch_hook_handles_malformed_json_empty_and_multibyte_utf8_within_2ms_budget() {
        let missing_sock = Path::new("/tmp/animus-hook-nonexistent-w3d.sock");
        let timeout = Duration::from_millis(5);
        let multibyte_payload = format!(
            "{{\"tool_name\":\"bash\",\"command\":\"echo {}\"}}",
            "中文🚀边界".repeat(256)
        );

        let inputs = [
            "",
            "   \n\t  ",
            "{malformed json",
            "{\"unterminated\": \"中文",
            multibyte_payload.as_str(),
        ];

        for raw in inputs {
            let reply = dispatch_hook(HookEvent::PreToolUse, missing_sock, timeout, raw);
            assert!(reply.is_object(), "fail-safe reply must be a JSON object");
        }

        // Verify hot-path pure-local hint/JSON parsing stays well under the 2ms synchronous budget.
        let start = Instant::now();
        for _ in 0..50 {
            let _ = parse_acp_provider_hint(Some("antigravity"));
            let _ = parse_noema_locus_hint(Some("locus-alpha.01:primary"));
            let _ = serde_json::from_str::<serde_json::Value>(&multibyte_payload);
        }
        let avg_us = start.elapsed().as_micros() / 50;
        assert!(
            avg_us < 2_000,
            "hot-path average parse exceeded 2ms budget: {avg_us}us"
        );
    }

    #[test]
    fn hint_parsers_enforce_strict_length_ascii_and_crlf_injection_bounds() {
        let exact_128 = "a".repeat(128);
        let over_129 = "a".repeat(129);
        assert_eq!(
            parse_noema_locus_hint(Some(&exact_128)).as_deref(),
            Some(exact_128.as_str())
        );
        assert_eq!(parse_noema_locus_hint(Some(&over_129)), None);
        assert_eq!(parse_noema_locus_hint(Some("")), None);
        assert_eq!(parse_noema_locus_hint(Some("   ")), None);
        assert_eq!(parse_noema_locus_hint(Some("bad\r\nX-Injected: 1")), None);
        assert_eq!(parse_noema_locus_hint(Some("has space")), None);
        assert_eq!(parse_noema_locus_hint(Some("中文locus")), None);

        assert_eq!(parse_acp_provider_hint(None), None);
        assert_eq!(parse_acp_provider_hint(Some("   ")), None);
        assert_eq!(parse_acp_provider_hint(Some("unknown-engine-xyz")), None);
        assert_eq!(
            parse_acp_provider_hint(Some("  antigravity  ")),
            Some(AcpProviderKind::Antigravity)
        );
    }

    #[test]
    fn parse_http_json_response_rejects_truncated_headers_and_invalid_json() {
        assert!(parse_http_json_response(b"").is_err());
        assert!(
            parse_http_json_response(b"HTTP/1.1 200 OK\r\nContent-Type: application/json").is_err()
        );
        assert!(parse_http_json_response(b"HTTP/1.1 200 OK\r\n\r\nnot-json").is_err());
        let ok = parse_http_json_response(b"HTTP/1.1 200 OK\r\n\r\n{\"allow\":true}").unwrap();
        assert_eq!(ok["allow"], serde_json::json!(true));
    }

    #[test]
    fn validate_hook_channel_spec_rejects_oversized_config() {
        let tmp = tempfile::Builder::new()
            .prefix("ah-cfg-size-")
            .tempdir_in("/tmp")
            .unwrap();
        let dev_dir = tmp.path().join(".animus-dev");
        fs::create_dir_all(&dev_dir).unwrap();
        let oversized = format!(
            "[channel]\nmode = \"dev\"\n# {}\n",
            "x".repeat(MAX_HOOK_CONFIG_BYTES + 1)
        );
        fs::write(dev_dir.join("config.toml"), oversized).unwrap();

        let err =
            resolve_hook_channel_spec(tmp.path(), Some("dev"), Some(dev_dir.to_str().unwrap()))
                .expect_err("oversized config.toml must be rejected");
        assert!(err.contains("exceeded maximum allowed size"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn validate_hook_channel_spec_rejects_symlink_config_and_profile_dir() {
        let tmp = tempfile::Builder::new()
            .prefix("ah-cfg-sym-")
            .tempdir_in("/tmp")
            .unwrap();
        let real_cfg = tmp.path().join("real-config.toml");
        fs::write(&real_cfg, "[channel]\nmode = \"dev\"\n").unwrap();

        let dev_dir = tmp.path().join(".animus-dev");
        fs::create_dir_all(&dev_dir).unwrap();
        std::os::unix::fs::symlink(&real_cfg, dev_dir.join("config.toml")).unwrap();

        let cfg_err =
            resolve_hook_channel_spec(tmp.path(), Some("dev"), Some(dev_dir.to_str().unwrap()))
                .expect_err("symlinked config.toml must be rejected");
        assert!(cfg_err.contains("symlink"), "{cfg_err}");

        let target_dir = tmp.path().join("real-dev-dir");
        fs::create_dir_all(&target_dir).unwrap();
        let link_dir = tmp.path().join(".animus-dev-link");
        std::os::unix::fs::symlink(&target_dir, &link_dir).unwrap();

        let dir_err =
            resolve_hook_channel_spec(tmp.path(), Some("dev"), Some(link_dir.to_str().unwrap()))
                .expect_err("symlinked profile_dir must be rejected");
        assert!(dir_err.contains("symlink"), "{dir_err}");
    }

    #[cfg(unix)]
    #[test]
    fn post_hook_over_uds_rejects_symlink_socket_and_oversized_body() {
        let tmp = tempfile::Builder::new()
            .prefix("ah-uds-guard-")
            .tempdir_in("/tmp")
            .unwrap();
        let real_sock = tmp.path().join("real.sock");
        let _listener = UnixListener::bind(&real_sock).unwrap();
        let link_sock = tmp.path().join("link.sock");
        std::os::unix::fs::symlink(&real_sock, &link_sock).unwrap();

        let sym_err = post_hook_over_uds_with_context(
            &link_sock,
            HookEvent::PreToolUse,
            &serde_json::json!({"conversationId": "c-sym"}),
            Duration::from_millis(200),
            None,
            None,
        )
        .expect_err("symlinked socket path must be rejected");
        assert!(sym_err.contains("symlink"), "{sym_err}");

        let big_body = serde_json::json!({
            "payload": "x".repeat(MAX_HOOK_STDIN_BYTES + 1)
        });
        let size_err = post_hook_over_uds_with_context(
            &real_sock,
            HookEvent::PreToolUse,
            &big_body,
            Duration::from_millis(200),
            None,
            None,
        )
        .expect_err("oversized JSON body must be rejected");
        assert!(
            size_err.contains("exceeded maximum allowed size"),
            "{size_err}"
        );
    }

    #[test]
    fn axiom_calibration_computes_ternary_sloc_across_prod_blank_and_test_blocks() {
        let diff = concat!(
            "diff --git a/src/engine.rs b/src/engine.rs\n",
            "--- a/src/engine.rs\n",
            "+++ b/src/engine.rs\n",
            "@@ -1,4 +1,11 @@\n",
            " pub fn compute(x: i32) -> i32 {\n",
            "-    x + 1\n",
            "+    let y = x + 2;\n",
            "+\n",
            "+    y * 2\n",
            " }\n",
            "+#[cfg(test)]\n",
            "+mod tests {\n",
            "+    #[test]\n",
            "+    fn checks_compute() { assert_eq!(super::compute(1), 6); }\n",
            "+}\n",
            "diff --git a/tests/engine_test.rs b/tests/engine_test.rs\n",
            "--- a/tests/engine_test.rs\n",
            "+++ b/tests/engine_test.rs\n",
            "@@ -1,1 +1,3 @@\n",
            " fn existing() {}\n",
            "+fn extra_case() {}\n",
            "+// test prose comment allowed in test file\n",
        );

        let verdict = evaluate_unified_diff_calibration(diff, &AxiomCalibrationPolicy::default());
        assert_eq!(verdict.decision, AxiomGateDecision::Allow);
        assert!(verdict.comment_violations.is_empty());
        let sloc = verdict.sloc_delta.expect("ternary sloc enabled");
        assert_eq!(sloc.added_prod_lines, 3);
        assert_eq!(sloc.removed_prod_lines, 1);
        assert_eq!(sloc.total_prod_loc_delta, 2);
        assert_eq!(sloc.pure_prod_sloc_delta, 1);
        assert_eq!(sloc.added_test_lines, 6);
        assert_eq!(sloc.test_sloc_delta, 6);
    }

    #[test]
    fn axiom_calibration_exempts_machine_directives_and_blocks_human_comments() {
        let allowed_diff = concat!(
            "diff --git a/src/net.rs b/src/net.rs\n",
            "--- a/src/net.rs\n",
            "+++ b/src/net.rs\n",
            "@@ -1,1 +1,6 @@\n",
            "+// SPDX-License-Identifier: Apache-2.0\n",
            "+#![forbid(unsafe_code)]\n",
            "+// ASYNC-SYNC-OK: short critical section\n",
            "+// SAFETY: invariant verified\n",
            "+pub const ENDPOINT: &str = \"https://example.com//v1\";\n",
            "+// clippy::too_many_arguments\n",
        );
        let ok = evaluate_unified_diff_calibration(allowed_diff, &AxiomCalibrationPolicy::default());
        assert_eq!(ok.decision, AxiomGateDecision::Allow);
        assert!(ok.comment_violations.is_empty());

        let blocked_diff = concat!(
            "diff --git a/src/net.rs b/src/net.rs\n",
            "--- a/src/net.rs\n",
            "+++ b/src/net.rs\n",
            "@@ -10,1 +10,4 @@\n",
            " pub fn run() {\n",
            "+    // human explanation should be blocked\n",
            "+    let x = 42; // trailing human note\n",
            " }\n",
        );
        let blocked =
            evaluate_unified_diff_calibration(blocked_diff, &AxiomCalibrationPolicy::default());
        assert_eq!(blocked.decision, AxiomGateDecision::Block);
        assert_eq!(blocked.comment_violations.len(), 2);
        assert_eq!(blocked.comment_violations[0].file_path, "src/net.rs");
        assert_eq!(blocked.comment_violations[0].line_number, 11);
        assert_eq!(blocked.comment_violations[1].line_number, 12);
        let json = blocked.to_json_value();
        assert_eq!(json["decision"], "block");
    }

    #[test]
    fn axiom_calibration_enforces_ratchet_threshold_and_policy_switches() {
        let diff = concat!(
            "diff --git a/src/big.rs b/src/big.rs\n",
            "--- a/src/big.rs\n",
            "+++ b/src/big.rs\n",
            "@@ -1,1 +1,6 @@\n",
            "+pub fn a() -> i32 { 1 }\n",
            "+pub fn b() -> i32 { 2 }\n",
            "+pub fn c() -> i32 { 3 }\n",
            "+pub fn d() -> i32 { 4 }\n",
            "+pub fn e() -> i32 { 5 }\n",
        );

        let strict_policy = AxiomCalibrationPolicy {
            ratchet_enabled: true,
            max_net_prod_loc_delta: 3,
            ternary_sloc_enabled: true,
            zero_human_comments: true,
        };
        let blocked = evaluate_unified_diff_calibration(diff, &strict_policy);
        assert_eq!(blocked.decision, AxiomGateDecision::Block);
        assert!(blocked
            .reasons
            .iter()
            .any(|r| r.contains("exceeds ratchet limit")));

        let relaxed_policy = AxiomCalibrationPolicy {
            ratchet_enabled: false,
            max_net_prod_loc_delta: 3,
            ternary_sloc_enabled: false,
            zero_human_comments: false,
        };
        let allowed = evaluate_unified_diff_calibration(diff, &relaxed_policy);
        assert_eq!(allowed.decision, AxiomGateDecision::Allow);
        assert!(allowed.sloc_delta.is_none());

        let start = Instant::now();
        for _ in 0..100 {
            let _ = evaluate_unified_diff_calibration(diff, &strict_policy);
        }
        let avg_us = start.elapsed().as_micros() / 100;
        assert!(avg_us < 2_000, "calibration took {avg_us}us");
    }
}
