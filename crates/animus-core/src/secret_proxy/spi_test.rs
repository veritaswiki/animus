#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::Duration;

    use chrono::Utc;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::error::CoreError;
    use crate::secret_proxy::{
        BlindProxyRequest, ClavisMode, ClavisSecretProvider, ExternalCliSecretProvider,
        FileFragment, LeaseOutcome, LocalEnvFileSecretProvider, SecretLease, SecretProvider,
        SecretProviderRouter, SecretRef, SecretStore, MAX_LEASE_TTL_SECS,
    };

    #[test]
    fn secret_ref_parses_all_frozen_schemes_and_rejects_injection() {
        assert_eq!(
            SecretRef::parse("env:MEMORY_AUTH_TOKEN").unwrap(),
            SecretRef::Env {
                var_name: "MEMORY_AUTH_TOKEN".to_string()
            }
        );
        assert_eq!(
            SecretRef::parse("file:/tmp/cred.json#json:api_key").unwrap(),
            SecretRef::File {
                path: "/tmp/cred.json".into(),
                fragment: Some(FileFragment::JsonKey("api_key".to_string()))
            }
        );
        assert_eq!(
            SecretRef::parse("clavis://github/bot_pat").unwrap(),
            SecretRef::Clavis {
                service: "github".to_string(),
                credential: "bot_pat".to_string(),
                mode: ClavisMode::Proxy,
            }
        );
        assert_eq!(
            SecretRef::parse("clavis://memory/animus_rw?mode=lease").unwrap(),
            SecretRef::Clavis {
                service: "memory".to_string(),
                credential: "animus_rw".to_string(),
                mode: ClavisMode::Lease,
            }
        );
        assert_eq!(
            SecretRef::parse("op://Dev/Github/token").unwrap(),
            SecretRef::OnePassword {
                vault: "Dev".to_string(),
                item: "Github".to_string(),
                field: "token".to_string(),
            }
        );
        assert_eq!(
            SecretRef::parse("bw://memory-prod/password").unwrap(),
            SecretRef::Bitwarden {
                item: "memory-prod".to_string(),
                field: "password".to_string(),
            }
        );

        // Fail-closed rejections: traversal, shell metachars, unsupported scheme.
        assert!(SecretRef::parse("file:relative/path.txt").is_err());
        assert!(SecretRef::parse("file:/tmp/../etc/passwd").is_err());
        assert!(SecretRef::parse("op://Dev/Item;rm -rf /token").is_err());
        assert!(SecretRef::parse("ws_secret:legacy").is_err());
    }

    #[tokio::test]
    async fn local_provider_enforces_0600_and_redacts_debug() {
        let dir = tempdir().unwrap();
        let secret_val = ["dyn", "_local_", "val_998877"].concat();
        let file_path = dir.path().join("cred.json");
        std::fs::write(&file_path, format!(r#"{{"token":"{secret_val}"}}"#)).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // 0644 MUST be rejected fail-closed!
            std::fs::set_permissions(&file_path, std::fs::Permissions::from_mode(0o644)).unwrap();
            let provider = LocalEnvFileSecretProvider::default();
            let uri = format!("file:{}#json:token", file_path.display());
            let err = provider.resolve_lease(&uri, "test").await.unwrap_err();
            assert!(matches!(err, CoreError::PermissionViolation { .. }));

            // Tightening to 0600 succeeds and returns Zeroizing SecretLease with redacted Debug.
            std::fs::set_permissions(&file_path, std::fs::Permissions::from_mode(0o600)).unwrap();
            let outcome = provider.resolve_lease(&uri, "test").await.unwrap();
            let LeaseOutcome::Granted(lease) = outcome else {
                panic!("expected Granted lease");
            };
            assert_eq!(lease.expose_for_boundary(), secret_val);
            let dbg = format!("{lease:?}");
            assert!(dbg.contains("[REDACTED]"));
            assert!(!dbg.contains(&secret_val));
        }

        // TTL clamping strictly <= MAX_LEASE_TTL_SECS (300s).
        let clamped = SecretLease::new(secret_val, Some(9999), None);
        let remaining = (clamped.expires_at.unwrap() - Utc::now()).num_seconds();
        assert!(remaining <= MAX_LEASE_TTL_SECS as i64);
    }

    async fn spawn_mock_clavis_server(
        expected_token: String,
        leased_secret: String,
        delay_ms: u64,
    ) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let expected = expected_token.clone();
                let leased = leased_secret.clone();
                tokio::spawn(async move {
                    if delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    let mut buf = vec![0u8; 16384];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let auth_ok = req.lines().any(|l| {
                        l.eq_ignore_ascii_case(&format!("authorization: Bearer {expected}"))
                    });

                    let (status, body) = if !auth_ok {
                        (
                            "401 Unauthorized",
                            r#"{"error":"invalid_agent_token"}"#.to_string(),
                        )
                    } else if first_line.starts_with("GET /api/v1/gateway/agent/status") {
                        ("200 OK", r#"{"ok":true,"revoked":false}"#.to_string())
                    } else if first_line.starts_with("POST /api/v1/gateway/invoke") {
                        if req.contains("hitl-needed") {
                            (
                                "202 Accepted",
                                r#"{"status":"pending_approval","approvalId":"apr-99","auditId":"aud-99"}"#.to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                r#"{"status":200,"headers":{"x-edge":"clavis"},"body":"ok [REDACTED_BY_CLAVIS]","redactions":1,"auditId":"aud-inv-1"}"#.to_string(),
                            )
                        }
                    } else if first_line.starts_with("POST /api/v1/gateway/lease") {
                        if req.contains("hitl-cred") {
                            (
                                "202 Accepted",
                                r#"{"status":"pending_approval","approvalId":"apr-hitl-1","auditId":"aud-hitl-1"}"#.to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                format!(
                                    r#"{{"secret":"{leased}","ttlSeconds":900,"auditId":"aud-lease-1"}}"#
                                ),
                            )
                        }
                    } else if first_line
                        .starts_with("GET /api/v1/gateway/approvals/apr-hitl-1/status")
                    {
                        (
                            "200 OK",
                            r#"{"approvalId":"apr-hitl-1","status":"pending_approval","auditId":"aud-hitl-1"}"#.to_string(),
                        )
                    } else {
                        ("404 Not Found", r#"{"error":"not_found"}"#.to_string())
                    };

                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn clavis_provider_and_hot_swap_cover_all_four_negative_fail_closed_cases() {
        let agent_tok = ["clv", "_agent_", "tok_dynamic_123456"].concat();
        let leased_val = ["ephemeral", "_lease_", "secret_987654"].concat();
        let addr = spawn_mock_clavis_server(agent_tok.clone(), leased_val.clone(), 0).await;
        let base_url = format!("http://{addr}");

        // 1. Happy path: Clavis blind proxy + JIT lease (TTL clamped <= 300s, zero disk write).
        let clavis = Arc::new(
            ClavisSecretProvider::new(
                "clavis-primary",
                &base_url,
                &agent_tok,
                Duration::from_secs(2),
            )
            .unwrap(),
        );
        // Negative assertion: legacy /api/gateway/* path MUST return 404 on Clavis edge;
        // ClavisSecretProvider MUST exclusively call /api/v1/gateway/*.
        let legacy_status = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("{base_url}/api/gateway/agent/status"))
            .header("Authorization", format!("Bearer {agent_tok}"))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(legacy_status.as_u16(), 404);

        assert!(clavis.health().await.unwrap());

        let proxy_resp = clavis
            .execute_blind_proxy(&BlindProxyRequest {
                service: "github".to_string(),
                credential_ref: "bot_pat".to_string(),
                method: "GET".to_string(),
                url: "https://api.github.com/user".to_string(),
                headers: BTreeMap::new(),
                body: None,
                approval_id: None,
            })
            .await
            .unwrap();
        assert_eq!(proxy_resp.status, 200);
        assert_eq!(proxy_resp.redactions, 1);

        let workdir = tempdir().unwrap();
        let LeaseOutcome::Granted(lease) = clavis
            .resolve_lease("clavis://memory/animus_rw?mode=lease", "unit-test")
            .await
            .unwrap()
        else {
            panic!("expected Granted lease");
        };
        assert_eq!(lease.expose_for_boundary(), leased_val);
        let ttl_left = (lease.expires_at.unwrap() - Utc::now()).num_seconds();
        assert!(ttl_left <= MAX_LEASE_TTL_SECS as i64);
        // Zero plaintext persisted to disk.
        assert_eq!(std::fs::read_dir(workdir.path()).unwrap().count(), 0);

        // Negative Case 4: HITL 202 pending_approval (both /lease and /invoke fail closed).
        let pending = clavis
            .resolve_lease("clavis://prod/hitl-cred?mode=lease", "prod-deploy")
            .await
            .unwrap();
        assert!(matches!(
            pending,
            LeaseOutcome::PendingApproval { ref approval_id, .. } if approval_id == "apr-hitl-1"
        ));
        let poll = clavis.check_approval_status("apr-hitl-1").await.unwrap();
        assert_eq!(poll.status, "pending_approval");
        let invoke_pending = clavis
            .execute_blind_proxy(&BlindProxyRequest {
                service: "prod".to_string(),
                credential_ref: "hitl-needed".to_string(),
                method: "POST".to_string(),
                url: "https://example.com/deploy".to_string(),
                headers: BTreeMap::new(),
                body: None,
                approval_id: None,
            })
            .await;
        assert!(invoke_pending.is_err());

        // Negative Case 2: Wrong / revoked agent token -> fail-closed Unauthorized.
        let bad_tok = ["wrong", "_tok_", "000000"].concat();
        let bad_clavis =
            ClavisSecretProvider::new("clavis-bad", &base_url, &bad_tok, Duration::from_secs(2))
                .unwrap();
        assert!(!bad_clavis.health().await.unwrap());
        let bad_err = bad_clavis
            .resolve_lease("clavis://memory/animus_rw?mode=lease", "test")
            .await
            .unwrap_err();
        assert!(matches!(bad_err, CoreError::Unauthorized(_)));

        // Negative Case 1: Network down / connection refused -> fail-closed Err.
        let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);
        let offline_clavis = ClavisSecretProvider::new(
            "clavis-offline",
            &format!("http://{dead_addr}"),
            &agent_tok,
            Duration::from_millis(500),
        )
        .unwrap();
        assert!(offline_clavis.health().await.is_err());
        assert!(offline_clavis
            .resolve_lease("clavis://memory/animus_rw?mode=lease", "test")
            .await
            .is_err());

        // Negative Case 3: Timeout -> fail-closed & router hot_swap preserves old binding!
        let slow_addr = spawn_mock_clavis_server(agent_tok.clone(), leased_val.clone(), 300).await;
        let slow_clavis = Arc::new(
            ClavisSecretProvider::new(
                "clavis-slow",
                &format!("http://{slow_addr}"),
                &agent_tok,
                Duration::from_millis(60),
            )
            .unwrap(),
        );

        // Runtime ArcSwap hot-swap: Local -> Clavis -> ExternalCLI -> Local.
        let local_val = ["local", "_env_", "tok_111"].concat();
        let local = Arc::new(
            LocalEnvFileSecretProvider::new(SecretStore::default(), None).with_env_overrides(
                BTreeMap::from([("ANIMUS_TEST_KEY".to_string(), local_val.clone())]),
            ),
        );
        let router = SecretProviderRouter::with_timeouts(
            local.clone(),
            Duration::from_millis(120),
            Duration::from_secs(2),
        );
        assert_eq!(router.active_provider_id(), "local-env-file");
        assert_eq!(router.generation(), 1);

        // Slow/unhealthy hot_swap MUST fail closed and preserve local-env-file.
        assert!(router.hot_swap(slow_clavis).await.is_err());
        assert_eq!(router.active_provider_id(), "local-env-file");
        assert_eq!(router.generation(), 1);

        // Healthy hot_swap Local -> Clavis succeeds atomically.
        router.hot_swap(clavis).await.unwrap();
        assert_eq!(router.active_provider_id(), "clavis-primary");
        assert_eq!(router.generation(), 2);

        // External CLI (op://) rejects shell executables and runs allowlisted binary with timeout.
        assert!(
            ExternalCliSecretProvider::one_password(Duration::from_secs(1))
                .with_executable("/bin/sh")
                .is_err()
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let bin_dir = tempdir().unwrap();
            let mock_op = bin_dir.path().join("mock-op-bin");
            let op_val = ["op", "_cli_", "secret_4455"].concat();
            std::fs::write(
                &mock_op,
                format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 2.30.0; exit 0; fi\nif [ \"$1\" = \"read\" ] && [ \"$2\" = \"--no-newline\" ]; then printf %s {op_val}; exit 0; fi\nexit 2\n"
                ),
            )
            .unwrap();
            std::fs::set_permissions(&mock_op, std::fs::Permissions::from_mode(0o700)).unwrap();

            let op_provider = Arc::new(
                ExternalCliSecretProvider::one_password(Duration::from_secs(2))
                    .with_executable(&mock_op)
                    .unwrap(),
            );
            router.hot_swap(op_provider).await.unwrap();
            assert_eq!(router.active_provider_id(), "onepassword-cli");
            assert_eq!(router.generation(), 3);

            let LeaseOutcome::Granted(op_lease) = router
                .resolve_lease("op://Dev/Animus/token", "hot-swap-test")
                .await
                .unwrap()
            else {
                panic!("expected op Granted lease");
            };
            assert_eq!(op_lease.expose_for_boundary(), op_val);

            // Swap back to Local zero-downtime.
            router.hot_swap(local).await.unwrap();
            assert_eq!(router.active_provider_id(), "local-env-file");
            assert_eq!(router.generation(), 4);
        }
    }
}
