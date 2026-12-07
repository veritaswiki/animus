#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use animus_protocol::{
        AttributionVerdict, LearningEdge, MemoryProviderConfig, MemoryProviderKind,
        VarlockProxyConfig,
    };
    use async_trait::async_trait;
    use chrono::Utc;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::ai_memory::{build_identity_slot, compile_attention_frame};
    use crate::error::CoreError;
    use crate::memory::{
        CompiledMemoryFrame, HttpMemoryDialect, HttpMemoryProvider, MemoryCapabilities,
        MemoryCompileInput, MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput,
        MemoryProvider, MemoryProviderHealth, MemoryQuery, MemoryRecord, MemoryRouter,
        MemoryRouterConfig, MemoryWriteCandidate, MemoryWriteOutcome, SessionFrameProvider,
        DEFAULT_SESSION_FRAME_MAX_BYTES, MAX_DEREF_BYTES, WORKING_CONTEXT_REF_URI,
    };
    use crate::secret_proxy::SecretStore;

    struct MockMemoryProvider {
        id: String,
        healthy: AtomicBool,
        fail_ops: AtomicBool,
        delay_ms: u64,
        write_calls: AtomicUsize,
        written_candidates: Mutex<Vec<MemoryWriteCandidate>>,
    }

    impl MockMemoryProvider {
        fn new(id: &str, healthy: bool) -> Self {
            Self {
                id: id.to_string(),
                healthy: AtomicBool::new(healthy),
                fail_ops: AtomicBool::new(false),
                delay_ms: 0,
                write_calls: AtomicUsize::new(0),
                written_candidates: Mutex::new(Vec::new()),
            }
        }

        fn with_delay_ms(mut self, delay_ms: u64) -> Self {
            self.delay_ms = delay_ms;
            self
        }

        fn set_fail_ops(&self, fail: bool) {
            self.fail_ops.store(fail, Ordering::SeqCst);
        }

        fn write_call_count(&self) -> usize {
            self.write_calls.load(Ordering::SeqCst)
        }

        fn recorded_candidates(&self) -> Vec<MemoryWriteCandidate> {
            self.written_candidates.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl MemoryProvider for MockMemoryProvider {
        fn id(&self) -> &str {
            &self.id
        }

        fn capabilities(&self) -> MemoryCapabilities {
            MemoryCapabilities {
                supports_compile_context: true,
                supports_recall: true,
                supports_deref: true,
                supports_writeback: true,
                supports_feedback: true,
                read_only: false,
                max_active_rules: Some(10),
                session_start_max_bytes: Some(DEFAULT_SESSION_FRAME_MAX_BYTES),
            }
        }

        async fn health(&self) -> Result<MemoryProviderHealth, CoreError> {
            if self.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
            }
            Ok(MemoryProviderHealth {
                provider_id: self.id.clone(),
                healthy: self.healthy.load(Ordering::SeqCst),
                latency_ms: self.delay_ms,
                detail: None,
            })
        }

        async fn compile_context(
            &self,
            input: &MemoryCompileInput,
        ) -> Result<CompiledMemoryFrame, CoreError> {
            if self.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
            }
            if self.fail_ops.load(Ordering::SeqCst) {
                return Err(CoreError::MemoryError(
                    "simulated primary failure".to_string(),
                ));
            }
            let frame = compile_attention_frame(input.identity_slots.clone(), input.max_bytes);
            let prefix_unchanged = input
                .known_prefix_hash
                .as_deref()
                .is_some_and(|h| h == frame.prefix_hash);
            Ok(CompiledMemoryFrame {
                frame,
                prefix_unchanged,
                provider_id: self.id.clone(),
            })
        }

        async fn recall(&self, _query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
            if self.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
            }
            if self.fail_ops.load(Ordering::SeqCst) {
                return Err(CoreError::MemoryError(
                    "simulated recall failure".to_string(),
                ));
            }
            Ok(vec![MemoryRecord {
                id: format!("{}-r1", self.id),
                title: "Primary Rule".to_string(),
                content: "Always keep hot frame <= 3 KiB".to_string(),
                space_id: Some("default".to_string()),
                confidence: 0.95,
                cas_hash: None,
                tags: vec!["core".to_string()],
                created_at: Utc::now(),
            }])
        }

        async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError> {
            if self.fail_ops.load(Ordering::SeqCst) {
                return Err(CoreError::MemoryError(
                    "simulated deref failure".to_string(),
                ));
            }
            let limit = input.effective_byte_limit();
            let content = "x".repeat(limit.min(32));
            Ok(MemoryDerefBundle {
                ref_uri: input.ref_uri.clone(),
                byte_len: content.len(),
                content,
                truncated: false,
                content_sha256: "0".repeat(64),
            })
        }

        async fn assert_learning(
            &self,
            candidate: &MemoryWriteCandidate,
        ) -> Result<MemoryWriteOutcome, CoreError> {
            if self.fail_ops.load(Ordering::SeqCst) {
                return Err(CoreError::MemoryError(
                    "simulated write failure".to_string(),
                ));
            }
            self.write_calls.fetch_add(1, Ordering::SeqCst);
            self.written_candidates
                .lock()
                .unwrap()
                .push(candidate.clone());
            Ok(MemoryWriteOutcome::Written {
                provider_id: self.id.clone(),
                record_id: format!("{}-rec-1", self.id),
            })
        }

        async fn record_feedback(&self, _input: &MemoryFeedbackInput) -> Result<(), CoreError> {
            Ok(())
        }
    }

    fn valid_candidate() -> MemoryWriteCandidate {
        MemoryWriteCandidate {
            title: "Deterministic prefix ordering".to_string(),
            cue: "KV cache miss on dynamic slots".to_string(),
            lesson: "Sort stable prefix slots before dynamic slots".to_string(),
            evidence: "Verified via cargo test --workspace".to_string(),
            confidence: 0.92,
            cas_hash: Some("a".repeat(64)),
            verdict: AttributionVerdict::Attributed,
            learning_edge: Some(LearningEdge {
                failure_pattern: "KV cache miss".to_string(),
                root_cause: "Dynamic slots interleaved before identity".to_string(),
                splitter_rule_update: "Partition stable_prefix before dynamic".to_string(),
            }),
            space_id: Some("ops-infra".to_string()),
            tags: vec!["kv-cache".to_string()],
        }
    }

    #[tokio::test]
    async fn router_hot_swap_is_atomic_and_fails_closed_on_unhealthy_or_timeout() {
        let fallback = Arc::new(SessionFrameProvider::default());
        let p1 = Arc::new(MockMemoryProvider::new("provider-v1", true));
        let router = MemoryRouter::new(
            Some(p1),
            fallback,
            MemoryRouterConfig {
                health_check_timeout: Duration::from_millis(80),
                ..MemoryRouterConfig::default()
            },
        );
        assert_eq!(router.active_provider_id(), "provider-v1");
        assert_eq!(router.generation(), 1);

        // 1. Unhealthy provider MUST fail closed and preserve provider-v1.
        let unhealthy = Arc::new(MockMemoryProvider::new("provider-bad", false));
        assert!(router.hot_swap(unhealthy).await.is_err());
        assert_eq!(router.active_provider_id(), "provider-v1");
        assert_eq!(router.generation(), 1);

        // 2. Timed-out provider MUST fail closed and preserve provider-v1.
        let slow = Arc::new(MockMemoryProvider::new("provider-slow", true).with_delay_ms(250));
        assert!(router.hot_swap(slow).await.is_err());
        assert_eq!(router.active_provider_id(), "provider-v1");
        assert_eq!(router.generation(), 1);

        // 3. Healthy provider atomically swaps in and increments generation.
        let p2 = Arc::new(MockMemoryProvider::new("provider-v2", true));
        let health = router.hot_swap(p2).await.unwrap();
        assert!(health.healthy);
        assert_eq!(router.active_provider_id(), "provider-v2");
        assert_eq!(router.generation(), 2);

        let recalled = router
            .recall(&MemoryQuery {
                text: "hot frame".to_string(),
                space_id: None,
                limit: 5,
                max_bytes: None,
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].id, "provider-v2-r1");
    }

    #[tokio::test]
    async fn router_circuit_breaker_trips_after_three_failures_and_degrades_to_session_frame() {
        let fallback = Arc::new(SessionFrameProvider::new(
            vec![build_identity_slot(
                "id-1",
                "Keep fallback alive",
                100,
                None,
            )],
            None,
        ));
        let primary = Arc::new(MockMemoryProvider::new("flaky-primary", true));
        primary.set_fail_ops(true);

        let router = MemoryRouter::new(
            Some(primary),
            fallback,
            MemoryRouterConfig {
                health_check_timeout: Duration::from_millis(200),
                op_timeout: Duration::from_millis(200),
                failure_threshold: 3,
                circuit_open_duration: Duration::from_secs(15),
            },
        );

        let input = MemoryCompileInput {
            active_goal: Some("Verify circuit breaker".to_string()),
            ..MemoryCompileInput::default()
        };

        // 3 consecutive primary failures automatically fall back to SessionFrameProvider.
        for expected_failures in 1..=3 {
            let compiled = router.compile_context(&input).await.unwrap();
            assert_eq!(compiled.provider_id, "session-frame-fallback");
            assert!(compiled.frame.validate_budget());
            assert_eq!(router.consecutive_failures(), expected_failures);
        }
        assert!(router.is_circuit_open());

        // While circuit is open, assert_learning MUST return Blocked { reason: "primary_circuit_open" }.
        let outcome = router.assert_learning(&valid_candidate()).await.unwrap();
        assert_eq!(
            outcome,
            MemoryWriteOutcome::Blocked {
                provider_id: "flaky-primary".to_string(),
                reason: "primary_circuit_open".to_string(),
            }
        );

        // Hot-swapping to a healthy provider resets the circuit breaker immediately.
        let healthy = Arc::new(MockMemoryProvider::new("fresh-primary", true));
        router.hot_swap(healthy).await.unwrap();
        assert!(!router.is_circuit_open());
        let outcome_after = router.assert_learning(&valid_candidate()).await.unwrap();
        assert!(matches!(
            outcome_after,
            MemoryWriteOutcome::Written { ref provider_id, .. } if provider_id == "fresh-primary"
        ));
    }

    #[tokio::test]
    async fn router_blocks_unattributed_writebacks_and_redacts_secrets_before_primary() {
        let fallback = Arc::new(SessionFrameProvider::default());
        let primary = Arc::new(MockMemoryProvider::new("secure-primary", true));
        let router = MemoryRouter::new(
            Some(primary.clone()),
            fallback,
            MemoryRouterConfig::default(),
        );

        // 1. NoEntry MUST be blocked without reaching primary.
        let no_entry = MemoryWriteCandidate {
            verdict: AttributionVerdict::NoEntry,
            ..valid_candidate()
        };
        assert!(matches!(
            router.assert_learning(&no_entry).await.unwrap(),
            MemoryWriteOutcome::Blocked { .. }
        ));

        // 2. Confounded MUST be blocked without reaching primary.
        let confounded = MemoryWriteCandidate {
            verdict: AttributionVerdict::Confounded,
            ..valid_candidate()
        };
        assert!(matches!(
            router.assert_learning(&confounded).await.unwrap(),
            MemoryWriteOutcome::Blocked { .. }
        ));

        // 3. Missing LearningEdge MUST be blocked without reaching primary.
        let missing_edge = MemoryWriteCandidate {
            learning_edge: None,
            ..valid_candidate()
        };
        assert!(matches!(
            router.assert_learning(&missing_edge).await.unwrap(),
            MemoryWriteOutcome::Blocked { .. }
        ));
        assert_eq!(primary.write_call_count(), 0);

        // 4. Dynamically constructed test credentials MUST be scrubbed before reaching primary.
        let fake_openai = ["sk", "-", "proj", "-", "AbCdEfGhIjKlMnOpQrStUvWxYz123456"].concat();
        let fake_github = ["ghp", "_", "ZyXwVuTsRqPoNmLkJiHgFeDcBa0987654321"].concat();
        let mut leaky = valid_candidate();
        leaky.evidence = format!("token={fake_openai} and gh={fake_github}");
        leaky.learning_edge = Some(LearningEdge {
            failure_pattern: format!("leaked {fake_openai}"),
            root_cause: "unredacted log".to_string(),
            splitter_rule_update: format!("scrub {fake_github}"),
        });

        let written = router.assert_learning(&leaky).await.unwrap();
        assert!(matches!(written, MemoryWriteOutcome::Written { .. }));
        assert_eq!(primary.write_call_count(), 1);

        let stored = primary.recorded_candidates();
        assert_eq!(stored.len(), 1);
        assert!(!stored[0].evidence.contains(&fake_openai));
        assert!(!stored[0].evidence.contains(&fake_github));
        let edge = stored[0].learning_edge.as_ref().unwrap();
        assert!(!edge.failure_pattern.contains(&fake_openai));
        assert!(!edge.splitter_rule_update.contains(&fake_github));
    }

    #[tokio::test]
    async fn session_frame_enforces_3kb_budget_known_prefix_hash_and_16kb_deref_clamp() {
        let dir = tempdir().unwrap();
        let animus_dir = dir.path().join(".animus");
        std::fs::create_dir_all(&animus_dir).unwrap();
        let big_wc = "working-context-line ".repeat(1200);
        std::fs::write(animus_dir.join("working_context.md"), &big_wc).unwrap();

        let provider = SessionFrameProvider::new(
            vec![build_identity_slot(
                "id-core",
                "Zero-dependency Layer 1 invariant.",
                100,
                None,
            )],
            Some(dir.path().to_path_buf()),
        );

        let first = provider
            .compile_context(&MemoryCompileInput {
                active_goal: Some("Deliver hot-swappable SPI".to_string()),
                max_bytes: 8192, // Deliberately above 3 KiB; must be clamped to <= 3072.
                ..MemoryCompileInput::default()
            })
            .await
            .unwrap();
        assert!(!first.prefix_unchanged);
        assert!(first.frame.validate_budget());
        assert!(first.frame.used_bytes <= DEFAULT_SESSION_FRAME_MAX_BYTES);
        assert!(first
            .frame
            .slots
            .iter()
            .any(|s| s.slot_id == "slot-working-context"));

        // Second compile passing known_prefix_hash MUST short-circuit with prefix_unchanged = true.
        let second = provider
            .compile_context(&MemoryCompileInput {
                active_goal: Some("Deliver hot-swappable SPI".to_string()),
                known_prefix_hash: Some(first.frame.prefix_hash.clone()),
                ..MemoryCompileInput::default()
            })
            .await
            .unwrap();
        assert!(second.prefix_unchanged);
        assert_eq!(second.frame.prefix_hash, first.frame.prefix_hash);

        // Deref requesting 64 KiB MUST be clamped strictly to <= 16 KiB (MAX_DEREF_BYTES).
        let derefed = provider
            .deref(&MemoryDerefInput {
                ref_uri: WORKING_CONTEXT_REF_URI.to_string(),
                byte_limit: 65_536,
            })
            .await
            .unwrap();
        assert!(derefed.truncated);
        assert!(derefed.byte_len <= MAX_DEREF_BYTES);
        assert_eq!(derefed.content.len(), derefed.byte_len);
    }

    #[tokio::test]
    async fn http_memory_provider_supports_nowledge_mem_dialect_and_writeback_gate() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let (status, body) = if first_line.starts_with("GET /health") {
                        ("200 OK", r#"{"ok":true}"#.to_string())
                    } else if first_line.starts_with("POST /api/v1/memories/search") {
                        let now = Utc::now().to_rfc3339();
                        (
                            "200 OK",
                            format!(
                                r#"{{"memories":[{{"id":"m1","title":"Rule 1","content":"Keep always-on <= 3KB","confidence":0.95,"tags":["core"],"created_at":"{now}"}},{{"id":"m2","title":"Rule 2","content":"Never pass --agent","confidence":0.99,"tags":["acp"],"created_at":"{now}"}}]}}"#
                            ),
                        )
                    } else if first_line.starts_with("POST /api/v1/memories") {
                        ("200 OK", r#"{"id":"nmem-42"}"#.to_string())
                    } else {
                        ("404 Not Found", r#"{"error":"not found"}"#.to_string())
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

        let cfg = MemoryProviderConfig {
            id: "nmem-local".to_string(),
            kind: MemoryProviderKind::HttpMemory,
            endpoint: format!("http://{addr}"),
            max_active_rules: Some(1),
            session_start_max_bytes: Some(2048),
            read_only: false,
            extra: BTreeMap::from([(
                "dialect".to_string(),
                serde_json::Value::String("nowledge_mem".to_string()),
            )]),
        };

        let provider = HttpMemoryProvider::from_config(
            &cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .unwrap();
        assert_eq!(provider.dialect(), HttpMemoryDialect::NowledgeMemStyle);
        assert!(provider.health().await.unwrap().healthy);

        let router = MemoryRouter::new(
            Some(Arc::new(provider)),
            Arc::new(SessionFrameProvider::default()),
            MemoryRouterConfig::default(),
        );

        let recalled = router
            .recall(&MemoryQuery {
                text: "always-on".to_string(),
                space_id: Some("default".to_string()),
                limit: 10,
                max_bytes: Some(4096),
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].id, "m1");

        let written = router.assert_learning(&valid_candidate()).await.unwrap();
        assert_eq!(
            written,
            MemoryWriteOutcome::Written {
                provider_id: "nmem-local".to_string(),
                record_id: "nmem-42".to_string(),
            }
        );
    }

    #[test]
    fn http_memory_provider_debug_redacts_bearer_secret() {
        let secret = ["tok", "_live_debug_", "leak_check_9981"].concat();
        let cfg = MemoryProviderConfig {
            id: "debug-redact-test".to_string(),
            kind: MemoryProviderKind::HttpMemory,
            endpoint: "https://mem.example.com/tenant-a".to_string(),
            max_active_rules: Some(4),
            session_start_max_bytes: Some(2048),
            read_only: true,
            extra: BTreeMap::from([(
                "auth_token".to_string(),
                serde_json::Value::String(secret.clone()),
            )]),
        };
        let provider = HttpMemoryProvider::from_config(
            &cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .unwrap();
        let dbg = format!("{provider:?}");
        assert!(!dbg.contains(&secret));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn http_memory_provider_rejects_ssrf_credentials_plaintext_remote_and_path_overrides() {
        let bad_endpoints = [
            "http://169.254.169.254",
            "https://169.254.169.254/latest",
            "https://metadata.google.internal",
            "https://metadata.google.internal.",
            "https://metadata.goog",
            "https://metadata.azure.internal",
            "https://metadata",
            "https://[::ffff:169.254.169.254]",
            "https://[fe80::1]",
            "https://[fd00:ec2::254]",
            "https://u:p@example.com",
            "http://mem.example.com",
            "file:///etc/passwd",
            "ftp://127.0.0.1:8080",
        ];
        for endpoint in bad_endpoints {
            let cfg = MemoryProviderConfig {
                id: "bad-url".to_string(),
                kind: MemoryProviderKind::HttpMemory,
                endpoint: endpoint.to_string(),
                max_active_rules: None,
                session_start_max_bytes: None,
                read_only: true,
                extra: BTreeMap::new(),
            };
            assert!(
                HttpMemoryProvider::from_config(
                    &cfg,
                    &VarlockProxyConfig::default(),
                    &SecretStore::default(),
                )
                .is_err(),
                "expected endpoint to be rejected: {endpoint}"
            );
        }

        let bad_paths = [
            "https://evil.example/p",
            "http://169.254.169.254/latest/meta-data",
            "//evil.example/p",
            "../etc",
            "/v1/../secret",
            "/recall?foo=bar",
            "/recall#frag",
            "/recall\\bad",
            "/recall\r\nX-Injected: 1",
            "",
        ];
        for bad_path in bad_paths {
            let cfg = MemoryProviderConfig {
                id: "bad-path".to_string(),
                kind: MemoryProviderKind::HttpMemory,
                endpoint: "https://mem.example.com/tenant-a".to_string(),
                max_active_rules: None,
                session_start_max_bytes: None,
                read_only: true,
                extra: BTreeMap::from([(
                    "recall_path".to_string(),
                    serde_json::Value::String(bad_path.to_string()),
                )]),
            };
            assert!(
                HttpMemoryProvider::from_config(
                    &cfg,
                    &VarlockProxyConfig::default(),
                    &SecretStore::default(),
                )
                .is_err(),
                "expected recall_path to be rejected: {bad_path:?}"
            );
        }

        for good_endpoint in [
            "https://mem.example.com/tenant-a",
            "http://localhost:8080/sub",
            "http://127.0.0.1:8080/sub",
            "http://[::1]:8080/sub",
        ] {
            let cfg = MemoryProviderConfig {
                id: "good-url".to_string(),
                kind: MemoryProviderKind::HttpMemory,
                endpoint: good_endpoint.to_string(),
                max_active_rules: None,
                session_start_max_bytes: None,
                read_only: true,
                extra: BTreeMap::new(),
            };
            assert!(
                HttpMemoryProvider::from_config(
                    &cfg,
                    &VarlockProxyConfig::default(),
                    &SecretStore::default(),
                )
                .is_ok(),
                "expected endpoint to be accepted: {good_endpoint}"
            );
        }
    }

    #[tokio::test]
    async fn http_memory_provider_preserves_subpath_blocks_redirects_bounds_body_and_enforces_first_record_budget(
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let redirect_hits = Arc::new(AtomicUsize::new(0));
        let redirect_hits_srv = redirect_hits.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let redirect_hits_conn = redirect_hits_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("GET /redirect-target")
                        || first_line.starts_with("POST /redirect-target")
                    {
                        redirect_hits_conn.fetch_add(1, Ordering::SeqCst);
                        let body = r#"{"ok":true}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("GET /tenant/v2/health") {
                        let body = r#"{"ok":true}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("POST /tenant/v2/recall") {
                        let now = Utc::now().to_rfc3339();
                        let huge_content = "x".repeat(2048);
                        let body = format!(
                            r#"{{"memories":[{{"id":"m-big","title":"Oversized Title Record","content":"{huge_content}","confidence":0.9,"tags":[],"created_at":"{now}"}}]}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("POST /tenant/v2/redirect-recall") {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://{addr}/redirect-target\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("POST /tenant/v2/oversized-recall") {
                        let header = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"memories\":\"";
                        let _ = sock.write_all(header.as_bytes()).await;
                        let chunk = vec![b'a'; 64 * 1024];
                        for _ in 0..70 {
                            if sock.write_all(&chunk).await.is_err() {
                                break;
                            }
                        }
                        let _ = sock.write_all(b"\"}").await;
                    } else {
                        let body = r#"{"error":"wrong path"}"#;
                        let resp = format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let cfg = MemoryProviderConfig {
            id: "subpath-test".to_string(),
            kind: MemoryProviderKind::HttpMemory,
            endpoint: format!("http://{addr}/tenant/v2"),
            max_active_rules: Some(5),
            session_start_max_bytes: Some(2048),
            read_only: true,
            extra: BTreeMap::new(),
        };
        let provider = HttpMemoryProvider::from_config(
            &cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .unwrap();
        assert!(provider.health().await.unwrap().healthy);

        let recalled = provider
            .recall(&MemoryQuery {
                text: "budget".to_string(),
                space_id: None,
                limit: 5,
                max_bytes: Some(64),
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert!(recalled[0].title.len() + recalled[0].content.len() <= 64);

        let tight = provider
            .recall(&MemoryQuery {
                text: "budget-tight".to_string(),
                space_id: None,
                limit: 5,
                max_bytes: Some(8),
            })
            .await
            .unwrap();
        assert_eq!(tight.len(), 1);
        assert!(tight[0].title.len() + tight[0].content.len() <= 8);
        assert!(tight[0].content.is_empty());

        let redirect_cfg = MemoryProviderConfig {
            extra: BTreeMap::from([(
                "recall_path".to_string(),
                serde_json::Value::String("/redirect-recall".to_string()),
            )]),
            ..cfg.clone()
        };
        let redirect_provider = HttpMemoryProvider::from_config(
            &redirect_cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .unwrap();
        let redirect_err = redirect_provider
            .recall(&MemoryQuery {
                text: "redirect".to_string(),
                space_id: None,
                limit: 5,
                max_bytes: Some(128),
            })
            .await;
        assert!(redirect_err.is_err());
        assert_eq!(redirect_hits.load(Ordering::SeqCst), 0);

        let oversized_cfg = MemoryProviderConfig {
            extra: BTreeMap::from([(
                "recall_path".to_string(),
                serde_json::Value::String("/oversized-recall".to_string()),
            )]),
            ..cfg
        };
        let oversized_provider = HttpMemoryProvider::from_config(
            &oversized_cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .unwrap();
        let oversized_err = oversized_provider
            .recall(&MemoryQuery {
                text: "oom".to_string(),
                space_id: None,
                limit: 5,
                max_bytes: Some(128),
            })
            .await
            .unwrap_err();
        assert!(matches!(oversized_err, CoreError::MemoryError(_)));
    }
}
