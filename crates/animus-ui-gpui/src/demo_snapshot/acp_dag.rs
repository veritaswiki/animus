//! Demo fixtures for View 3 (Multi-ACP & Mesh) and View 4 (DAG & Self-PR).

use std::collections::BTreeMap;

use animus_protocol::{
    AcpProviderCapabilities, AcpProviderKind, ApprovalLane, AttributionVerdict, Channel,
    ContextMeter, DagNodeKind, DagNodeState, DefectSeverity, DefectSource, GenUiMode, LearningEdge,
    MeshAgentDescriptor, MeshAgentStatus, MeshHostSummary, MeshHostsResponse, MeshTransportKind,
    SelfCritiqueDefect, SelfImproveResponse, SelfPrRun, SelfPrStage, ToolActivityStep,
    UnitReworkTicket, VerificationLayerKind, VerificationLayerResult, ANIMUS_VERSION,
};
use chrono::{DateTime, Duration, Utc};

use crate::client::{SessionMessageDto, SessionRecordDto};
use crate::state::{DagWaveNode, SessionStreamView, VisualAuditSummary};

pub fn build_demo_acp_and_mesh(
    channel: Channel,
    now: DateTime<Utc>,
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

pub fn build_demo_dag_and_self_pr(
    now: DateTime<Utc>,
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
                evidence: "Detected unwrap in diff_line parser".to_string(),
                fix_instruction: "Replace unwrap with safe Option/Result propagation".to_string(),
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
