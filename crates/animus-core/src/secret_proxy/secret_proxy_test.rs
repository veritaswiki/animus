#[cfg(test)]
mod tests {
    use animus_protocol::VarlockRoute;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::super::external_cli_provider::MAX_CLI_SECRET_BYTES;
    use super::super::local_provider::{parse_dotenv_key, MAX_SECRET_FILE_BYTES};
    use super::super::redaction::{percent_encode_basic, percent_encode_basic_lower};
    use super::super::store::MAX_VAULT_FILE_BYTES;
    use super::super::*;
    use crate::error::CoreError;
    use crate::profile::write_private_file;
    use animus_protocol::VarlockProxyConfig;
    use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
    use base64::Engine as _;
    use std::collections::BTreeMap;
    use std::time::Duration;

    #[test]
    fn scrub_env_strips_secrets_and_preserves_safe_baseline() {
        let input = vec![
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            ("ANIMUS_CHANNEL".to_string(), "dev".to_string()),
            (
                "OPENAI_API_KEY".to_string(),
                "fixture-val-must-be-scrubbed".to_string(),
            ),
            (
                "ANIMUS_SECRET_RELAY".to_string(),
                "fixture-secret-must-be-scrubbed".to_string(),
            ),
            (
                "MY_CUSTOM_TOKEN".to_string(),
                "fixture-token-must-be-scrubbed".to_string(),
            ),
            ("CUSTOM_SAFE_FLAG".to_string(), "1".to_string()),
        ];

        let scrubbed = build_scrubbed_env(input, &["CUSTOM_SAFE_FLAG", "MY_CUSTOM_TOKEN"]);
        assert_eq!(
            scrubbed.get("PATH").map(String::as_str),
            Some("/usr/bin:/bin")
        );
        assert_eq!(
            scrubbed.get("ANIMUS_CHANNEL").map(String::as_str),
            Some("dev")
        );
        assert_eq!(
            scrubbed.get("CUSTOM_SAFE_FLAG").map(String::as_str),
            Some("1")
        );
        assert!(!scrubbed.contains_key("OPENAI_API_KEY"));
        assert!(!scrubbed.contains_key("ANIMUS_SECRET_RELAY"));
        assert!(!scrubbed.contains_key("MY_CUSTOM_TOKEN"));
    }

    #[test]
    fn secret_store_loads_out_of_repo_0600_vault_and_redacts_debug() {
        let tmp = tempdir().unwrap();
        let vault = tmp.path().join("vault.toml");
        write_private_file(&vault, "relay_token = \"fixture-relay-val-998877\"\n").unwrap();

        let store = SecretStore::from_vault_file(&vault, false).unwrap();
        let val = store.resolve_name("relay_token").unwrap();
        assert_eq!(
            val.expose_for_boundary_signing(),
            "fixture-relay-val-998877"
        );
        assert!(!format!("{val:?}").contains("998877"));
        assert!(!format!("{val}").contains("998877"));
    }

    #[tokio::test]
    async fn varlock_proxy_enforces_routes_hitl_and_redacts_echoed_secrets() {
        // Spin up a local loopback HTTP echo server that echoes the Authorization header & body.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
                    let body = format!("echoed:{req_text}");
                    let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Echo: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    "fixture-secret-val-424242",
                    body
                );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let cfg = VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "relay_tok".to_string(),
                domain: "127.0.0.1".to_string(),
                path_prefix: "/relay/".to_string(),
                methods: vec!["POST".to_string(), "DELETE".to_string()],
            }],
        };
        let store = SecretStore::from_map(
            BTreeMap::from([(
                "relay_tok".to_string(),
                "fixture-secret-val-424242".to_string(),
            )]),
            false,
        );
        let proxy = VarlockProxy::new(cfg, store).unwrap();

        // 1. Disallowed path is denied.
        let denied_req = OutboundRequest {
            method: "POST".to_string(),
            url: format!("http://{addr}/admin/leak"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:relay_tok".to_string(),
            )]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.intercept_request(&denied_req),
            Err(CoreError::SecretRouteDenied { .. })
        ));

        // 2. Allowed DELETE method triggers HITL signal until approved.
        let delete_req = OutboundRequest {
            method: "DELETE".to_string(),
            url: format!("http://{addr}/relay/session/1"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:relay_tok".to_string(),
            )]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.intercept_request(&delete_req).unwrap(),
            InterceptDecision::RequireHitl(_)
        ));

        // 3. Allowed POST substitutes secret on wire AND scrubs echoed secret from response!
        let allowed_req = OutboundRequest {
            method: "POST".to_string(),
            url: format!("http://{addr}/relay/connect"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:relay_tok".to_string(),
            )]),
            body: Some("{\"hello\":true}".to_string()),
            hitl_approval_token: None,
        };
        let resp = proxy.execute_outbound(&allowed_req).await.unwrap();
        assert_eq!(resp.status, 200);
        assert!(resp.redacted_occurrences >= 2);
        assert!(!resp.body.contains("fixture-secret-val-424242"));
        assert!(resp.body.contains("[REDACTED:@secret:relay_tok]"));
        assert_eq!(
            resp.headers.get("x-echo").map(String::as_str),
            Some("[REDACTED:@secret:relay_tok]")
        );
    }

    #[test]
    fn redacts_base64_and_url_encoded_variants_and_escalates_unapproved_route_when_configured() {
        let cfg = VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: Vec::new(),
        };
        let secret = SecretValue::new("db_key", "fixture/secret+val=9911");
        let proxy = VarlockProxy::new(cfg, SecretStore::default())
            .unwrap()
            .with_hitl_escalation(true);

        let decision = proxy
            .intercept_request(&OutboundRequest {
                method: "GET".to_string(),
                url: "https://unknown.example.com/v1/data".to_string(),
                headers: BTreeMap::from([("X-Key".to_string(), "@secret:db_key".to_string())]),
                body: None,
                hitl_approval_token: None,
            })
            .unwrap();
        assert!(matches!(decision, InterceptDecision::RequireHitl(_)));

        let b64 = BASE64_STD.encode(secret.expose_for_boundary_signing().as_bytes());
        let pct = percent_encode_basic(secret.expose_for_boundary_signing());
        let mut headers = BTreeMap::from([("x-leak".to_string(), b64.clone())]);
        let (clean, count) = proxy.redact_response(
            &format!(
                "raw={} pct={pct} b64={b64}",
                secret.expose_for_boundary_signing()
            ),
            &mut headers,
            &[secret],
        );
        assert_eq!(count, 4);
        assert!(!clean.contains("9911"));
        assert!(!clean.contains(&b64));
        assert_eq!(
            headers.get("x-leak").map(String::as_str),
            Some("[REDACTED:@secret:db_key]")
        );
    }

    #[test]
    fn redact_preserves_multibyte_utf8_boundaries_around_secrets() {
        let secret = SecretValue::new("cn_token", "fixture-utf8-boundary-val-9988");
        let store = SecretStore::from_map(
            BTreeMap::from([(
                "cn_token".to_string(),
                secret.expose_for_boundary_signing().to_string(),
            )]),
            false,
        );
        let proxy = VarlockProxy::new(VarlockProxyConfig::default(), store).unwrap();

        let raw_body = format!(
            "前置中文🔐{}后置日本語🚀与组合表情👨‍👩‍👧‍👦{}结尾",
            secret.expose_for_boundary_signing(),
            secret.expose_for_boundary_signing()
        );
        let mut headers = BTreeMap::from([(
            "x-trace-note".to_string(),
            format!("令牌={}完成", secret.expose_for_boundary_signing()),
        )]);

        let (body, count) = proxy.redact_response(&raw_body, &mut headers, &[secret]);
        assert_eq!(count, 3);
        assert!(!body.contains("fixture-utf8-boundary-val-9988"));
        assert!(body.starts_with("前置中文🔐[REDACTED:@secret:cn_token]后置日本語🚀"));
        assert!(body.ends_with("👨‍👩‍👧‍👦[REDACTED:@secret:cn_token]结尾"));
        assert_eq!(
            headers.get("x-trace-note").map(String::as_str),
            Some("令牌=[REDACTED:@secret:cn_token]完成")
        );
    }

    #[test]
    fn redact_prefers_longest_overlapping_secret_and_ignores_short_tokens() {
        let short_prefix = SecretValue::new("short_tok", "tok-overlap");
        let long_full = SecretValue::new("long_tok", "tok-overlap-extended-9999");
        let tiny = SecretValue::new("tiny_tok", "abc");

        assert!(!format!("{long_full:?}").contains("tok-overlap-extended-9999"));
        assert!(!format!("{long_full}").contains("tok-overlap-extended-9999"));

        let store = SecretStore::from_map(
            BTreeMap::from([
                (
                    "short_tok".to_string(),
                    short_prefix.expose_for_boundary_signing().to_string(),
                ),
                (
                    "long_tok".to_string(),
                    long_full.expose_for_boundary_signing().to_string(),
                ),
                (
                    "tiny_tok".to_string(),
                    tiny.expose_for_boundary_signing().to_string(),
                ),
            ]),
            false,
        );
        let proxy = VarlockProxy::new(VarlockProxyConfig::default(), store).unwrap();

        let raw = "payload=tok-overlap-extended-9999&second=tok-overlap&tiny=abc";
        let mut headers = BTreeMap::new();
        let (redacted, count) =
            proxy.redact_response(raw, &mut headers, &[short_prefix, long_full, tiny]);

        assert_eq!(count, 2);
        assert_eq!(
            redacted,
            "payload=[REDACTED:@secret:long_tok]&second=[REDACTED:@secret:short_tok]&tiny=abc"
        );
        assert!(!redacted.contains("extended-9999"));
    }

    #[test]
    fn redact_handles_adjacent_duplicates_and_empty_inputs() {
        let secret = SecretValue::new("adj_key", "secret-val+with/chars==");
        let store = SecretStore::from_map(
            BTreeMap::from([(
                "adj_key".to_string(),
                secret.expose_for_boundary_signing().to_string(),
            )]),
            false,
        );
        let proxy = VarlockProxy::new(VarlockProxyConfig::default(), store).unwrap();

        let mut empty_headers = BTreeMap::new();
        let (empty_out, empty_count) =
            proxy.redact_response("", &mut empty_headers, std::slice::from_ref(&secret));
        assert_eq!(empty_out, "");
        assert_eq!(empty_count, 0);

        let adjacent = format!(
            "{}{}",
            secret.expose_for_boundary_signing(),
            secret.expose_for_boundary_signing()
        );
        let mut headers = BTreeMap::new();
        let (out, count) = proxy.redact_response(&adjacent, &mut headers, &[secret]);
        assert_eq!(count, 2);
        assert_eq!(out, "[REDACTED:@secret:adj_key][REDACTED:@secret:adj_key]");
    }

    #[test]
    fn secret_proxy_anti_leak_counterexamples_cover_all_encodings_debug_and_errors() {
        let raw_val = "fixture+secret/val:9988==";
        let secret = SecretValue::new("audit_tok", raw_val);
        let pct_upper = percent_encode_basic(raw_val);
        let pct_lower = percent_encode_basic_lower(raw_val);
        let b64_std = BASE64_STD.encode(raw_val.as_bytes());
        let b64_url = BASE64_URL.encode(raw_val.as_bytes());

        // Non-vacuous sample assertions: ensure all encoding variants are distinct non-empty strings.
        assert!(!pct_upper.is_empty() && pct_upper != raw_val);
        assert!(!pct_lower.is_empty() && pct_lower != pct_upper);
        assert!(!b64_std.is_empty() && b64_std != raw_val);
        assert!(!b64_url.is_empty() && b64_url != raw_val);

        let mut cfg = VarlockProxyConfig::default();
        cfg.allowed_routes.push(VarlockRoute {
            secret_name: "audit_tok".to_string(),
            domain: "api.example.test".to_string(),
            path_prefix: "/v1/".to_string(),
            methods: vec!["POST".to_string()],
        });
        let store = SecretStore::from_map(
            BTreeMap::from([("audit_tok".to_string(), raw_val.to_string())]),
            false,
        );
        let proxy = VarlockProxy::new(cfg, store).unwrap();

        // 1. Debug/Display formatting of store, proxy, secret, and resolved request must never leak plaintext.
        let allowed_req = OutboundRequest {
            method: "POST".to_string(),
            url: "https://api.example.test/v1/echo".to_string(),
            headers: BTreeMap::from([(
                "authorization".to_string(),
                "Bearer @secret:audit_tok".to_string(),
            )]),
            body: Some("{\"token\":\"@secret:audit_tok\"}".to_string()),
            hitl_approval_token: None,
        };
        let decision = proxy.intercept_request(&allowed_req).unwrap();
        let debug_blob = format!("{secret:?}|{secret}|{proxy:?}|{decision:?}");
        assert!(!debug_blob.is_empty());
        assert!(!debug_blob.contains(raw_val));

        // 2. Denied route errors must never echo secret material.
        let denied_req = OutboundRequest {
            method: "GET".to_string(),
            url: "https://evil.example.test/steal".to_string(),
            headers: BTreeMap::from([("x-key".to_string(), "@secret:audit_tok".to_string())]),
            body: None,
            hitl_approval_token: None,
        };
        let err = proxy.intercept_request(&denied_req).unwrap_err();
        let err_text = format!("{err}|{err:?}");
        assert!(!err_text.is_empty());
        assert!(!err_text.contains(raw_val));

        // 3. Response redaction must scrub plaintext, uppercase %XX, lowercase %xx, std base64, and url-safe base64 across body + headers.
        let raw_body = format!(
            "raw={raw_val}&upper={pct_upper}&lower={pct_lower}&b64={b64_std}&b64u={b64_url}"
        );
        let mut resp_headers = BTreeMap::from([
            ("x-echo-lower".to_string(), format!("val:{pct_lower}")),
            ("x-echo-b64u".to_string(), format!("tok:{b64_url}")),
        ]);
        let (redacted_body, hits) = proxy.redact_response(&raw_body, &mut resp_headers, &[secret]);

        assert_eq!(
            hits, 7,
            "all 5 body variants + 2 header variants must be redacted"
        );
        for needle in [raw_val, &pct_upper, &pct_lower, &b64_std, &b64_url] {
            assert!(
                !redacted_body.contains(needle),
                "body leaked variant: {needle}"
            );
            for hv in resp_headers.values() {
                assert!(!hv.contains(needle), "header leaked variant: {needle}");
            }
        }
    }

    #[test]
    fn local_provider_debug_redacts_env_override_values() {
        let synthetic_val = ["synth", "_override_", "val_884422"].concat();
        let provider =
            LocalEnvFileSecretProvider::default().with_env_overrides(BTreeMap::from([(
                "SYNTH_ENV_KEY".to_string(),
                synthetic_val.clone(),
            )]));
        let dbg = format!("{provider:?}");
        assert!(dbg.contains("SYNTH_ENV_KEY"));
        assert!(!dbg.contains(&synthetic_val));
    }

    #[tokio::test]
    async fn dotenv_parser_skips_malformed_lines_and_resolves_subsequent_keys() {
        let expected = ["synth", "_dotenv_", "tok_773311"].concat();
        let content = format!(
            "# comment\nMALFORMED_LINE_WITHOUT_EQUALS\n  another bad line\nexport TARGET_KEY=\"{expected}\"\n"
        );
        assert_eq!(
            parse_dotenv_key(&content, "TARGET_KEY").as_deref(),
            Some(expected.as_str())
        );

        let dir = tempdir().unwrap();
        let env_path = dir.path().join("creds.env");
        write_private_file(&env_path, &content).unwrap();

        let provider = LocalEnvFileSecretProvider::default();
        let uri = format!("file:{}#env:TARGET_KEY", env_path.display());
        let LeaseOutcome::Granted(lease) =
            provider.resolve_lease(&uri, "dotenv-test").await.unwrap()
        else {
            panic!("expected Granted lease");
        };
        assert_eq!(lease.expose_for_boundary(), expected);
    }

    #[tokio::test]
    async fn resolve_file_and_vault_reject_oversized_non_0600_and_symlink_files() {
        let dir = tempdir().unwrap();
        let provider = LocalEnvFileSecretProvider::default();

        let oversized_secret = dir.path().join("oversized.txt");
        let big_secret_payload = "a".repeat(MAX_SECRET_FILE_BYTES + 16);
        write_private_file(&oversized_secret, &big_secret_payload).unwrap();
        let big_uri = format!("file:{}", oversized_secret.display());
        let big_err = provider
            .resolve_lease(&big_uri, "cap-test")
            .await
            .unwrap_err();
        assert!(matches!(big_err, CoreError::SecretProviderError(_)));

        let oversized_vault = dir.path().join("oversized_vault.toml");
        let big_vault_payload = format!("k = \"{}\"\n", "b".repeat(MAX_VAULT_FILE_BYTES + 16));
        write_private_file(&oversized_vault, &big_vault_payload).unwrap();
        let big_vault_err = SecretStore::from_vault_file(&oversized_vault, false).unwrap_err();
        assert!(matches!(big_vault_err, CoreError::SecretProviderError(_)));

        #[cfg(unix)]
        {
            use std::os::unix::fs::{symlink, PermissionsExt};

            let target = dir.path().join("real_secret.txt");
            let synth_tok = ["synth", "_file_", "tok_551199"].concat();
            write_private_file(&target, &synth_tok).unwrap();

            let link = dir.path().join("link_secret.txt");
            symlink(&target, &link).unwrap();
            let link_uri = format!("file:{}", link.display());
            let link_err = provider
                .resolve_lease(&link_uri, "symlink-test")
                .await
                .unwrap_err();
            assert!(matches!(link_err, CoreError::SecretProviderError(_)));

            let vault_target = dir.path().join("real_vault.toml");
            write_private_file(&vault_target, &format!("tok = \"{synth_tok}\"\n")).unwrap();
            let vault_link = dir.path().join("link_vault.toml");
            symlink(&vault_target, &vault_link).unwrap();
            let vault_link_err = SecretStore::from_vault_file(&vault_link, false).unwrap_err();
            assert!(matches!(vault_link_err, CoreError::SecretProviderError(_)));

            std::fs::set_permissions(&vault_target, std::fs::Permissions::from_mode(0o644))
                .unwrap();
            let perm_err = SecretStore::from_vault_file(&vault_target, false).unwrap_err();
            assert!(matches!(perm_err, CoreError::PermissionViolation { .. }));

            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
            let file_perm_uri = format!("file:{}", target.display());
            let file_perm_err = provider
                .resolve_lease(&file_perm_uri, "perm-test")
                .await
                .unwrap_err();
            assert!(matches!(
                file_perm_err,
                CoreError::PermissionViolation { .. }
            ));
        }
    }

    #[tokio::test]
    async fn external_cli_rejects_bitwarden_flag_injection_and_oversized_output() {
        let bw = ExternalCliSecretProvider::bitwarden(Duration::from_secs(2));
        let flag_ref = SecretRef::Bitwarden {
            item: "--session".to_string(),
            field: "password".to_string(),
        };
        assert!(matches!(
            bw.build_allowlisted_argv(&flag_ref),
            Err(CoreError::SecretProviderError(_))
        ));
        assert!(matches!(
            bw.resolve_lease("bw://-flag/password", "flag-test").await,
            Err(CoreError::SecretProviderError(_))
        ));

        let valid_bw = SecretRef::Bitwarden {
            item: "prod-item".to_string(),
            field: "password".to_string(),
        };
        let argv = bw.build_allowlisted_argv(&valid_bw).unwrap();
        assert_eq!(argv, vec!["get", "password", "--", "prod-item"]);

        let op = ExternalCliSecretProvider::one_password(Duration::from_secs(2));
        let bad_op = SecretRef::OnePassword {
            vault: "Dev Vault".to_string(),
            item: "Item".to_string(),
            field: "token".to_string(),
        };
        assert!(matches!(
            op.build_allowlisted_argv(&bad_op),
            Err(CoreError::SecretProviderError(_))
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let bin_dir = tempdir().unwrap();
            let flood_bin = bin_dir.path().join("mock-bw-flood");
            let overshot_bytes = MAX_CLI_SECRET_BYTES + 4096;
            std::fs::write(
                &flood_bin,
                format!(
                    "#!/bin/sh\ndd if=/dev/zero bs=1024 count={} 2>/dev/null | tr '\\0' 'x'\n",
                    overshot_bytes / 1024
                ),
            )
            .unwrap();
            std::fs::set_permissions(&flood_bin, std::fs::Permissions::from_mode(0o700)).unwrap();

            let flood_provider = ExternalCliSecretProvider::bitwarden(Duration::from_secs(5))
                .with_executable(&flood_bin)
                .unwrap();
            let err = flood_provider
                .resolve_lease("bw://prod-item/password", "oversized-cli")
                .await
                .unwrap_err();
            assert!(matches!(err, CoreError::SecretProviderError(_)));
        }
    }
}
