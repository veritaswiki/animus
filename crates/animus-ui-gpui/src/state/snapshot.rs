//! View projection records and unified `WorkspaceSnapshot` populated from live daemon endpoints.

use std::collections::BTreeMap;

use animus_protocol::{
    AiMemoryFrame, ApprovalLane, CardSchema, Channel, DagNodeKind, DagNodeState, HealthResponse,
    LearningEdge, MemoryGraphResponse, MeshHostsResponse, NoemaTopologyResponse, OpsStatusResponse,
    SelfImproveResponse, ToolActivityStep, UiPreferences, UnitReworkTicket,
};

use crate::client::{
    ApprovalRecordDto, DaemonMetricsDto, SessionRecordDto, WorkspaceChangesDto,
};
use crate::text_util::ChainVerifyState;

/// Verified SHA-384 tamper-evident audit row for View 6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAuditRow {
    pub seq: u64,
    pub timestamp: String,
    pub channel: Channel,
    pub op: String,
    pub accepted: bool,
    pub detail: String,
    pub entry_hash_hex: String,
    pub verify_state: ChainVerifyState,
}

/// Latency percentile snapshot for View 6.
#[derive(Debug, Clone, PartialEq)]
pub struct LatencyPercentiles {
    pub source_label: String,
    pub sample_count: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub last_traceparent: String,
}

/// UI visual blind-audit evidence projection for View 4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualAuditSummary {
    pub run_id: String,
    pub reviewer_model: String,
    pub reasoning_level: String,
    pub viewports: Vec<String>,
    pub themes: Vec<String>,
    pub locales: Vec<String>,
    pub p0_count: u32,
    pub p1_count: u32,
    pub p2_count: u32,
    pub iteration_round: u8,
    pub break_ui_checked: bool,
    pub bundle_budget_passed: bool,
    pub passed: bool,
}

/// Single DAG swimlane node projection for View 4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagWaveNode {
    pub wave: usize,
    pub node_id: String,
    pub label: String,
    pub kind: DagNodeKind,
    pub state: DagNodeState,
    pub lane: ApprovalLane,
    pub dependencies: Vec<String>,
    pub attempts: u8,
    pub rework_tickets: Vec<UnitReworkTicket>,
    pub learning_edge: Option<LearningEdge>,
}

/// Live streaming buffer for View 3 (Multi-ACP Console).
#[derive(Debug, Clone, Default)]
pub struct SessionStreamView {
    pub thinking_phase: Option<String>,
    pub thinking_summary: Option<String>,
    pub thinking_text: String,
    pub thinking_collapsed: bool,
    pub tool_steps: Vec<ToolActivityStep>,
    pub tools_collapsed: bool,
}

/// Unified workspace snapshot populated from live `animus-daemon` endpoints and SSE events.
#[derive(Debug, Clone)]
pub struct WorkspaceSnapshot {
    pub health: HealthResponse,
    pub ops_status: OpsStatusResponse,
    pub metrics: DaemonMetricsDto,
    pub preferences: UiPreferences,
    pub field_topology: NoemaTopologyResponse,
    pub memory_frame: AiMemoryFrame,
    pub memory_graph: MemoryGraphResponse,
    pub sessions: Vec<SessionRecordDto>,
    pub session_streams: BTreeMap<String, SessionStreamView>,
    pub mesh_hosts: MeshHostsResponse,
    pub dag_id: String,
    pub dag_nodes: Vec<DagWaveNode>,
    pub self_improve: SelfImproveResponse,
    pub visual_audits: BTreeMap<String, VisualAuditSummary>,
    pub approvals: Vec<ApprovalRecordDto>,
    pub workspace_changes: WorkspaceChangesDto,
    pub cards: Vec<CardSchema>,
    pub audit_rows: Vec<VerifiedAuditRow>,
    pub latency: LatencyPercentiles,
    pub local_auth_required: bool,
    pub device_key_id: String,
    pub redaction_env_rules: usize,
    pub varlock_enabled: bool,
    pub varlock_routes: usize,
}

impl WorkspaceSnapshot {
    /// Constructs an honest, completely empty snapshot with zero fake data.
    pub fn empty(channel: Channel) -> Self {
        Self {
            health: HealthResponse {
                status: String::new(),
                channel,
                version: String::new(),
                harness_id: String::new(),
                bind_addr: String::new(),
                uds_socket_path: String::new(),
                acp_pool_ready: 0,
                active_sessions: 0,
                active_tasks: 0,
                pending_approvals: 0,
                relay_connected: false,
                relay_epoch: 0,
                uptime_secs: 0,
            },
            ops_status: OpsStatusResponse {
                channel,
                daemon_version: String::new(),
                harness_id: String::new(),
                bind_addr: String::new(),
                uds_socket_path: String::new(),
                systemd_service: String::new(),
                launchd_plist: String::new(),
                daemon_binary_name: String::new(),
                acp_pool_ready: 0,
                active_sessions: 0,
                active_tasks: 0,
                pending_approvals: 0,
                relay_connected: false,
                relay_epoch: 0,
                rollback_backups: Vec::new(),
                uptime_secs: 0,
            },
            metrics: DaemonMetricsDto::default(),
            preferences: UiPreferences::default(),
            field_topology: NoemaTopologyResponse {
                entity_name: String::new(),
                field_root_id: String::new(),
                protocol: String::new(),
                current_fencing_epoch: 0,
                prime_locus_id: String::new(),
                loci: Vec::new(),
                active_lease: None,
                mitosis_runs: Vec::new(),
                total_parallel_loci: 0,
                max_lineage_depth: 0,
            },
            memory_frame: AiMemoryFrame {
                frame_id: String::new(),
                compiled_at: String::new(),
                max_bytes: 0,
                used_bytes: 0,
                prefix_hash: String::new(),
                slots: Vec::new(),
                evicted_count: 0,
            },
            memory_graph: MemoryGraphResponse {
                edges: Vec::new(),
                skills: Vec::new(),
                total_edges: 0,
                federated_edges: 0,
                avg_utility: 0.0,
            },
            sessions: Vec::new(),
            session_streams: BTreeMap::new(),
            mesh_hosts: MeshHostsResponse {
                local_host_id: String::new(),
                hosts: Vec::new(),
                total_agents: 0,
                online_hosts: 0,
            },
            dag_id: String::new(),
            dag_nodes: Vec::new(),
            self_improve: SelfImproveResponse {
                runs: Vec::new(),
                diagnosed_defects: 0,
                dry_run: false,
            },
            visual_audits: BTreeMap::new(),
            approvals: Vec::new(),
            workspace_changes: WorkspaceChangesDto::default(),
            cards: Vec::new(),
            audit_rows: Vec::new(),
            latency: LatencyPercentiles {
                source_label: String::new(),
                sample_count: 0,
                p50_ms: 0.0,
                p95_ms: 0.0,
                p99_ms: 0.0,
                last_traceparent: String::new(),
            },
            local_auth_required: false,
            device_key_id: String::new(),
            redaction_env_rules: 0,
            varlock_enabled: false,
            varlock_routes: 0,
        }
    }
}
