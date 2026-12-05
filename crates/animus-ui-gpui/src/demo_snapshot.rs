//! Deterministic, schema-faithful offline demo snapshot so all 6 flagship views
//! degrade gracefully when `animus-daemon` is offline (never blank/crash).

use std::collections::BTreeMap;

use animus_protocol::{
    AcpProviderCapabilities, AcpProviderKind, ActionButton, ActionStyle, AiMemoryFrame,
    ApprovalChallenge, ApprovalLane, AttentionFrameSlot, AttributionVerdict, CardBlock, CardSchema,
    CausalMemoryEdge, Channel, ContextMeter, DagNodeKind, DagNodeState, DagNodeView,
    DefectSeverity, DefectSource, DiffFileSummary, GenUiMode, HealthResponse, KpiItem, KpiTone,
    LearningEdge, LocusCapabilityMask, LocusRole, MemoryGraphResponse, MemorySlotKind,
    MeshAgentDescriptor, MeshAgentStatus, MeshHostSummary, MeshHostsResponse, MeshTransportKind,
    MitosisStage, MitosisStepRecord, MitosisUpgradeRun, NoemaLocusDescriptor,
    NoemaTopologyResponse, OpsStatusResponse, SelfCritiqueDefect, SelfImproveResponse, SelfPrRun,
    SelfPrStage, Severity, SkillIndexEntry, SovereigntyLease, ToolActivityStep, UiPreferences,
    UnitReworkTicket, VerificationLayerKind, VerificationLayerResult, ANIMUS_CIPHER_PROTOCOL,
    ANIMUS_VERSION, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
};
use chrono::{Duration, Utc};

use crate::client::{
    ApprovalRecordDto, ApprovalStatusDto, DaemonMetricsDto, SessionMessageDto, SessionRecordDto,
    WorkspaceChangesDto, WorkspaceFileChangeDto,
};
use crate::state::{
    DagWaveNode, LatencyPercentiles, SessionStreamView, VerifiedAuditRow, VisualAuditSummary,
    WorkspaceSnapshot,
};
use crate::text_util::{compute_audit_entry_hash, ChainVerifyState};

pub struct DemoSnapshot;

impl DemoSnapshot {
    pub fn build(channel: Channel) -> WorkspaceSnapshot {
        let now = Utc::now();
        let now_rfc = now.to_rfc3339();
        let field_root_id = "noema-field-9f4c2a1b8e7d6031".to_string();

        let memory_frame = build_demo_memory_frame(&now_rfc);
        let memory_graph = build_demo_memory_graph(now, &now_rfc);
        let field_topology =
            build_demo_field_topology(now, &now_rfc, &field_root_id, &memory_frame.prefix_hash);
        let (sessions, session_streams, mesh_hosts) = build_demo_acp_and_mesh(channel, now, &now_rfc);
        let (dag_nodes, self_improve, visual_audits) = build_demo_dag_and_self_pr(now, &now_rfc);
        let (approvals, workspace_changes, demo_cards) = build_demo_approvals_and_cards(channel, now);
        let audit_rows = build_demo_audit_rows(channel, now);

        let bind_addr = if channel == Channel::Dev {
            "127.0.0.1:17421".to_string()
        } else {
            "127.0.0.1:17420".to_string()
        };
        let uds_socket_path = if channel == Channel::Dev {
            "~/.animus-dev/run/animus-daemon.sock".to_string()
        } else {
            "~/.animus/run/animus-daemon.sock".to_string()
        };

        let metrics = DaemonMetricsDto {
            status: "ok".to_string(),
            version: ANIMUS_VERSION.to_string(),
            uptime_secs: 64_820,
            active_sessions: sessions.len(),
            active_tasks: 2,
            pending_approvals: approvals.len(),
            approval_waiters: 1,
            acp_pool_ready: 3,
            acp_active_bindings: 2,
            relay_connected: true,
            relay_epoch: 7,
            relay_reconnect_attempts: 0,
            ops_audit_entries: audit_rows.len(),
        };

        let health = HealthResponse {
            status: "ok".to_string(),
            channel,
            version: ANIMUS_VERSION.to_string(),
            harness_id: "harness-local-9f4c".to_string(),
            bind_addr: bind_addr.clone(),
            uds_socket_path: uds_socket_path.clone(),
            acp_pool_ready: 3,
            active_sessions: sessions.len(),
            active_tasks: 2,
            pending_approvals: approvals.len(),
            relay_connected: true,
            relay_epoch: 7,
            uptime_secs: 64_820,
        };

        let ops_status = OpsStatusResponse {
            channel,
            daemon_version: ANIMUS_VERSION.to_string(),
            harness_id: "harness-local-9f4c".to_string(),
            bind_addr,
            uds_socket_path,
            systemd_service: if channel == Channel::Dev {
                "animus-daemon-dev.service".to_string()
            } else {
                "animus-daemon.service".to_string()
            },
            launchd_plist: "wiki.veritas.animus.daemon.plist".to_string(),
            daemon_binary_name: "animus-daemon".to_string(),
            acp_pool_ready: 3,
            active_sessions: sessions.len(),
            active_tasks: 2,
            pending_approvals: approvals.len(),
            relay_connected: true,
            relay_epoch: 7,
            rollback_backups: vec!["v0.5.0-20261204".to_string()],
            uptime_secs: 64_820,
        };

        WorkspaceSnapshot {
            health,
            ops_status,
            metrics,
            preferences: UiPreferences::default(),
            field_topology,
            memory_frame,
            memory_graph,
            sessions,
            session_streams,
            mesh_hosts,
            dag_id: "dag-v06-build".to_string(),
            dag_nodes,
            self_improve,
            visual_audits,
            approvals,
            workspace_changes,
            demo_cards,
            audit_rows,
            latency: LatencyPercentiles {
                source_label: "Client Probe · N=64".to_string(),
                sample_count: 64,
                p50_ms: 4.2,
                p95_ms: 11.8,
                p99_ms: 19.4,
                last_traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
                    .to_string(),
            },
            local_auth_required: true,
            device_key_id: "ed25519:9f4c2a1b8e7d".to_string(),
            redaction_env_rules: animus_protocol::SCRUB_ENV_FORBIDDEN_SUBSTRINGS.len(),
            varlock_enabled: true,
            varlock_routes: 4,
        }
    }
}

fn build_demo_memory_frame(now_rfc: &str) -> AiMemoryFrame {
    let slots = vec![
        AttentionFrameSlot {
            slot_id: "slot-inv-01".to_string(),
            kind: MemorySlotKind::IdentityInvariant,
            priority: 100,
            utility_score: 1.0,
            byte_len: 164,
            stable_prefix: true,
            content: "Forbid unsafe Rust and unwrap/expect in production crates; keep dev/stable profiles strictly isolated.".to_string(),
            source_ref: Some("memory://edge/inv-channel-isolation".to_string()),
        },
        AttentionFrameSlot {
            slot_id: "slot-goal-01".to_string(),
            kind: MemorySlotKind::ActiveGoal,
            priority: 95,
            utility_score: 0.96,
            byte_len: 138,
            stable_prefix: true,
            content: "Ship crates/animus-ui-gpui 120fps native command workbench reusing animus-protocol SSOT contracts.".to_string(),
            source_ref: None,
        },
        AttentionFrameSlot {
            slot_id: "slot-rule-01".to_string(),
            kind: MemorySlotKind::CausalRule,
            priority: 82,
            utility_score: 0.89,
            byte_len: 186,
            stable_prefix: false,
            content: "Always bind SessionState as snake_case and DaemonApi DTOs as camelCase to prevent silent deserialization drift.".to_string(),
            source_ref: Some("memory://edge/edge-wire-casing".to_string()),
        },
        AttentionFrameSlot {
            slot_id: "slot-skill-01".to_string(),
            kind: MemorySlotKind::SkillPointer,
            priority: 74,
            utility_score: 0.84,
            byte_len: 112,
            stable_prefix: false,
            content: "skill:know-suxi-v2 -> 90/10 neutral order, Zero-Pill metadata, WCAG AA >= 4.5:1, Coyote Time undo.".to_string(),
            source_ref: Some("memory://skill/skill-know-suxi".to_string()),
        },
    ];
    let used_bytes: usize = slots.iter().map(|s| s.byte_len).sum();
    let mut frame = AiMemoryFrame {
        frame_id: "frm-20261204-0001".to_string(),
        compiled_at: now_rfc.to_string(),
        max_bytes: DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
        used_bytes,
        prefix_hash: String::new(),
        slots,
        evicted_count: 1,
    };
    frame.prefix_hash = frame.compute_stable_prefix_hash();
    frame
}

fn build_demo_memory_graph(
    now: chrono::DateTime<Utc>,
    now_rfc: &str,
) -> MemoryGraphResponse {
    let edges = vec![
        CausalMemoryEdge {
            edge_id: "inv-channel-isolation".to_string(),
            symptom: "Dev daemon wrote to ~/.animus stable profile".to_string(),
            root_cause: "Skipped ChannelSpec::resolve_isolated lexical traversal check".to_string(),
            invariant: "identity_invariant: always resolve profile via ChannelSpec::resolve_isolated".to_string(),
            verification: "cargo test -p animus-protocol channel_isolation".to_string(),
            blast_radius: "identity_invariant".to_string(),
            utility_score: 0.97,
            surprise_weight: 0.85,
            prevented_failures: 5,
            hit_count: 19,
            created_at: (now - Duration::days(12)).to_rfc3339(),
            last_used_at: now_rfc.to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: true,
        },
        CausalMemoryEdge {
            edge_id: "edge-wire-casing".to_string(),
            symptom: "Session list failed to parse active turns".to_string(),
            root_cause: "Applied camelCase rename_all to snake_case SessionState DTO".to_string(),
            invariant: "Keep SessionState/ApprovalRecord top-level snake_case".to_string(),
            verification: "cargo test -p animus-ui-gpui client::tests".to_string(),
            blast_radius: "crates/animus-ui-gpui".to_string(),
            utility_score: 0.86,
            surprise_weight: 0.62,
            prevented_failures: 2,
            hit_count: 8,
            created_at: (now - Duration::days(3)).to_rfc3339(),
            last_used_at: now_rfc.to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        },
        CausalMemoryEdge {
            edge_id: "edge-noisy-retry".to_string(),
            symptom: "Transient loopback timeout during local restart".to_string(),
            root_cause: "Unattributed background spike".to_string(),
            invariant: "Retry with bounded exponential backoff".to_string(),
            verification: "manual observation".to_string(),
            blast_radius: "transport".to_string(),
            utility_score: 0.21,
            surprise_weight: 0.12,
            prevented_failures: 0,
            hit_count: 1,
            created_at: (now - Duration::days(21)).to_rfc3339(),
            last_used_at: (now - Duration::days(18)).to_rfc3339(),
            attribution_verdict: AttributionVerdict::Confounded,
            promoted_to_federated: false,
        },
    ];

    let skills = vec![
        SkillIndexEntry {
            skill_id: "skill-know-suxi".to_string(),
            name: "know-suxi v2 Constitution".to_string(),
            l0_summary: "39 engineering hard standards + Braun/Linear UI/UX visual constitution.".to_string(),
            triggers: vec!["ui".into(), "architecture".into(), "audit".into()],
            l1_outline: Some("1. Explicit FSMs\n2. 90/10 neutral surfaces & Zero-Pill\n3. WCAG AA >= 4.5:1\n4. Coyote-Time undo".to_string()),
            l2_uri: Some("nmem://skills/know-suxi-v2".to_string()),
            tier_loaded: 2,
            usage_count: 42,
        },
        SkillIndexEntry {
            skill_id: "skill-mitosis-ops".to_string(),
            name: "Living Mitosis 7-Stage Hot Swap".to_string(),
            l0_summary: "Zero-downtime shadow promotion, NSRP checkpoint streaming, and fail-closed rollback.".to_string(),
            triggers: vec!["mitosis".into(), "hot-upgrade".into(), "noema".into()],
            l1_outline: Some("Prepare -> ShadowSpawn -> CheckpointStream -> Verify -> ActingPrime -> Upgrade -> DeltaReclaim".to_string()),
            l2_uri: Some("docs/architecture/LIVING_MITOSIS.md".to_string()),
            tier_loaded: 1,
            usage_count: 17,
        },
        SkillIndexEntry {
            skill_id: "skill-privacy-gate".to_string(),
            name: "Public/Private Boundary Scanner".to_string(),
            l0_summary: "Enforces zero PII, zero tokens, and zero internal paths before commit.".to_string(),
            triggers: vec!["privacy".into(), "security".into(), "pre-commit".into()],
            l1_outline: None,
            l2_uri: Some("scripts/privacy-scan.sh".to_string()),
            tier_loaded: 0,
            usage_count: 31,
        },
    ];

    let avg_utility =
        edges.iter().map(|e| e.utility_score).sum::<f64>() / (edges.len().max(1) as f64);
    MemoryGraphResponse {
        total_edges: edges.len(),
        federated_edges: edges.iter().filter(|e| e.promoted_to_federated).count(),
        avg_utility,
        edges,
        skills,
    }
}

fn build_demo_field_topology(
    now: chrono::DateTime<Utc>,
    now_rfc: &str,
    field_root_id: &str,
    prefix_hash: &str,
) -> NoemaTopologyResponse {
    let loci = vec![
        NoemaLocusDescriptor {
            locus_id: "locus-d0-prime01a".to_string(),
            field_root_id: field_root_id.to_string(),
            entity_name: "Animus".to_string(),
            host_id: "host-workstation-01".to_string(),
            parent_locus_id: None,
            lineage_depth: 0,
            role: LocusRole::Prime,
            fencing_epoch: 14,
            healthy: true,
            version: ANIMUS_VERSION.to_string(),
            capabilities: LocusCapabilityMask {
                can_spawn: true,
                can_promote_prime: true,
                can_read_memory: true,
                can_mutate_code: true,
                can_hot_upgrade: true,
            },
            bind_addr: Some("127.0.0.1:17420".to_string()),
            uds_path: Some("~/.animus/run/animus-daemon.sock".to_string()),
            pid: Some(18420),
            ed25519_public_key_b64: "MCowBQYDK2VwAyEAprimelocuskey0001".to_string(),
            x25519_public_key_b64: "MCowBQYDK2VuAyEAprimex25519key001".to_string(),
            cognitive_prefix_hash: prefix_hash.to_string(),
            ratchet_step: 48,
            active_sessions: 3,
            spawned_at: (now - Duration::hours(18)).to_rfc3339(),
            last_heartbeat_at: now_rfc.to_string(),
        },
        NoemaLocusDescriptor {
            locus_id: "locus-d1-shadow7c".to_string(),
            field_root_id: field_root_id.to_string(),
            entity_name: "Animus".to_string(),
            host_id: "host-workstation-01".to_string(),
            parent_locus_id: Some("locus-d0-prime01a".to_string()),
            lineage_depth: 1,
            role: LocusRole::Shadow,
            fencing_epoch: 14,
            healthy: true,
            version: ANIMUS_VERSION.to_string(),
            capabilities: LocusCapabilityMask {
                can_spawn: false,
                can_promote_prime: true,
                can_read_memory: true,
                can_mutate_code: false,
                can_hot_upgrade: true,
            },
            bind_addr: Some("127.0.0.1:17441".to_string()),
            uds_path: None,
            pid: Some(18512),
            ed25519_public_key_b64: "MCowBQYDK2VwAyEAshadowlocuskey002".to_string(),
            x25519_public_key_b64: "MCowBQYDK2VuAyEAshadowx25519key02".to_string(),
            cognitive_prefix_hash: prefix_hash.to_string(),
            ratchet_step: 48,
            active_sessions: 1,
            spawned_at: (now - Duration::hours(2)).to_rfc3339(),
            last_heartbeat_at: now_rfc.to_string(),
        },
        NoemaLocusDescriptor {
            locus_id: "locus-d1-fork9e2b".to_string(),
            field_root_id: field_root_id.to_string(),
            entity_name: "Animus".to_string(),
            host_id: "host-build-node-02".to_string(),
            parent_locus_id: Some("locus-d0-prime01a".to_string()),
            lineage_depth: 1,
            role: LocusRole::Fork,
            fencing_epoch: 14,
            healthy: true,
            version: ANIMUS_VERSION.to_string(),
            capabilities: LocusCapabilityMask {
                can_spawn: false,
                can_promote_prime: false,
                can_read_memory: true,
                can_mutate_code: true,
                can_hot_upgrade: false,
            },
            bind_addr: Some("127.0.0.1:17442".to_string()),
            uds_path: None,
            pid: Some(22910),
            ed25519_public_key_b64: "MCowBQYDK2VwAyEAforklocuskey00003".to_string(),
            x25519_public_key_b64: "MCowBQYDK2VuAyEAforkx25519key0003".to_string(),
            cognitive_prefix_hash: prefix_hash.to_string(),
            ratchet_step: 32,
            active_sessions: 2,
            spawned_at: (now - Duration::minutes(45)).to_rfc3339(),
            last_heartbeat_at: now_rfc.to_string(),
        },
        NoemaLocusDescriptor {
            locus_id: "locus-d2-standby4".to_string(),
            field_root_id: field_root_id.to_string(),
            entity_name: "Animus".to_string(),
            host_id: "host-edge-03".to_string(),
            parent_locus_id: Some("locus-d1-shadow7c".to_string()),
            lineage_depth: 2,
            role: LocusRole::Standby,
            fencing_epoch: 13,
            healthy: true,
            version: ANIMUS_VERSION.to_string(),
            capabilities: LocusCapabilityMask {
                can_spawn: false,
                can_promote_prime: true,
                can_read_memory: true,
                can_mutate_code: false,
                can_hot_upgrade: false,
            },
            bind_addr: None,
            uds_path: None,
            pid: None,
            ed25519_public_key_b64: "MCowBQYDK2VwAyEAstandbylocus00004".to_string(),
            x25519_public_key_b64: "MCowBQYDK2VuAyEAstandbyx255190004".to_string(),
            cognitive_prefix_hash: prefix_hash.to_string(),
            ratchet_step: 16,
            active_sessions: 0,
            spawned_at: (now - Duration::hours(6)).to_rfc3339(),
            last_heartbeat_at: (now - Duration::seconds(12)).to_rfc3339(),
        },
    ];

    let mitosis_run = MitosisUpgradeRun {
        run_id: "mitosis-20261204-e14".to_string(),
        field_root_id: field_root_id.to_string(),
        stage: MitosisStage::PrimaryReclaimed,
        primary_locus_id: "locus-d0-prime01a".to_string(),
        shadow_locus_id: Some("locus-d1-shadow7c".to_string()),
        active_sovereign_locus_id: "locus-d0-prime01a".to_string(),
        start_epoch: 12,
        current_epoch: 14,
        checkpoint_envelope_id: Some("env-ckpt-0014a".to_string()),
        delta_envelope_id: Some("env-delta-0014b".to_string()),
        dropped_requests: 0,
        handover_latency_ms: 11,
        rolled_back: false,
        steps: vec![
            MitosisStepRecord {
                stage: MitosisStage::Preparing,
                timestamp: now_rfc.to_string(),
                detail: "Locked Prime E12 & froze prefixHash".to_string(),
                fencing_epoch: 12,
                duration_ms: 4,
            },
            MitosisStepRecord {
                stage: MitosisStage::ShadowSpawning,
                timestamp: now_rfc.to_string(),
                detail: "Spawned shadow locus-d1-shadow7c".to_string(),
                fencing_epoch: 12,
                duration_ms: 19,
            },
            MitosisStepRecord {
                stage: MitosisStage::CheckpointStreaming,
                timestamp: now_rfc.to_string(),
                detail: "NSRP X25519+Ed25519 checkpoint sealed".to_string(),
                fencing_epoch: 12,
                duration_ms: 14,
            },
            MitosisStepRecord {
                stage: MitosisStage::ShadowVerifying,
                timestamp: now_rfc.to_string(),
                detail: "Shadow health & prefixHash parity OK".to_string(),
                fencing_epoch: 12,
                duration_ms: 8,
            },
            MitosisStepRecord {
                stage: MitosisStage::ShadowActingPrime,
                timestamp: now_rfc.to_string(),
                detail: "Shadow promoted to ActingPrime E13".to_string(),
                fencing_epoch: 13,
                duration_ms: 5,
            },
            MitosisStepRecord {
                stage: MitosisStage::PrimaryUpgrading,
                timestamp: now_rfc.to_string(),
                detail: "Hot-reloaded primary binary cleanly".to_string(),
                fencing_epoch: 13,
                duration_ms: 42,
            },
            MitosisStepRecord {
                stage: MitosisStage::PrimaryReclaimed,
                timestamp: now_rfc.to_string(),
                detail: "DH ratchet delta synced; Prime reclaimed E14 (0 dropped)".to_string(),
                fencing_epoch: 14,
                duration_ms: 11,
            },
        ],
        started_at: (now - Duration::minutes(8)).to_rfc3339(),
        updated_at: now_rfc.to_string(),
        summary: "Zero-downtime 7-stage mitosis completed (droppedRequests=0, handover=11ms)"
            .to_string(),
    };

    NoemaTopologyResponse {
        entity_name: "Animus".to_string(),
        field_root_id: field_root_id.to_string(),
        protocol: ANIMUS_CIPHER_PROTOCOL.to_string(),
        current_fencing_epoch: 14,
        prime_locus_id: "locus-d0-prime01a".to_string(),
        total_parallel_loci: loci.len(),
        max_lineage_depth: 2,
        loci,
        active_lease: Some(SovereigntyLease {
            lease_id: "lease-e14-a91c0b2e".to_string(),
            field_root_id: field_root_id.to_string(),
            holder_locus_id: "locus-d0-prime01a".to_string(),
            previous_prime_id: Some("locus-d1-shadow7c".to_string()),
            fencing_epoch: 14,
            issued_at: (now - Duration::minutes(8)).to_rfc3339(),
            expires_at: (now + Duration::hours(24)).to_rfc3339(),
            reason: "mitosis primary reclaim".to_string(),
            signature_b64: "sig-ed25519-lease-e14".to_string(),
        }),
        mitosis_runs: vec![mitosis_run],
    }
}

fn build_demo_acp_and_mesh(
    channel: Channel,
    now: chrono::DateTime<Utc>,
    now_rfc: &str,
) -> (
    Vec<SessionRecordDto>,
    BTreeMap<String, SessionStreamView>,
    MeshHostsResponse,
) {
    let sessions = vec![
        SessionRecordDto {
            session_id: "sess-agy-01".to_string(),
            acp_session_id: Some("acp-bind-991a".to_string()),
            title: Some("GPUI Visual Workbench v0.6".to_string()),
            provider: AcpProviderKind::Antigravity,
            channel,
            cwd: "/workspace/animus".to_string(),
            genui_mode: GenUiMode::StrictGenUi,
            turn: 18,
            ui_emitted: true,
            meter: ContextMeter {
                session_id: "sess-agy-01".to_string(),
                turn: 18,
                input_tokens: 720_000,
                output_tokens: 18_400,
                cache_read_tokens: 612_000,
                context_window_tokens: 1_000_000,
                rollover_recommended: false,
            },
            consecutive_low_cache_turns: 0,
            rolled_over_from: None,
            handoff_summary: None,
            messages: vec![
                SessionMessageDto {
                    turn: 17,
                    role: "user".to_string(),
                    text: "Verify all 6 views map 1:1 to /api/v1/* endpoints.".to_string(),
                    artifact_ref: None,
                    timestamp: now - Duration::minutes(4),
                },
                SessionMessageDto {
                    turn: 18,
                    role: "assistant".to_string(),
                    text: "Mapped Field/Mitosis, 4-Layer Memory, Multi-ACP, DAG/Self-PR, Diff Approvals, and Security/Ops directly onto animus-protocol DTOs with zero unwrap.".to_string(),
                    artifact_ref: None,
                    timestamp: now - Duration::minutes(1),
                },
            ],
            created_at: now - Duration::hours(1),
            updated_at: now,
        },
        SessionRecordDto {
            session_id: "sess-claude-02".to_string(),
            acp_session_id: Some("acp-bind-774c".to_string()),
            title: Some("Privacy & Clippy Hardening".to_string()),
            provider: AcpProviderKind::ClaudeCode,
            channel,
            cwd: "/workspace/animus".to_string(),
            genui_mode: GenUiMode::Compact,
            turn: 24,
            ui_emitted: false,
            meter: ContextMeter {
                session_id: "sess-claude-02".to_string(),
                turn: 24,
                input_tokens: 872_000,
                output_tokens: 31_200,
                cache_read_tokens: 240_000,
                context_window_tokens: 1_000_000,
                rollover_recommended: true,
            },
            consecutive_low_cache_turns: 3,
            rolled_over_from: Some("sess-claude-01".to_string()),
            handoff_summary: Some("Completed Round 1-2 audit; context rollover recommended.".to_string()),
            messages: vec![SessionMessageDto {
                turn: 24,
                role: "assistant".to_string(),
                text: "Context window reached 87.2% with 3 consecutive low-cache turns; trigger Rollover to preserve working frame.".to_string(),
                artifact_ref: None,
                timestamp: now - Duration::minutes(6),
            }],
            created_at: now - Duration::hours(2),
            updated_at: now - Duration::minutes(6),
        },
        SessionRecordDto {
            session_id: "sess-codex-03".to_string(),
            acp_session_id: None,
            title: Some("Contract Golden Vector Check".to_string()),
            provider: AcpProviderKind::Codex,
            channel,
            cwd: "/workspace/animus".to_string(),
            genui_mode: GenUiMode::Plain,
            turn: 5,
            ui_emitted: false,
            meter: ContextMeter {
                session_id: "sess-codex-03".to_string(),
                turn: 5,
                input_tokens: 118_000,
                output_tokens: 4_100,
                cache_read_tokens: 96_000,
                context_window_tokens: 1_000_000,
                rollover_recommended: false,
            },
            consecutive_low_cache_turns: 0,
            rolled_over_from: None,
            handoff_summary: None,
            messages: vec![],
            created_at: now - Duration::minutes(30),
            updated_at: now - Duration::minutes(12),
        },
    ];

    let mut session_streams = BTreeMap::new();
    session_streams.insert(
        "sess-agy-01".to_string(),
        SessionStreamView {
            thinking_phase: Some("Synthesizing GPUI layout hierarchy".to_string()),
            thinking_summary: Some("Verified 6-view contract parity in 1.4s".to_string()),
            thinking_text: "Checked animus-protocol re-exports, verified WCAG AA contrast >= 4.63:1 across 86 pairs, confirmed Coyote-Time undo window.".to_string(),
            thinking_collapsed: true,
            tool_steps: vec![
                ToolActivityStep {
                    step_id: "step-1".to_string(),
                    category: "read".to_string(),
                    title: "Read animus-protocol/src/noema.rs".to_string(),
                    target: Some("crates/animus-protocol/src/noema.rs".to_string()),
                    status: "completed".to_string(),
                    exit_code: Some(0),
                    diff_summary: None,
                    duration_ms: 18,
                },
                ToolActivityStep {
                    step_id: "step-2".to_string(),
                    category: "edit".to_string(),
                    title: "Implement theme.rs dual palette".to_string(),
                    target: Some("crates/animus-ui-gpui/src/theme.rs".to_string()),
                    status: "completed".to_string(),
                    exit_code: Some(0),
                    diff_summary: Some("+284 -0".to_string()),
                    duration_ms: 42,
                },
                ToolActivityStep {
                    step_id: "step-3".to_string(),
                    category: "test".to_string(),
                    title: "Run cargo test -p animus-ui-gpui".to_string(),
                    target: Some("crates/animus-ui-gpui".to_string()),
                    status: "completed".to_string(),
                    exit_code: Some(0),
                    diff_summary: None,
                    duration_ms: 610,
                },
            ],
            tools_collapsed: false,
        },
    );

    let default_caps = AcpProviderCapabilities {
        streaming: true,
        mcp_http: true,
        json_schema_output: true,
        interactive_steer: true,
        fork_session: true,
        forbid_custom_agent_flag: false,
    };
    let mesh_hosts = MeshHostsResponse {
        local_host_id: "host-workstation-01".to_string(),
        total_agents: 4,
        online_hosts: 2,
        hosts: vec![
            MeshHostSummary {
                host_id: "host-workstation-01".to_string(),
                hostname: "workstation-local".to_string(),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                channel,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::Local,
                endpoint_url: Some("http://127.0.0.1:17420".to_string()),
                last_seen_at: now_rfc.to_string(),
                active_session_count: 3,
                agents: vec![
                    MeshAgentDescriptor {
                        agent_id: "agy-local".to_string(),
                        host_id: "host-workstation-01".to_string(),
                        provider: AcpProviderKind::Antigravity,
                        display_name: "Antigravity".to_string(),
                        version: "1.4.2".to_string(),
                        available: true,
                        status: MeshAgentStatus::Ready,
                        active_sessions: 1,
                        capabilities: AcpProviderCapabilities {
                            forbid_custom_agent_flag: true,
                            ..default_caps
                        },
                        tags: vec!["primary".into(), "warm-pool".into()],
                    },
                    MeshAgentDescriptor {
                        agent_id: "claude-local".to_string(),
                        host_id: "host-workstation-01".to_string(),
                        provider: AcpProviderKind::ClaudeCode,
                        display_name: "Claude Code".to_string(),
                        version: "2.1.0".to_string(),
                        available: true,
                        status: MeshAgentStatus::Busy,
                        active_sessions: 1,
                        capabilities: default_caps,
                        tags: vec!["audit".into()],
                    },
                    MeshAgentDescriptor {
                        agent_id: "codex-local".to_string(),
                        host_id: "host-workstation-01".to_string(),
                        provider: AcpProviderKind::Codex,
                        display_name: "Codex".to_string(),
                        version: "0.9.1".to_string(),
                        available: true,
                        status: MeshAgentStatus::Ready,
                        active_sessions: 1,
                        capabilities: default_caps,
                        tags: vec!["contracts".into()],
                    },
                ],
            },
            MeshHostSummary {
                host_id: "host-build-node-02".to_string(),
                hostname: "build-node-02".to_string(),
                os: "linux".to_string(),
                arch: "aarch64".to_string(),
                channel,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::DirectA2a,
                endpoint_url: Some("https://mesh-node-02.internal".to_string()),
                last_seen_at: now_rfc.to_string(),
                active_session_count: 0,
                agents: vec![MeshAgentDescriptor {
                    agent_id: "pi-remote".to_string(),
                    host_id: "host-build-node-02".to_string(),
                    provider: AcpProviderKind::Pi,
                    display_name: "Pi Runner".to_string(),
                    version: "0.4.0".to_string(),
                    available: true,
                    status: MeshAgentStatus::Ready,
                    active_sessions: 0,
                    capabilities: default_caps,
                    tags: vec!["edge".into()],
                }],
            },
        ],
    };

    (sessions, session_streams, mesh_hosts)
}

fn build_demo_dag_and_self_pr(
    now: chrono::DateTime<Utc>,
    now_rfc: &str,
) -> (
    Vec<DagWaveNode>,
    SelfImproveResponse,
    BTreeMap<String, VisualAuditSummary>,
) {
    let dag_nodes = vec![
        DagWaveNode {
            wave: 0,
            node_id: "node-privacy".to_string(),
            label: "Privacy & Boundary Scan".to_string(),
            kind: DagNodeKind::Code,
            state: DagNodeState::Succeeded,
            lane: ApprovalLane::Open,
            dependencies: vec![],
            attempts: 1,
            rework_tickets: vec![],
            learning_edge: None,
        },
        DagWaveNode {
            wave: 1,
            node_id: "node-gpui-views".to_string(),
            label: "Build 6 GPUI Views".to_string(),
            kind: DagNodeKind::Agent,
            state: DagNodeState::Succeeded,
            lane: ApprovalLane::Guarded,
            dependencies: vec!["node-privacy".to_string()],
            attempts: 2,
            rework_tickets: vec![UnitReworkTicket {
                unit_id: "node-gpui-views".to_string(),
                failed_gate: "clippy::unwrap_used".to_string(),
                evidence: "Detected .unwrap() in diff_line parser".to_string(),
                fix_instruction: "Replace .unwrap() with safe Option/Result propagation"
                    .to_string(),
                round: 1,
            }],
            learning_edge: Some(LearningEdge {
                failure_pattern: "Direct unwrap in UI text parser".to_string(),
                root_cause: "Missing crate-level deny(clippy::unwrap_used)".to_string(),
                splitter_rule_update: "Enforce #![deny(clippy::unwrap_used)] in lib.rs".to_string(),
            }),
        },
        DagWaveNode {
            wave: 2,
            node_id: "node-shadow-replay".to_string(),
            label: "Shadow Replay Attribution".to_string(),
            kind: DagNodeKind::Code,
            state: DagNodeState::Running,
            lane: ApprovalLane::Guarded,
            dependencies: vec!["node-gpui-views".to_string()],
            attempts: 1,
            rework_tickets: vec![],
            learning_edge: None,
        },
    ];

    let self_pr_run = SelfPrRun {
        run_id: "spr-20261204-001".to_string(),
        created_at: (now - Duration::minutes(20)).to_rfc3339(),
        updated_at: now_rfc.to_string(),
        stage: SelfPrStage::AwaitingApproval,
        dry_run: false,
        provider: AcpProviderKind::Antigravity,
        defect: SelfCritiqueDefect {
            defect_id: "def-001".to_string(),
            source: DefectSource::ManualAudit,
            severity: DefectSeverity::P1,
            title: "Eliminate Rust<->Go DTO drift with native GPUI workbench".to_string(),
            description: "Reuse animus-protocol directly in crates/animus-ui-gpui".to_string(),
            file_hint: Some("crates/animus-ui-gpui/src/lib.rs".to_string()),
            line_hint: Some(1),
            evidence_hash: "e3b0c44298fc1c149afbf4c8996fb924".to_string(),
            definition_of_done: "cargo clippy & cargo test green with 0 unwrap".to_string(),
            recurrence_count: 1,
            score: 0.94,
        },
        worktree_branch: Some("feat/v0.6-gpui-visual-workbench".to_string()),
        diff_sha256: Some(
            "7a9f2d4b8c1e3056f8a2b1c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708".to_string(),
        ),
        attribution_verdict: AttributionVerdict::Attributed,
        verification_layers: vec![
            VerificationLayerResult {
                layer: VerificationLayerKind::PrivacyScan,
                passed: true,
                duration_ms: 140,
                summary: "0 PII / 0 secret / 0 private path violations".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::ArchCheck,
                passed: true,
                duration_ms: 210,
                summary: "All crates <= 750 LOC/file, forbid(unsafe_code) verified".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::UnitAndContractTests,
                passed: true,
                duration_ms: 1840,
                summary: "Workspace tests green, 0 vacuous truths".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::ShadowReplay,
                passed: true,
                duration_ms: 620,
                summary: "AttributionVerdict::Attributed (+14% cache stability)".to_string(),
            },
        ],
        pr_url: Some("https://github.com/veritaswiki/animus/pull/42".to_string()),
        pr_number: Some(42),
        kill_date: Some((now + Duration::days(7)).to_rfc3339()),
        revert_rate_before: 0.012,
        revert_rate_after: Some(0.008),
        approval_challenge_id: Some("apr-gpui-0001".to_string()),
        summary: "All 4 verification layers passed; awaiting Guarded HITL approval.".to_string(),
    };

    let mut visual_audits = BTreeMap::new();
    visual_audits.insert(
        "spr-20261204-001".to_string(),
        VisualAuditSummary {
            run_id: "spr-20261204-001".to_string(),
            reviewer_model: "gemini-4-neon".to_string(),
            reasoning_level: "xhigh".to_string(),
            viewports: vec!["1440x900".into(), "1024x768".into(), "390x844".into()],
            themes: vec!["dark".into(), "light".into()],
            locales: vec!["zh-CN".into(), "en".into()],
            p0_count: 0,
            p1_count: 0,
            p2_count: 1,
            iteration_round: 2,
            break_ui_checked: true,
            bundle_budget_passed: true,
            passed: true,
        },
    );

    let self_improve = SelfImproveResponse {
        diagnosed_defects: 1,
        dry_run: false,
        runs: vec![self_pr_run],
    };

    (dag_nodes, self_improve, visual_audits)
}

fn build_demo_approvals_and_cards(
    channel: Channel,
    now: chrono::DateTime<Utc>,
) -> (
    Vec<ApprovalRecordDto>,
    WorkspaceChangesDto,
    Vec<CardSchema>,
) {
    let approvals = vec![
        ApprovalRecordDto {
            challenge: ApprovalChallenge {
                approval_id: "apr-gpui-0001".to_string(),
                task_id: "task-self-pr-001".to_string(),
                lane: ApprovalLane::Guarded,
                channel,
                action: "evolution.apply_patch".to_string(),
                summary: "Promote crates/animus-ui-gpui workbench & register in Cargo.toml"
                    .to_string(),
                diff_sha256: "7a9f2d4b8c1e3056f8a2b1c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708"
                    .to_string(),
                diff_preview: Some(
                    concat!(
                        "diff --git a/Cargo.toml b/Cargo.toml\n",
                        "--- a/Cargo.toml\n",
                        "+++ b/Cargo.toml\n",
                        "@@ -7,3 +7,4 @@ members = [\n",
                        "     \"crates/animus-hook\",\n",
                        "     \"crates/animus-cli\",\n",
                        "+    \"crates/animus-ui-gpui\",\n",
                        " ]\n",
                        "diff --git a/crates/animus-ui-gpui/src/lib.rs b/crates/animus-ui-gpui/src/lib.rs\n",
                        "@@ -0,0 +1,4 @@\n",
                        "+#![forbid(unsafe_code)]\n",
                        "+#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]\n",
                        "+pub mod client;\n",
                        "+pub mod state;\n"
                    )
                    .to_string(),
                ),
                expires_at: now + Duration::minutes(10),
                nonce: "nonce-gpui-0001-b64url".to_string(),
            },
            status: ApprovalStatusDto::Pending,
            decided_by: None,
            decided_at: None,
            reason: None,
        },
        ApprovalRecordDto {
            challenge: ApprovalChallenge {
                approval_id: "apr-acp-0002".to_string(),
                task_id: "task-acp-perm-002".to_string(),
                lane: ApprovalLane::Guarded,
                channel,
                action: "acp.permission.run_command".to_string(),
                summary: "Run cargo test --workspace".to_string(),
                diff_sha256: "1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4d5e6f708192a3b4c5d6e7f8091"
                    .to_string(),
                diff_preview: Some(
                    "{\n  \"tool\": \"run_command\",\n  \"command\": \"cargo test --workspace\",\n  \"cwd\": \"/workspace/animus\"\n}"
                        .to_string(),
                ),
                expires_at: now + Duration::minutes(5),
                nonce: "nonce-acp-0002-b64url".to_string(),
            },
            status: ApprovalStatusDto::Pending,
            decided_by: None,
            decided_at: None,
            reason: None,
        },
    ];

    let workspace_changes = WorkspaceChangesDto {
        cwd: "/workspace/animus".to_string(),
        is_git_repo: true,
        branch: "feat/v0.6-gpui-visual-workbench".to_string(),
        files: vec![
            WorkspaceFileChangeDto {
                path: "Cargo.toml".to_string(),
                status: "M".to_string(),
                additions: 1,
                deletions: 0,
            },
            WorkspaceFileChangeDto {
                path: "crates/animus-ui-gpui/src/theme.rs".to_string(),
                status: "A".to_string(),
                additions: 290,
                deletions: 0,
            },
            WorkspaceFileChangeDto {
                path: "crates/animus-ui-gpui/src/state.rs".to_string(),
                status: "A".to_string(),
                additions: 410,
                deletions: 0,
            },
        ],
    };

    let demo_cards = vec![CardSchema {
        schema_version: "1.0".to_string(),
        title: Some("Tier 1 GenUI Card Preview (All 7 Blocks)".to_string()),
        subtitle: Some("Native GPUI renderer — zero WebView, zero XSS".to_string()),
        blocks: vec![
            CardBlock::Summary {
                headline: "Zero-Downtime Mitosis Ready".to_string(),
                body: "All 4 verification layers passed with 0 dropped requests.".to_string(),
                severity: Some(Severity::Success),
                badges: vec!["E14".into(), "SHA-384".into()],
            },
            CardBlock::KpiRow {
                items: vec![
                    KpiItem {
                        label: "Handover".to_string(),
                        value: "11 ms".to_string(),
                        delta: Some("-4 ms".to_string()),
                        tone: KpiTone::Positive,
                    },
                    KpiItem {
                        label: "Dropped".to_string(),
                        value: "0".to_string(),
                        delta: None,
                        tone: KpiTone::Positive,
                    },
                    KpiItem {
                        label: "KV Cache".to_string(),
                        value: "85.0%".to_string(),
                        delta: Some("+3.2%".to_string()),
                        tone: KpiTone::Positive,
                    },
                ],
            },
            CardBlock::CompareTable {
                columns: vec!["Layer".into(), "Status".into(), "Duration".into()],
                rows: vec![
                    vec!["PrivacyScan".into(), "PASS".into(), "140 ms".into()],
                    vec!["ArchCheck".into(), "PASS".into(), "210 ms".into()],
                    vec!["UnitTests".into(), "PASS".into(), "1840 ms".into()],
                ],
                highlight_column: Some(1),
                caption: Some("Self-PR Verification Matrix".to_string()),
            },
            CardBlock::DiffApproval {
                proposal_id: "apr-gpui-0001".to_string(),
                title: "Register animus-ui-gpui crate".to_string(),
                summary: "Adds native GPUI workbench member to workspace".to_string(),
                lane: ApprovalLane::Guarded,
                files: vec![DiffFileSummary {
                    path: "Cargo.toml".to_string(),
                    additions: 1,
                    deletions: 0,
                    preview: Some("+    \"crates/animus-ui-gpui\",".to_string()),
                }],
                approve_action_id: "approve:apr-gpui-0001".to_string(),
                reject_action_id: "reject:apr-gpui-0001".to_string(),
            },
            CardBlock::DagStatus {
                dag_id: "dag-v06-build".to_string(),
                nodes: vec![
                    DagNodeView {
                        node_id: "n1".to_string(),
                        label: "Privacy".to_string(),
                        kind: DagNodeKind::Code,
                        state: DagNodeState::Succeeded,
                        rework_round: 0,
                    },
                    DagNodeView {
                        node_id: "n2".to_string(),
                        label: "GPUI".to_string(),
                        kind: DagNodeKind::Agent,
                        state: DagNodeState::Succeeded,
                        rework_round: 1,
                    },
                ],
                active_rework_rounds: 1,
            },
            CardBlock::CodeBlock {
                language: Some("rust".to_string()),
                filename: Some("crates/animus-ui-gpui/src/lib.rs".to_string()),
                code: "#![forbid(unsafe_code)]\n#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]".to_string(),
                max_lines: Some(6),
            },
            CardBlock::ActionBar {
                actions: vec![
                    ActionButton {
                        id: "refresh".to_string(),
                        label: "Refresh Snapshot".to_string(),
                        style: ActionStyle::Primary,
                        payload: None,
                        confirm: false,
                    },
                    ActionButton {
                        id: "decay".to_string(),
                        label: "Run Decay".to_string(),
                        style: ActionStyle::Secondary,
                        payload: None,
                        confirm: true,
                    },
                ],
            },
        ],
    }];

    (approvals, workspace_changes, demo_cards)
}

fn build_demo_audit_rows(channel: Channel, now: chrono::DateTime<Utc>) -> Vec<VerifiedAuditRow> {
    let ts1 = (now - Duration::minutes(15)).to_rfc3339();
    let h1 = compute_audit_entry_hash("genesis", &ts1, "ops.status", "daemon healthy");
    let seed2 = format!("{ts1}|ops.status|daemon healthy");
    let ts2 = (now - Duration::minutes(8)).to_rfc3339();
    let h2 = compute_audit_entry_hash(
        &seed2,
        &ts2,
        "noema.mitosis",
        "reclaimed prime E14 (0 dropped)",
    );
    let seed3 = format!("{ts2}|noema.mitosis|reclaimed prime E14 (0 dropped)");
    let ts3 = (now - Duration::minutes(2)).to_rfc3339();
    let h3 = compute_audit_entry_hash(
        &seed3,
        &ts3,
        "acp.permission",
        "queued guarded approval apr-acp-0002",
    );

    vec![
        VerifiedAuditRow {
            seq: 1,
            timestamp: ts1,
            channel,
            op: "ops.status".to_string(),
            accepted: true,
            detail: "daemon healthy".to_string(),
            entry_hash_hex: h1,
            verify_state: ChainVerifyState::Genesis,
        },
        VerifiedAuditRow {
            seq: 2,
            timestamp: ts2,
            channel,
            op: "noema.mitosis".to_string(),
            accepted: true,
            detail: "reclaimed prime E14 (0 dropped)".to_string(),
            entry_hash_hex: h2,
            verify_state: ChainVerifyState::Verified,
        },
        VerifiedAuditRow {
            seq: 3,
            timestamp: ts3,
            channel,
            op: "acp.permission".to_string(),
            accepted: true,
            detail: "queued guarded approval apr-acp-0002".to_string(),
            entry_hash_hex: h3,
            verify_state: ChainVerifyState::Verified,
        },
    ]
}
