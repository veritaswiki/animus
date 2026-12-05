//! End-to-end integration tests exercising all 8 `animus-core` modules together.

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

use animus_core::context::{
    perform_context_rollover, scan_trusted_skills, spill_and_truncate_output, ContextMeterTracker,
    DirectoryTrustGate, JournalAuthor, JournalEntry, JournalEntryKind, RolloverReason,
    TraceRequestRecord, WorkingContext,
};
use animus_core::dag::{
    BlastRadiusPolicy, BlastRadiusSpec, DagExecutionOptions, DagExecutor, DagNodeRunner,
    DagNodeSpec, GateCheckResult, HeterogeneousDag, LearningEdgeStore, NodeRunOutcome,
};
use animus_core::evolution::{
    EvolutionTraceSample, ImpossibleEntry, ImpossibleRegistry, ImpossibleStatus, ProposalDraft,
    ProposalStatus, ShadowReplayComparison, TraceOutcome,
};
use animus_core::gene_store::{AutoTriggerContext, GeneAsset, GeneCommitPolicy};
use animus_core::mcp_gateway::{
    McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse, ScriptMcpBackend,
    ScriptServerConfig, ScriptToolSpec,
};
#[cfg(unix)]
use animus_core::mcp_gateway::{McpUdsClient, McpUdsServer};
use animus_core::memory::{
    GatedMemoryRouter, MemoryProvider, MemoryQuery, MemoryRecord, MemoryWriteCandidate,
    MemoryWriteOutcome,
};
use animus_core::profile::{
    backup_config, init_profile, load_profile, resolve_channel_spec_with_env,
    rollback_latest_config, trusted_dirs_file_for, vault_file_for, verify_profile_permissions,
    write_private_file,
};
use animus_core::secret_proxy::{
    build_scrubbed_env, InterceptDecision, OutboundRequest, SecretStore, VarlockProxy,
};
use animus_core::{CoreError, CoreRuntime};
use animus_protocol::{
    ApprovalLane, AttributionVerdict, Channel, DagNodeKind, DagNodeState, GeneComponent,
    LearningEdge, UiArtifactKind, UiArtifactRef, UnitReworkTicket, VarlockProxyConfig,
    VarlockRoute,
};
use async_trait::async_trait;
use chrono::{Duration, Utc};
use tokio::sync::Mutex;

struct InMemoryProvider {
    id: String,
    read_only: bool,
    records: Mutex<Vec<MemoryRecord>>,
}

#[async_trait]
impl MemoryProvider for InMemoryProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn max_active_rules(&self) -> Option<usize> {
        Some(15)
    }

    async fn health(&self) -> Result<bool, CoreError> {
        Ok(true)
    }

    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        let guard = self.records.lock().await;
        Ok(guard
            .iter()
            .filter(|r| {
                r.title.contains(&query.text)
                    || r.content.contains(&query.text)
                    || query.text.is_empty()
            })
            .take(query.limit)
            .cloned()
            .collect())
    }

    async fn write_record(&self, record: &MemoryRecord) -> Result<String, CoreError> {
        let mut guard = self.records.lock().await;
        let id = format!("rec-{}", guard.len() + 1);
        let mut stored = record.clone();
        stored.id = id.clone();
        guard.push(stored);
        Ok(id)
    }
}

struct MockDagRunner;

#[async_trait]
impl DagNodeRunner for MockDagRunner {
    async fn run_code_node(
        &self,
        _node: &DagNodeSpec,
        _rework: Option<&UnitReworkTicket>,
    ) -> NodeRunOutcome {
        NodeRunOutcome::ok(serde_json::json!({"ok": true}))
    }

    async fn run_agent_node(
        &self,
        _node: &DagNodeSpec,
        rework: Option<&UnitReworkTicket>,
        learning_brief: &str,
    ) -> NodeRunOutcome {
        let round = rework.map(|r| r.round).unwrap_or(0);
        NodeRunOutcome::ok(serde_json::json!({
            "round": round,
            "saw_learning": !learning_brief.is_empty(),
        }))
    }

    async fn verify_gate(&self, node: &DagNodeSpec, outcome: &NodeRunOutcome) -> GateCheckResult {
        if node.id == "agent-step" && outcome.output["round"].as_u64().unwrap_or(0) == 0 {
            return GateCheckResult::Fail {
                failed_gate: "schema-lint".to_string(),
                evidence: "missing optional metadata field".to_string(),
                fix_instruction: "populate metadata and re-run schema-lint".to_string(),
            };
        }
        GateCheckResult::Pass
    }
}

#[tokio::test]
async fn end_to_end_core_engine_workflow() {
    // Keep Unix socket paths well below SUN_LEN (108 bytes) regardless of host TMPDIR.
    let tmp = tempfile::Builder::new()
        .prefix("ac")
        .tempdir_in("/tmp")
        .unwrap();
    let home = tmp.path().join("h");
    let workspace = tmp.path().join("w");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&workspace).unwrap();

    // 1. Out-of-repo dual-channel profile initialization + permissions + rollback.
    let spec = resolve_channel_spec_with_env(&home, Some(Channel::Dev), None, None, None, None)
        .expect("resolve dev spec");
    init_profile(&spec, false).expect("init dev profile");
    let perm_checks = verify_profile_permissions(&spec);
    assert!(
        !perm_checks.is_empty(),
        "verify_profile_permissions must check at least one path (vacuous truth guard)"
    );
    assert!(perm_checks.iter().all(|a| a.ok));

    let loaded = load_profile(&spec).unwrap();
    let runtime = CoreRuntime::bootstrap(Channel::Dev, &home, loaded.config.clone()).unwrap();
    let backup = backup_config(&spec, "pre-test").unwrap();
    assert!(backup.exists());

    // 2. Harness² CAS GeneStore: seed -> hot compile <= 3KB -> one-in-one-out -> rollback.
    let gene_store = runtime.open_gene_store().unwrap();
    let policy = GeneCommitPolicy::default();
    let seed = vec![
        GeneAsset::text(
            "c1/contract.md",
            GeneComponent::C1,
            "Always emit GenUI via animus_render_ui.",
        ),
        GeneAsset::text(
            "c6/dag/SKILL.md",
            GeneComponent::C6,
            "# DAG Playbook\nPrefer CodeNode over AgentNode.",
        )
        .with_autotriggers(vec!["dag".to_string()])
        .with_description("Heterogeneous DAG engineering playbook"),
        GeneAsset::text(
            "c8/stop.toml",
            GeneComponent::C8,
            "enforce_stop_genui = true\n",
        )
        .with_autotriggers(vec!["tag:genui".to_string()]),
    ];
    let m1 = gene_store
        .commit_tree(seed.clone(), "seed", &policy)
        .unwrap();
    let compiled = gene_store
        .compile_always_on(
            &m1.tree_hash,
            &AutoTriggerContext {
                prompt: "Design a heterogeneous DAG".to_string(),
                active_files: Vec::new(),
                tags: vec!["genui".to_string()],
            },
            3072,
        )
        .unwrap();
    assert!(compiled.always_on_bytes <= 3072);
    assert_eq!(compiled.matched_skills.len(), 1);
    assert_eq!(compiled.active_deterministic_assets, vec!["c8/stop.toml"]);

    // Commit v2 replacing c1 (preserving one-in-one-out), then atomically roll back to v1.
    let mut v2 = seed;
    v2[0] = GeneAsset::text(
        "c1/contract.md",
        GeneComponent::C1,
        "Emit GenUI via animus_render_ui; never duplicate card prose.",
    );
    let m2 = gene_store.commit_tree(v2, "tighten c1", &policy).unwrap();
    assert_ne!(m1.tree_hash, m2.tree_hash);
    let rb = gene_store.rollback(None).unwrap();
    assert_eq!(rb.restored_hash, m1.tree_hash);

    // 3. Dual-speed evolution: trace -> attributed proposal -> approve -> telemetry -> prune -> IMPOSSIBLE.md.
    let evo = runtime.open_evolution_engine().unwrap();
    evo.record_trace(&EvolutionTraceSample {
        sample_id: "s-1".to_string(),
        session_id: "sess-e2e".to_string(),
        timestamp: Utc::now(),
        task_summary: "End-to-end integration test".to_string(),
        outcome: TraceOutcome::Succeeded,
        rework_rounds: 1,
        failed_gates: vec!["schema-lint".to_string()],
        user_feedback: None,
        cas_tree_hash: m1.tree_hash.clone(),
        cost_tokens: 9000,
    })
    .unwrap();
    let prop = evo
        .propose_change(ProposalDraft {
            component: GeneComponent::C7,
            title: "Add deterministic schema linter".to_string(),
            rationale: "Eliminates round-1 schema rework".to_string(),
            target_path: "c7/schema_lint.sh".to_string(),
            unified_diff: "+cargo test --no-run".to_string(),
            quantified_goal: "0 schema rework tickets".to_string(),
            parent_cas_hash: m1.tree_hash.clone(),
            candidate_cas_hash: Some(m2.tree_hash.clone()),
            replay: ShadowReplayComparison {
                baseline_pass_rate: 0.75,
                candidate_pass_rate: 0.96,
                sample_count: 16,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            requested_lane: None,
            kill_date_days: Some(14),
        })
        .unwrap();
    assert_eq!(prop.proposal.lane, ApprovalLane::Guarded);
    let approved = evo
        .approve_proposal(
            &prop.proposal.proposal_id,
            Some(&prop.diff_sha256),
            "reviewer",
            None,
        )
        .unwrap();
    assert_eq!(approved.status, ProposalStatus::Approved);

    let mut imp = ImpossibleRegistry::load(evo.impossible_file_path()).unwrap();
    imp.upsert(ImpossibleEntry {
        id: "IMP-E2E".to_string(),
        title: "One-shot DAG decomposition".to_string(),
        model_baseline: "baseline-1".to_string(),
        failure_symptom: "Drops gate spec".to_string(),
        crutch_asset_path: Some("c7/dag_linter.sh".to_string()),
        status: ImpossibleStatus::StillImpossible,
        last_checked_at: Utc::now(),
    })
    .unwrap();
    imp.mark_solvable("IMP-E2E", "frontier-2").unwrap();
    assert_eq!(imp.crutch_removal_candidates().len(), 1);

    let prune_report = evo
        .polish_and_prune(Utc::now() + Duration::days(20))
        .unwrap();
    assert!(prune_report.pruned_ids.contains(&prop.proposal.proposal_id));

    // 4. FreeHand four-track context engine.
    let trace_store = runtime.open_trace_store(Some(&workspace)).unwrap();
    let blob_hash = trace_store
        .put_blob("sess-e2e", "text/plain", "prompt body")
        .unwrap();
    let mut tracker = ContextMeterTracker::new("sess-e2e", 1_000_000, Some(500_000));
    let meter = tracker.record_turn(510_000, 2_000, 400_000);
    assert!(meter.rollover_recommended);
    trace_store
        .append_request(
            "sess-e2e",
            &TraceRequestRecord {
                seq: 1,
                turn: 1,
                kind: "turn".to_string(),
                prompt_blob_sha256: Some(blob_hash),
                response_blob_sha256: None,
                ui_artifacts: vec![UiArtifactRef {
                    ui_artifact_id: "ui-e2e".to_string(),
                    summary: "E2E status card".to_string(),
                    kind: Some(UiArtifactKind::CardSchema),
                    content_sha256: None,
                }],
                meter: Some(meter.clone()),
                timestamp: Utc::now(),
            },
        )
        .unwrap();
    let journal = trace_store.journal_for("sess-e2e").unwrap();
    journal
        .append(&JournalEntry {
            entry_id: "jr-human-1".to_string(),
            session_id: "sess-e2e".to_string(),
            turn: 1,
            author: JournalAuthor::Human,
            kind: JournalEntryKind::Message,
            summary: "Ship animus-core".to_string(),
            artifact_refs: Vec::new(),
            timestamp: Utc::now(),
        })
        .unwrap();
    let handoff = perform_context_rollover(
        &workspace,
        &journal,
        WorkingContext {
            session_id: "sess-e2e".to_string(),
            goal: "Complete integration tests".to_string(),
            verified_facts: vec!["CAS verified".to_string()],
            active_decisions: Vec::new(),
            open_questions: Vec::new(),
            next_steps: vec!["Run clippy".to_string()],
            active_artifacts: Vec::new(),
            updated_at: Utc::now(),
        },
        "sess-e2e-2",
        RolloverReason::FallbackTokenThreshold,
        meter,
    )
    .unwrap();
    assert!(handoff.working_context_path.exists());
    assert_eq!(journal.read_all().unwrap().len(), 2);

    // Trust gate + progressive skills + spill-to-disk truncate_middle.
    let skill_dir = workspace.join("skills/e2e");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: e2e-skill\ndescription: Integration skill\n---\n\n## Details\nBody text.\n",
    )
    .unwrap();
    let mut trust = DirectoryTrustGate::load(trusted_dirs_file_for(&spec)).unwrap();
    assert!(scan_trusted_skills(workspace.join("skills"), &trust).is_err());
    trust.trust(&workspace).unwrap();
    assert_eq!(
        scan_trusted_skills(workspace.join("skills"), &trust)
            .unwrap()
            .len(),
        1
    );
    let spilled = spill_and_truncate_output(&workspace, 1, 1, &"a".repeat(500), 60).unwrap();
    assert!(spilled.truncated);
    assert!(spilled.artifact_path.exists());

    // 5. Heterogeneous DAG + single-unit rework + LearningEdge extraction & persistence.
    let dag = HeterogeneousDag {
        dag_id: "dag-e2e".to_string(),
        nodes: vec![
            DagNodeSpec {
                id: "code-step".to_string(),
                label: "Code Step".to_string(),
                kind: DagNodeKind::Code,
                dependencies: Vec::new(),
                blast_radius: BlastRadiusSpec::default(),
                gate_name: "code-gate".to_string(),
                payload: serde_json::Value::Null,
            },
            DagNodeSpec {
                id: "agent-step".to_string(),
                label: "Agent Step".to_string(),
                kind: DagNodeKind::Agent,
                dependencies: vec!["code-step".to_string()],
                blast_radius: BlastRadiusSpec::default(),
                gate_name: "schema-lint".to_string(),
                payload: serde_json::Value::Null,
            },
        ],
    };
    let dag_report = DagExecutor::execute(
        &dag,
        &MockDagRunner,
        &DagExecutionOptions {
            policy: BlastRadiusPolicy::default(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        dag_report.node_records["code-step"].state,
        DagNodeState::Succeeded
    );
    assert_eq!(dag_report.node_records["code-step"].attempts, 1);
    assert_eq!(dag_report.node_records["agent-step"].attempts, 2);
    assert_eq!(dag_report.learning_edges.len(), 1);

    let edge_store = LearningEdgeStore::new(tmp.path().join("learning_edges.jsonl"));
    edge_store.append(&dag_report.learning_edges[0]).unwrap();
    assert!(edge_store
        .build_splitter_brief(5)
        .unwrap()
        .contains("schema-lint"));

    // 6. Varlock secret proxy + SCRUB_ENV.
    write_private_file(
        &vault_file_for(&spec),
        "api_tok = \"fixture-token-990011\"\n",
    )
    .unwrap();
    let secret_store = SecretStore::from_vault_file(vault_file_for(&spec), false).unwrap();
    let proxy = VarlockProxy::new(
        VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "api_tok".to_string(),
                domain: "api.example.com".to_string(),
                path_prefix: "/v1/".to_string(),
                methods: vec!["POST".to_string()],
            }],
        },
        secret_store,
    )
    .unwrap();
    let decision = proxy
        .intercept_request(&OutboundRequest {
            method: "POST".to_string(),
            url: "https://api.example.com/v1/items".to_string(),
            headers: BTreeMap::from([("X-Api-Key".to_string(), "@secret:api_tok".to_string())]),
            body: None,
            hitl_approval_token: None,
        })
        .unwrap();
    assert!(matches!(decision, InterceptDecision::Forward(_)));
    let clean_env = build_scrubbed_env(
        vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("SECRET_SHOULD_VANISH".to_string(), "nope".to_string()),
        ],
        &[],
    );
    assert!(!clean_env.contains_key("SECRET_SHOULD_VANISH"));

    // 7. Data-Plane 0600 UDS MCP Gateway.
    #[cfg(unix)]
    {
        let registry = Arc::new(McpGatewayRegistry::new(
            64,
            600,
            tmp.path().join("mcp-artifacts"),
        ));
        registry
            .register(Arc::new(ScriptMcpBackend::new(ScriptServerConfig {
                name: "local-evolved".to_string(),
                description: "E2E script server".to_string(),
                tools: vec![ScriptToolSpec {
                    name: "emit_big".to_string(),
                    description: "Emits large output".to_string(),
                    command: "/bin/sh".to_string(),
                    args: vec![
                        "-c".to_string(),
                        "printf 'START-'; seq 1 50 | tr '\\n' ','; printf -- '-END'".to_string(),
                    ],
                    input_schema: serde_json::json!({"type": "object"}),
                    timeout_secs: 5,
                }],
            })))
            .await;
        let server = McpUdsServer::bind(&spec.mcp_uds_socket_path, registry).unwrap();
        let (tx, rx) = tokio::sync::watch::channel(false);
        let srv_handle = tokio::spawn(async move { server.serve_until(rx).await });

        let client = McpUdsClient::new(&spec.mcp_uds_socket_path);
        let resp = client
            .request(&McpGatewayRequest::CallTool {
                server: "local-evolved".to_string(),
                tool: "emit_big".to_string(),
                arguments: serde_json::json!({}),
                turn: 2,
                call_idx: 3,
                workspace_dir: Some(workspace.clone()),
            })
            .await
            .unwrap();
        match resp {
            McpGatewayResponse::ToolResult {
                ok,
                truncated,
                artifact_path,
                ..
            } => {
                assert!(ok);
                assert!(truncated);
                assert!(artifact_path.unwrap().exists());
            }
            other => panic!("unexpected MCP response: {other:?}"),
        }
        let _ = tx.send(true);
        srv_handle.await.unwrap().unwrap();
    }

    // 8. Gated MemoryProvider writeback (NO_ENTRY blocked; Attributed + LearningEdge succeeds).
    let mem_provider = Arc::new(InMemoryProvider {
        id: "in-mem".to_string(),
        read_only: false,
        records: Mutex::new(Vec::new()),
    });
    let router = GatedMemoryRouter::new(vec![mem_provider]);
    let blocked = router
        .write_gated(&MemoryWriteCandidate {
            title: "Noisy".to_string(),
            cue: "lint".to_string(),
            lesson: "fix".to_string(),
            evidence: "ev".to_string(),
            confidence: 0.5,
            cas_hash: None,
            verdict: animus_protocol::AttributionVerdict::NoEntry,
            learning_edge: None,
            space_id: None,
            tags: Vec::new(),
        })
        .await
        .unwrap();
    assert!(matches!(blocked[0], MemoryWriteOutcome::Blocked { .. }));

    let accepted = router
        .write_gated(&MemoryWriteCandidate {
            title: "Schema lint discipline".to_string(),
            cue: "schema-lint failure".to_string(),
            lesson: "Validate schema before emitting".to_string(),
            evidence: "Reduced rework from 2 rounds to 0".to_string(),
            confidence: 0.94,
            cas_hash: Some(m1.tree_hash),
            verdict: AttributionVerdict::Attributed,
            learning_edge: Some(LearningEdge {
                failure_pattern: dag_report.learning_edges[0].failure_pattern.clone(),
                root_cause: dag_report.learning_edges[0].root_cause.clone(),
                splitter_rule_update: dag_report.learning_edges[0].splitter_rule_update.clone(),
            }),
            space_id: Some("default".to_string()),
            tags: vec!["dag".to_string()],
        })
        .await
        .unwrap();
    assert!(matches!(accepted[0], MemoryWriteOutcome::Written { .. }));
    assert_eq!(
        router
            .recall_budgeted(&MemoryQuery {
                text: "Schema lint".to_string(),
                space_id: None,
                limit: 5,
                max_bytes: None,
            })
            .await
            .unwrap()
            .len(),
        1
    );

    // Roll back config.toml cleanly.
    let restored_cfg = rollback_latest_config(&spec).unwrap();
    assert_eq!(restored_cfg, backup);
}

#[tokio::test]
async fn v02_core_runtime_ai_memory_fabric_and_self_improve_loop() {
    use animus_core::self_improve::{
        MockGateRunner, MockPatchExecutor, MockPrPublisher, SelfCritiqueInput,
        SelfImproveOrchestrator,
    };
    use animus_protocol::{
        AcpProviderKind, CausalMemoryEdge, MemoryDecayRequest, SelfImproveRequest, SelfPrStage,
        SkillIndexEntry, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
    };

    let tmp = tempfile::Builder::new()
        .prefix("av2")
        .tempdir_in("/tmp")
        .unwrap();
    let home = tmp.path().join("h");
    fs::create_dir_all(&home).unwrap();

    let spec = resolve_channel_spec_with_env(&home, Some(Channel::Dev), None, None, None, None)
        .expect("dev spec");
    init_profile(&spec, false).expect("init dev profile");
    let loaded = load_profile(&spec).unwrap();
    let runtime = CoreRuntime::from_parts(loaded.spec, loaded.config).unwrap();

    // 1. Layer 2 Causal Graph: record + merge boost + protected invariant + stale + confounded.
    let old_ts = (Utc::now() - Duration::days(50)).to_rfc3339();
    let now_ts = Utc::now().to_rfc3339();
    let e_keep = runtime
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-kv-prefix".to_string(),
            symptom: "kv cache prefix invalidated mid-session".to_string(),
            root_cause: "dynamic goal inserted ahead of identity invariant".to_string(),
            invariant: "Sort all stable_prefix slots before dynamic slots".to_string(),
            verification: "AiMemoryFrame::validate_budget()".to_string(),
            blast_radius: "crates/animus-core/src/ai_memory.rs".to_string(),
            utility_score: 0.80,
            surprise_weight: 0.85,
            prevented_failures: 2,
            hit_count: 3,
            created_at: old_ts.clone(),
            last_used_at: old_ts.clone(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();
    assert!(e_keep.utility_score >= 0.85);

    runtime
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-old-low".to_string(),
            symptom: "transient lint noise".to_string(),
            root_cause: "temporary flake".to_string(),
            invariant: "retry once".to_string(),
            verification: "cargo check".to_string(),
            blast_radius: "scripts".to_string(),
            utility_score: 0.30,
            surprise_weight: 0.1,
            prevented_failures: 0,
            hit_count: 1,
            created_at: old_ts.clone(),
            last_used_at: old_ts,
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();

    runtime
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-confounded".to_string(),
            symptom: "network blip during build".to_string(),
            root_cause: "external proxy reset".to_string(),
            invariant: "ignore external confound".to_string(),
            verification: "none".to_string(),
            blast_radius: "network".to_string(),
            utility_score: 0.90,
            surprise_weight: 0.2,
            prevented_failures: 0,
            hit_count: 1,
            created_at: now_ts.clone(),
            last_used_at: now_ts,
            attribution_verdict: AttributionVerdict::Confounded,
            promoted_to_federated: false,
        })
        .unwrap();

    // 2. Layer 3 Progressive Skill Index: L0 -> L1 trigger elevation.
    runtime
        .upsert_skill_index(SkillIndexEntry {
            skill_id: "skill-kv-cache".to_string(),
            name: "kv-cache-guard".to_string(),
            l0_summary: "Audit KV-cache prefix stability across attention frames".to_string(),
            triggers: vec!["kv".to_string(), "prefix".to_string()],
            l1_outline: Some("1. Check stable_prefix order 2. Verify SHA-256 hash".to_string()),
            l2_uri: Some("https://example.com/skills/kv-cache-guard.md".to_string()),
            tier_loaded: 0,
            usage_count: 0,
        })
        .unwrap();

    // 3. Layer 1 Hot Working Attention Frame: <= 3072B and deterministic prefix_hash.
    let frame_a = runtime
        .compile_ai_memory_frame(
            Some(DEFAULT_AI_MEMORY_FRAME_MAX_BYTES),
            Some("Stabilize v0.2 memory fabric"),
            Some("kv prefix"),
        )
        .unwrap();
    assert!(frame_a.validate_budget());
    assert!(frame_a.used_bytes <= DEFAULT_AI_MEMORY_FRAME_MAX_BYTES);

    let frame_b = runtime
        .compile_ai_memory_frame(
            Some(DEFAULT_AI_MEMORY_FRAME_MAX_BYTES),
            Some("Stabilize v0.2 memory fabric"),
            Some("different dynamic hint"),
        )
        .unwrap();
    assert!(frame_b.validate_budget());
    assert_eq!(frame_a.prefix_hash, frame_b.prefix_hash);

    // Hybrid recall skips confounded edges; L1 skill match increments usage_count.
    let recalled = runtime.recall_causal_edges("kv prefix", 5).unwrap();
    assert_eq!(recalled.len(), 1);
    assert_eq!(recalled[0].edge_id, "edge-kv-prefix");
    let matched_skills = runtime.match_skills_l1("prefix audit", 5).unwrap();
    assert_eq!(matched_skills.len(), 1);
    assert_eq!(matched_skills[0].tier_loaded, 1);

    // Decay dry-run vs real prune.
    let dry = runtime
        .decay_ai_memory(&MemoryDecayRequest {
            half_life_days: 14.0,
            prune_threshold: 0.15,
            dry_run: true,
        })
        .unwrap();
    assert_eq!(dry.preserved_invariants, 1);
    assert_eq!(dry.pruned_edges, 2);
    assert_eq!(runtime.list_causal_edges().unwrap().len(), 3);

    let applied = runtime
        .decay_ai_memory(&MemoryDecayRequest {
            half_life_days: 14.0,
            prune_threshold: 0.15,
            dry_run: false,
        })
        .unwrap();
    assert_eq!(applied.pruned_edges, 2);
    assert_eq!(runtime.list_causal_edges().unwrap().len(), 1);

    // 4. Layer 4 Federated promotion marks attributed edge cleanly.
    let promoted = runtime
        .promote_causal_edge_to_federated("edge-kv-prefix", Some("ops-infra".to_string()))
        .unwrap();
    assert_eq!(promoted.edge_id, "edge-kv-prefix");
    assert!(runtime.list_causal_edges().unwrap()[0].promoted_to_federated);

    // 5. Autonomous self-critique + self-improve orchestrator + watchdog auto-revert.
    let transcript = tmp.path().join("t.jsonl");
    fs::write(
        &transcript,
        r#"{"type":"error","ok":false,"error":"panic in crates/animus-core/src/ai_memory.rs:99"}"#,
    )
    .unwrap();
    let scan_input = SelfCritiqueInput {
        workspace_root: None,
        transcript_paths: vec![transcript],
        arch_check_output: None,
        manual_defects: Vec::new(),
        ui_visual_audit: None,
    };
    let defects = runtime.scan_self_critique_defects(&scan_input).unwrap();
    assert_eq!(defects.len(), 1);

    // Dry-run via CoreRuntime directly.
    let dry_si = runtime
        .run_self_improve(&SelfImproveRequest::default(), &scan_input)
        .await
        .unwrap();
    assert_eq!(dry_si.runs.len(), 1);
    assert_eq!(dry_si.runs[0].stage, SelfPrStage::DryRunComplete);

    // Live run with pluggable mocks -> PR opened -> watchdog triggers AutoReverted.
    let evo_dir = animus_core::profile::evolution_dir_for(&runtime.spec);
    let orch = SelfImproveOrchestrator::with_components(
        &evo_dir,
        runtime.config.evolution.clone(),
        Arc::new(MockPatchExecutor::with_diff(
            "--- a/crates/animus-core/src/ai_memory.rs\n+++ b/crates/animus-core/src/ai_memory.rs\n@@ -1 +1 @@\n-old\n+new\n",
        )),
        Arc::new(MockGateRunner::all_pass()),
        Arc::new(MockPrPublisher::default()),
    );
    let live = orch
        .execute(
            &SelfImproveRequest {
                dry_run: false,
                auto_open_pr: true,
                provider: AcpProviderKind::Antigravity,
                max_defects: 1,
                target_defect_id: None,
            },
            &scan_input,
        )
        .await
        .unwrap();
    assert_eq!(live.runs.len(), 1);
    let run_id = live.runs[0].run_id.clone();
    assert!(live.runs[0].all_gates_passed());
    assert!(live.runs[0].pr_url.is_some());

    let wd = runtime
        .evaluate_self_improve_watchdog(&run_id, 0.30, Some(0.05))
        .unwrap();
    assert!(wd.auto_reverted);
    assert_eq!(wd.run.stage, SelfPrStage::AutoReverted);
    assert!(runtime.list_self_improve_runs().unwrap().len() >= 2);
}
