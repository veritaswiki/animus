#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use animus_protocol::{AttributionVerdict, LearningEdge};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use zeroize::Zeroizing;

    use crate::ai_memory::build_identity_slot;
    use crate::error::CoreError;
    use crate::memory::{
        ExternalMemoryProvider, ExternalMemoryProviderConfig, MemoryCompileInput, MemoryDerefInput,
        MemoryFeedbackInput, MemoryFeedbackVerdict, MemoryProvider, MemoryQuery, MemoryRouter,
        MemoryRouterConfig, MemoryWriteCandidate, MemoryWriteOutcome, SessionFrameProvider,
        MAX_DEREF_BYTES,
    };

    const MOCK_PREFIX_HASH: &str =
        "1111111111111111111111111111111111111111111111111111111111111111";

    async fn spawn_mock_memory_server(
        expected_token: String,
        allowed_space: String,
    ) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let tok = expected_token.clone();
                let allowed = allowed_space.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 32768];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or("");
                    let body_part = req.split("\r\n\r\n").nth(1).unwrap_or("");

                    let auth_ok = req
                        .lines()
                        .any(|l| l.eq_ignore_ascii_case(&format!("authorization: Bearer {tok}")));

                    let (status, extra_hdr, body) = if first.starts_with("GET /healthz") {
                        (
                            "200 OK",
                            "",
                            r#"{"status":"ok","service":"memory-engine","version":"0.4.0"}"#
                                .to_string(),
                        )
                    } else if !auth_ok {
                        (
                            "401 Unauthorized",
                            "",
                            r#"{"error":"unauthorized"}"#.to_string(),
                        )
                    } else if first.starts_with("POST /v1/compile") {
                        let json: serde_json::Value =
                            serde_json::from_str(body_part).unwrap_or_default();
                        let space = json.get("space_id").and_then(|v| v.as_str()).unwrap_or("");
                        if space != allowed {
                            (
                                "403 Forbidden",
                                "",
                                r#"{"error":"space_forbidden"}"#.to_string(),
                            )
                        } else if body_part.contains("TRIGGER_422_SECRET") {
                            (
                                "422 Unprocessable Entity",
                                "",
                                r#"{"error":"secret_detected","rule_id":"ingress_secret"}"#
                                    .to_string(),
                            )
                        } else {
                            let unchanged = json.get("known_prefix_hash").and_then(|v| v.as_str())
                                == Some(MOCK_PREFIX_HASH);
                            (
                                "200 OK",
                                "",
                                serde_json::json!({
                                    "frame_id": "frm-memory-01",
                                    "space_id": space,
                                    "prefix_hash": MOCK_PREFIX_HASH,
                                    "prefix_unchanged": unchanged,
                                    "rendered_text": "[FROZEN_PREFIX]\nKeep hot frame <= 3 KiB."
                                })
                                .to_string(),
                            )
                        }
                    } else if first.starts_with("POST /v1/recall") {
                        let json: serde_json::Value =
                            serde_json::from_str(body_part).unwrap_or_default();
                        let space = json.get("space_id").and_then(|v| v.as_str()).unwrap_or("");
                        if space != allowed {
                            (
                                "403 Forbidden",
                                "",
                                r#"{"error":"space_forbidden"}"#.to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                "",
                                serde_json::json!({
                                    "space_id": space,
                                    "hits": [{
                                        "atom_id": "01JMEMATOM0000000000000001",
                                        "clause": "forbid unsafe_code -> use safe Rust",
                                        "score": 0.96
                                    }]
                                })
                                .to_string(),
                            )
                        }
                    } else if first.starts_with("POST /v1/deref") {
                        let big_blob = "d".repeat(20_000);
                        (
                            "200 OK",
                            "",
                            serde_json::json!({
                                "atoms": [],
                                "blobs": [{ "text_utf8": big_blob }],
                                "truncated": true
                            })
                            .to_string(),
                        )
                    } else if first.starts_with("POST /mcp") {
                        let json: serde_json::Value =
                            serde_json::from_str(body_part).unwrap_or_default();
                        let method = json.get("method").and_then(|v| v.as_str()).unwrap_or("");
                        if method == "initialize" {
                            (
                                "200 OK",
                                "Mcp-Session-Id: 01JTESTSESSION000000000001\r\n",
                                r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}}"#.to_string(),
                            )
                        } else if body_part.contains("TRIGGER_422_SECRET") {
                            (
                                "422 Unprocessable Entity",
                                "",
                                r#"{"error":"secret_detected","rule_id":"ingress_secret"}"#
                                    .to_string(),
                            )
                        } else {
                            let tool = json
                                .get("params")
                                .and_then(|p| p.get("name"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let args = json
                                .get("params")
                                .and_then(|p| p.get("arguments"))
                                .cloned()
                                .unwrap_or_default();
                            if tool == "mem_assert" {
                                let space =
                                    args.get("space_id").and_then(|v| v.as_str()).unwrap_or("");
                                if space != allowed {
                                    (
                                        "200 OK",
                                        "",
                                        r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32003,"message":"forbidden space"}}"#.to_string(),
                                    )
                                } else {
                                    (
                                        "200 OK",
                                        "",
                                        r#"{"jsonrpc":"2.0","id":2,"result":{"structuredContent":{"atom_id":"01JMEMASSERT00000000000001"}}}"#.to_string(),
                                    )
                                }
                            } else {
                                (
                                    "200 OK",
                                    "",
                                    r#"{"jsonrpc":"2.0","id":2,"result":{"ok":true}}"#.to_string(),
                                )
                            }
                        }
                    } else {
                        ("404 Not Found", "", r#"{"error":"not_found"}"#.to_string())
                    };

                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        addr
    }

    fn sample_candidate(space_id: &str) -> MemoryWriteCandidate {
        MemoryWriteCandidate {
            title: "Enforce KV prefix stability".to_string(),
            cue: "kv_prefix_drift".to_string(),
            lesson: "Keep frozen prefix sorted before dynamic slots".to_string(),
            evidence: "verified via cargo test --workspace".to_string(),
            confidence: 0.94,
            cas_hash: None,
            verdict: AttributionVerdict::Attributed,
            learning_edge: Some(LearningEdge {
                failure_pattern: "kv_prefix_drift".to_string(),
                root_cause: "dynamic slot inserted before identity".to_string(),
                splitter_rule_update: "partition stable_prefix first".to_string(),
            }),
            space_id: Some(space_id.to_string()),
            tags: vec!["external-memory".to_string()],
        }
    }

    #[tokio::test]
    async fn external_memory_provider_e2e_kv_cache_403_422_confounded_and_circuit_breaker_fallback()
    {
        let token = ["mem", "_scoped_", "workbiz_tok_9911"].concat();
        let addr = spawn_mock_memory_server(token.clone(), "work-biz".to_string()).await;
        let base_url = format!("http://{addr}");

        let provider = Arc::new(
            ExternalMemoryProvider::new(ExternalMemoryProviderConfig {
                provider_id: "external-memory".to_string(),
                base_url: base_url.clone(),
                space_id: "work-biz".to_string(),
                auth_token: Some(Zeroizing::new(token.clone())),
                read_timeout: Duration::from_secs(2),
                write_timeout: Duration::from_secs(2),
                max_active_rules: Some(10),
                session_start_max_bytes: Some(3072),
                read_only: false,
            })
            .unwrap(),
        );

        assert!(provider.health().await.unwrap().healthy);
        let c1 = provider
            .compile_context(&MemoryCompileInput {
                active_goal: Some("Verify External Memory SPI".to_string()),
                ..MemoryCompileInput::default()
            })
            .await
            .unwrap();
        assert!(!c1.prefix_unchanged);
        assert_eq!(c1.frame.prefix_hash, MOCK_PREFIX_HASH);

        let c2 = provider
            .compile_context(&MemoryCompileInput {
                active_goal: Some("Verify External Memory SPI".to_string()),
                known_prefix_hash: Some(MOCK_PREFIX_HASH.to_string()),
                ..MemoryCompileInput::default()
            })
            .await
            .unwrap();
        assert!(c2.prefix_unchanged);

        let recalled = provider
            .recall(&MemoryQuery {
                text: "unsafe_code".to_string(),
                space_id: Some("work-biz".to_string()),
                limit: 5,
                max_bytes: None,
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].id, "01JMEMATOM0000000000000001");

        let derefed = provider
            .deref(&MemoryDerefInput {
                ref_uri: "memory://blob/01JBLOB".to_string(),
                byte_limit: 65_536,
            })
            .await
            .unwrap();
        assert!(derefed.byte_len <= MAX_DEREF_BYTES);
        assert!(derefed.truncated);

        let written = provider
            .assert_learning(&sample_candidate("work-biz"))
            .await
            .unwrap();
        assert_eq!(
            written,
            MemoryWriteOutcome::Written {
                provider_id: "external-memory".to_string(),
                record_id: "01JMEMASSERT00000000000001".to_string(),
            }
        );
        provider
            .record_feedback(&MemoryFeedbackInput {
                record_id: "frm-memory-01".to_string(),
                verdict: MemoryFeedbackVerdict::Helped,
                reason: Some("cached prefix hit".to_string()),
                session_id: None,
            })
            .await
            .unwrap();

        let confounded = MemoryWriteCandidate {
            verdict: AttributionVerdict::Confounded,
            ..sample_candidate("work-biz")
        };
        assert!(matches!(
            provider.assert_learning(&confounded).await.unwrap(),
            MemoryWriteOutcome::Blocked { .. }
        ));

        let cross_err = provider
            .recall(&MemoryQuery {
                text: "secret".to_string(),
                space_id: Some("ops-infra".to_string()),
                limit: 5,
                max_bytes: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(cross_err, CoreError::Unauthorized(_)));
        let cross_write = provider
            .assert_learning(&sample_candidate("ops-infra"))
            .await
            .unwrap_err();
        assert!(matches!(cross_write, CoreError::Unauthorized(_)));

        let mut fw_cand = sample_candidate("work-biz");
        fw_cand.evidence = ["TRIGGER", "_422_", "SECRET"].concat();
        assert!(provider.assert_learning(&fw_cand).await.is_err());

        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let offline_provider = Arc::new(
            ExternalMemoryProvider::new(ExternalMemoryProviderConfig {
                provider_id: "external-memory-offline".to_string(),
                base_url: format!("http://{dead_addr}"),
                space_id: "work-biz".to_string(),
                auth_token: Some(Zeroizing::new(token)),
                read_timeout: Duration::from_millis(300),
                write_timeout: Duration::from_millis(300),
                max_active_rules: None,
                session_start_max_bytes: Some(3072),
                read_only: false,
            })
            .unwrap(),
        );
        let fallback = Arc::new(SessionFrameProvider::new(
            vec![build_identity_slot(
                "id-fb",
                "Fallback invariant",
                100,
                None,
            )],
            None,
        ));
        let router = MemoryRouter::new(
            Some(offline_provider),
            fallback,
            MemoryRouterConfig {
                failure_threshold: 3,
                circuit_open_duration: Duration::from_secs(15),
                ..MemoryRouterConfig::default()
            },
        );
        for _ in 0..3 {
            let compiled = router
                .compile_context(&MemoryCompileInput::default())
                .await
                .unwrap();
            assert_eq!(compiled.provider_id, "session-frame-fallback");
        }
        assert!(router.is_circuit_open());
        assert_eq!(
            router
                .assert_learning(&sample_candidate("work-biz"))
                .await
                .unwrap(),
            MemoryWriteOutcome::Blocked {
                provider_id: "external-memory-offline".to_string(),
                reason: "primary_circuit_open".to_string(),
            }
        );

        router.hot_swap(provider).await.unwrap();
        assert!(!router.is_circuit_open());
        let recovered = router
            .compile_context(&MemoryCompileInput {
                known_prefix_hash: Some(MOCK_PREFIX_HASH.to_string()),
                ..MemoryCompileInput::default()
            })
            .await
            .unwrap();
        assert_eq!(recovered.provider_id, "external-memory");
        assert!(recovered.prefix_unchanged);
    }
}
