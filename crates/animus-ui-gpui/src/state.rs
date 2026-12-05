//! Explicit state machines, Coyote-Time optimistic approval queue, inline
//! confirmation flows, and top-level headless workbench state.

use std::collections::BTreeMap;

use animus_protocol::{
    AcpProviderKind, AiMemoryFrame, ApprovalChallenge, ApprovalLane, CardSchema, Channel,
    ContextMeter, DagNodeKind, DagNodeState, DaemonStreamEvent, HealthResponse, LearningEdge,
    LocusCapabilityMask, LocusRole, MemoryGraphResponse, MeshHostsResponse, NoemaLocusDescriptor,
    NoemaTopologyResponse, OpsStatusResponse, SelfImproveResponse, ToolActivityStep, UiPreferences,
    UiThemeMode, UnitReworkTicket, ANIMUS_VERSION,
};
use chrono::{Duration, Utc};
use sha2::{Digest, Sha256};

use crate::client::{
    ApprovalRecordDto, ApprovalStatusDto, DaemonMetricsDto, SessionMessageDto, SessionRecordDto,
    SseEventEnvelope, WorkspaceChangesDto,
};
use crate::text_util::ChainVerifyState;

pub const DEFAULT_COYOTE_WINDOW_MS: u64 = 3_500;
pub const MAX_VISIBLE_TOASTS: usize = 3;

/// Active transport used when connected to `animus-daemon`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTransportKind {
    Uds,
    LoopbackHttp,
}

/// Explicit daemon connection lifecycle state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting {
        channel: Channel,
        endpoint_label: String,
        attempt: u32,
    },
    Connected {
        channel: Channel,
        transport: ActiveTransportKind,
        daemon_version: String,
        harness_id: String,
        last_event_seq: u64,
    },
    Disconnected {
        channel: Channel,
        endpoint_label: String,
        reason: String,
    },
}

impl ConnectionState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Connecting { .. } => "Connecting",
            Self::Connected { .. } => "Connected",
            Self::Disconnected { .. } => "Disconnected",
        }
    }

    pub const fn channel(&self) -> Channel {
        match self {
            Self::Connecting { channel, .. }
            | Self::Connected { channel, .. }
            | Self::Disconnected { channel, .. } => *channel,
        }
    }

    pub const fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }
}

/// The 6 flagship live views of the Animus GPUI workbench (`Cmd+1`..`Cmd+6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ActiveView {
    #[default]
    FieldTopology,
    MemoryInspector,
    AcpWorkbench,
    DagEvolution,
    ApprovalsDiff,
    SecurityObservability,
}

impl ActiveView {
    pub const ALL: [ActiveView; 6] = [
        ActiveView::FieldTopology,
        ActiveView::MemoryInspector,
        ActiveView::AcpWorkbench,
        ActiveView::DagEvolution,
        ActiveView::ApprovalsDiff,
        ActiveView::SecurityObservability,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::FieldTopology => "Field & Mitosis",
            Self::MemoryInspector => "Cognitive Memory",
            Self::AcpWorkbench => "Multi-ACP Console",
            Self::DagEvolution => "DAG & Self-PR",
            Self::ApprovalsDiff => "Approvals & Diff",
            Self::SecurityObservability => "Security & Ops",
        }
    }

    pub fn shortcut_hint(self) -> &'static str {
        match self {
            Self::FieldTopology => "⌘1",
            Self::MemoryInspector => "⌘2",
            Self::AcpWorkbench => "⌘3",
            Self::DagEvolution => "⌘4",
            Self::ApprovalsDiff => "⌘5",
            Self::SecurityObservability => "⌘6",
        }
    }
}

/// Strongly-typed target for the right-hand progressive-disclosure inspector.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InspectorTarget {
    #[default]
    None,
    FieldLocus {
        locus_id: String,
    },
    MitosisRun {
        run_id: String,
    },
    MemorySlot {
        slot_id: String,
    },
    MemoryEdge {
        edge_id: String,
    },
    MemorySkill {
        skill_id: String,
    },
    Session {
        session_id: String,
    },
    DagNode {
        node_id: String,
    },
    SelfPrRun {
        run_id: String,
    },
    Approval {
        approval_id: String,
    },
    AuditEntry {
        seq: u64,
    },
}

/// Inline confirmation state for destructive or high-impact operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineConfirmAction {
    PromoteLocus { locus_id: String },
    RetireLocus { locus_id: String },
    TriggerMitosis,
    RunMemoryDecay,
    RolloverSession { session_id: String },
}

/// Sub-tab inside View 2 (Cognitive Memory Inspector), switched in 0ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryLayerTab {
    #[default]
    L1Frame,
    L2Graph,
    L3Skills,
    L4Gate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalActionKind {
    Approve,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedDecisionStatus {
    PendingUndo {
        enqueued_at_ms: u64,
        commit_at_ms: u64,
    },
    Committing {
        started_at_ms: u64,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimisticDecision {
    pub approval_id: String,
    pub decision: ApprovalActionKind,
    pub diff_sha256: String,
    pub nonce: Option<String>,
    pub reason: Option<String>,
    pub status: QueuedDecisionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    #[error("approval {0} already queued")]
    AlreadyQueued(String),
    #[error("approval {0} not found in queue")]
    NotFound(String),
    #[error("coyote-time undo window already expired for {0}")]
    WindowExpired(String),
}

/// Optimistic approval queue with deterministic Coyote-Time undo window.
#[derive(Debug, Clone)]
pub struct OptimisticDecisionQueue {
    items: Vec<OptimisticDecision>,
    coyote_window_ms: u64,
}

impl Default for OptimisticDecisionQueue {
    fn default() -> Self {
        Self::new(DEFAULT_COYOTE_WINDOW_MS)
    }
}

impl OptimisticDecisionQueue {
    pub fn new(coyote_window_ms: u64) -> Self {
        Self {
            items: Vec::new(),
            coyote_window_ms,
        }
    }

    pub fn items(&self) -> &[OptimisticDecision] {
        &self.items
    }

    pub fn get(&self, approval_id: &str) -> Option<&OptimisticDecision> {
        self.items.iter().find(|i| i.approval_id == approval_id)
    }

    pub fn enqueue(
        &mut self,
        approval_id: String,
        decision: ApprovalActionKind,
        diff_sha256: String,
        nonce: Option<String>,
        reason: Option<String>,
        now_ms: u64,
    ) -> Result<(), QueueError> {
        if self.items.iter().any(|i| {
            i.approval_id == approval_id
                && matches!(
                    i.status,
                    QueuedDecisionStatus::PendingUndo { .. }
                        | QueuedDecisionStatus::Committing { .. }
                )
        }) {
            return Err(QueueError::AlreadyQueued(approval_id));
        }
        self.items.retain(|i| i.approval_id != approval_id);
        self.items.push(OptimisticDecision {
            approval_id,
            decision,
            diff_sha256,
            nonce,
            reason,
            status: QueuedDecisionStatus::PendingUndo {
                enqueued_at_ms: now_ms,
                commit_at_ms: now_ms.saturating_add(self.coyote_window_ms),
            },
        });
        Ok(())
    }

    pub fn undo(
        &mut self,
        approval_id: &str,
        now_ms: u64,
    ) -> Result<OptimisticDecision, QueueError> {
        let Some(pos) = self.items.iter().position(|i| i.approval_id == approval_id) else {
            return Err(QueueError::NotFound(approval_id.to_string()));
        };
        match self.items.get(pos).map(|i| &i.status) {
            Some(QueuedDecisionStatus::PendingUndo { commit_at_ms, .. })
                if now_ms < *commit_at_ms =>
            {
                Ok(self.items.remove(pos))
            }
            _ => Err(QueueError::WindowExpired(approval_id.to_string())),
        }
    }

    pub fn drain_ready_to_commit(&mut self, now_ms: u64) -> Vec<OptimisticDecision> {
        let mut ready = Vec::new();
        for item in &mut self.items {
            if let QueuedDecisionStatus::PendingUndo { commit_at_ms, .. } = item.status {
                if now_ms >= commit_at_ms {
                    item.status = QueuedDecisionStatus::Committing {
                        started_at_ms: now_ms,
                    };
                    ready.push(item.clone());
                }
            }
        }
        ready
    }

    pub fn mark_committed(&mut self, approval_id: &str) {
        self.items.retain(|i| i.approval_id != approval_id);
    }

    pub fn mark_failed(&mut self, approval_id: &str, error: String) {
        if let Some(item) = self.items.iter_mut().find(|i| i.approval_id == approval_id) {
            item.status = QueuedDecisionStatus::Failed { error };
        }
    }

    pub fn remaining_ms(&self, approval_id: &str, now_ms: u64) -> Option<u64> {
        self.get(approval_id).and_then(|item| match item.status {
            QueuedDecisionStatus::PendingUndo { commit_at_ms, .. } => {
                Some(commit_at_ms.saturating_sub(now_ms))
            }
            _ => None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastSeverity {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub severity: ToastSeverity,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct ToastQueue {
    next_id: u64,
    items: Vec<ToastItem>,
}

impl ToastQueue {
    pub fn push(&mut self, severity: ToastSeverity, message: impl Into<String>) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.items.push(ToastItem {
            id,
            severity,
            message: message.into(),
        });
        while self.items.len() > MAX_VISIBLE_TOASTS {
            self.items.remove(0);
        }
        id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|t| t.id != id);
    }

    pub fn items(&self) -> &[ToastItem] {
        &self.items
    }
}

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

/// Top-level headless workbench state (100% unit-testable without GPU).
#[derive(Debug, Clone)]
pub struct WorkbenchState {
    pub connection: ConnectionState,
    pub endpoint_label: String,
    pub reconnect_attempt: u32,
    pub has_live_snapshot: bool,
    pub active_view: ActiveView,
    pub memory_tab: MemoryLayerTab,
    pub inspector_target: InspectorTarget,
    pub inspector_visible: bool,
    pub theme_mode: UiThemeMode,
    pub inline_confirm: Option<InlineConfirmAction>,
    pub selected_session_id: Option<String>,
    pub selected_approval_id: Option<String>,
    pub selected_run_id: Option<String>,
    pub decision_queue: OptimisticDecisionQueue,
    pub toasts: ToastQueue,
    pub snapshot: WorkspaceSnapshot,
}

impl WorkbenchState {
    /// Initializes workbench state in `ConnectionState::Connecting` with an empty snapshot.
    pub fn new(channel: Channel, endpoint_label: impl Into<String>) -> Self {
        let endpoint_label = endpoint_label.into();
        let snapshot = WorkspaceSnapshot::empty(channel);
        let theme_mode = snapshot.preferences.theme;
        let inspector_visible = snapshot.preferences.inspector_visible;

        Self {
            connection: ConnectionState::Connecting {
                channel,
                endpoint_label: endpoint_label.clone(),
                attempt: 1,
            },
            endpoint_label,
            reconnect_attempt: 1,
            has_live_snapshot: false,
            active_view: ActiveView::FieldTopology,
            memory_tab: MemoryLayerTab::L1Frame,
            inspector_target: InspectorTarget::None,
            inspector_visible,
            theme_mode,
            inline_confirm: None,
            selected_session_id: None,
            selected_approval_id: None,
            selected_run_id: None,
            decision_queue: OptimisticDecisionQueue::default(),
            toasts: ToastQueue::default(),
            snapshot,
        }
    }

    /// Transitions to `Connected` with a real daemon snapshot, preserving valid selections.
    pub fn apply_live_snapshot(
        &mut self,
        snapshot: WorkspaceSnapshot,
        transport: ActiveTransportKind,
        daemon_version: String,
        harness_id: String,
    ) {
        let last_event_seq = match &self.connection {
            ConnectionState::Connected { last_event_seq, .. } => *last_event_seq,
            _ => 0,
        };
        let channel = snapshot.health.channel;

        let session_still_exists = self.selected_session_id.as_deref().is_some_and(|id| {
            snapshot.sessions.iter().any(|s| s.session_id == id)
        });
        if !session_still_exists {
            self.selected_session_id = snapshot.sessions.first().map(|s| s.session_id.clone());
        }

        let approval_still_exists = self.selected_approval_id.as_deref().is_some_and(|id| {
            snapshot
                .approvals
                .iter()
                .any(|a| a.challenge.approval_id == id)
        });
        if !approval_still_exists {
            self.selected_approval_id = snapshot
                .approvals
                .first()
                .map(|a| a.challenge.approval_id.clone());
        }

        let run_still_exists = self.selected_run_id.as_deref().is_some_and(|id| {
            snapshot.self_improve.runs.iter().any(|r| r.run_id == id)
        });
        if !run_still_exists {
            self.selected_run_id = snapshot
                .self_improve
                .runs
                .first()
                .map(|r| r.run_id.clone());
        }

        self.theme_mode = snapshot.preferences.theme;
        self.inspector_visible = snapshot.preferences.inspector_visible;
        self.snapshot = snapshot;
        self.has_live_snapshot = true;
        self.reconnect_attempt = 0;
        self.connection = ConnectionState::Connected {
            channel,
            transport,
            daemon_version,
            harness_id,
            last_event_seq,
        };
    }

    /// Advances `last_event_seq` and applies a live `DaemonStreamEvent` without blocking.
    pub fn apply_stream_event(&mut self, envelope: &SseEventEnvelope) {
        if let (
            ConnectionState::Connected {
                ref mut last_event_seq,
                ..
            },
            Some(seq),
        ) = (&mut self.connection, envelope.seq)
        {
            *last_event_seq = (*last_event_seq).max(seq);
        }

        match &envelope.event {
            DaemonStreamEvent::SessionStarted {
                session_id,
                channel,
                genui_mode,
            } => {
                if !self
                    .snapshot
                    .sessions
                    .iter()
                    .any(|s| s.session_id == *session_id)
                {
                    let now = Utc::now();
                    self.snapshot.sessions.push(SessionRecordDto {
                        session_id: session_id.clone(),
                        acp_session_id: None,
                        title: None,
                        provider: AcpProviderKind::default(),
                        channel: *channel,
                        cwd: String::new(),
                        genui_mode: *genui_mode,
                        turn: 0,
                        ui_emitted: false,
                        meter: ContextMeter {
                            session_id: session_id.clone(),
                            turn: 0,
                            input_tokens: 0,
                            output_tokens: 0,
                            cache_read_tokens: 0,
                            context_window_tokens: 0,
                            rollover_recommended: false,
                        },
                        consecutive_low_cache_turns: 0,
                        rolled_over_from: None,
                        handoff_summary: None,
                        messages: Vec::new(),
                        created_at: now,
                        updated_at: now,
                    });
                    self.snapshot.metrics.active_sessions = self.snapshot.sessions.len();
                    self.snapshot.health.active_sessions = self.snapshot.sessions.len();
                }
                if self.selected_session_id.is_none() {
                    self.selected_session_id = Some(session_id.clone());
                }
            }
            DaemonStreamEvent::TextDelta {
                session_id,
                turn,
                delta,
            } => {
                if let Some(sess) = self
                    .snapshot
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == *session_id)
                {
                    sess.turn = sess.turn.max(*turn);
                    sess.updated_at = Utc::now();
                    if let Some(last) = sess
                        .messages
                        .last_mut()
                        .filter(|m| m.role == "assistant" && m.turn == *turn)
                    {
                        last.text.push_str(delta);
                        last.timestamp = Utc::now();
                    } else {
                        sess.messages.push(SessionMessageDto {
                            turn: *turn,
                            role: "assistant".to_string(),
                            text: delta.clone(),
                            artifact_ref: None,
                            timestamp: Utc::now(),
                        });
                    }
                }
            }
            DaemonStreamEvent::ToolCallStarted {
                session_id,
                tool_call_id,
                tool_name,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                if let Some(step) = stream
                    .tool_steps
                    .iter_mut()
                    .find(|s| s.step_id == *tool_call_id)
                {
                    step.title = tool_name.clone();
                    step.status = "running".to_string();
                } else {
                    stream.tool_steps.push(ToolActivityStep {
                        step_id: tool_call_id.clone(),
                        category: "exec".to_string(),
                        title: tool_name.clone(),
                        target: None,
                        status: "running".to_string(),
                        exit_code: None,
                        diff_summary: None,
                        duration_ms: 0,
                    });
                }
            }
            DaemonStreamEvent::ToolCallCompleted {
                session_id,
                tool_call_id,
                ok,
                summary,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                if let Some(step) = stream
                    .tool_steps
                    .iter_mut()
                    .find(|s| s.step_id == *tool_call_id)
                {
                    step.status = if *ok {
                        "completed".to_string()
                    } else {
                        "failed".to_string()
                    };
                    step.diff_summary = summary.clone();
                }
            }
            DaemonStreamEvent::GenUiCard { card, .. } => {
                self.snapshot.cards.push(card.clone());
            }
            DaemonStreamEvent::GenUiWidget { .. } => {}
            DaemonStreamEvent::ContextMeterUpdated { meter } => {
                if let Some(sess) = self
                    .snapshot
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == meter.session_id)
                {
                    sess.meter = meter.clone();
                    sess.turn = sess.turn.max(meter.turn);
                    sess.updated_at = Utc::now();
                }
            }
            DaemonStreamEvent::ApprovalRequested { proposal } => {
                if !self
                    .snapshot
                    .approvals
                    .iter()
                    .any(|a| a.challenge.approval_id == proposal.proposal_id)
                {
                    let diff_sha256 = proposal.candidate_cas_hash.clone().unwrap_or_else(|| {
                        let digest = Sha256::digest(proposal.unified_diff.as_bytes());
                        format!("{digest:x}")
                    });
                    let challenge = ApprovalChallenge {
                        approval_id: proposal.proposal_id.clone(),
                        task_id: proposal.target_path.clone(),
                        lane: proposal.lane,
                        channel: self.connection.channel(),
                        action: format!("evolve.{:?}", proposal.component),
                        summary: proposal.title.clone(),
                        diff_sha256,
                        diff_preview: Some(proposal.unified_diff.clone()),
                        expires_at: proposal.created_at + Duration::hours(1),
                        nonce: proposal.parent_cas_hash.clone(),
                    };
                    self.snapshot.approvals.push(ApprovalRecordDto {
                        challenge,
                        status: ApprovalStatusDto::Pending,
                        decided_by: None,
                        decided_at: None,
                        reason: Some(proposal.rationale.clone()),
                    });
                    let pending = self.pending_approvals_count();
                    self.snapshot.metrics.pending_approvals = pending;
                    self.snapshot.health.pending_approvals = pending;
                }
                if self.selected_approval_id.is_none() {
                    self.selected_approval_id = Some(proposal.proposal_id.clone());
                }
            }
            DaemonStreamEvent::UnitReworkIssued { ticket } => {
                if let Some(node) = self
                    .snapshot
                    .dag_nodes
                    .iter_mut()
                    .find(|n| n.node_id == ticket.unit_id)
                {
                    node.rework_tickets.push(ticket.clone());
                    node.attempts = node.attempts.max(ticket.round);
                }
            }
            DaemonStreamEvent::DagNodeUpdated {
                dag_id,
                node_id,
                state,
            } => {
                if self.snapshot.dag_id.is_empty() {
                    self.snapshot.dag_id = dag_id.clone();
                }
                if let Some(node) = self
                    .snapshot
                    .dag_nodes
                    .iter_mut()
                    .find(|n| n.node_id == *node_id)
                {
                    node.state = *state;
                }
            }
            DaemonStreamEvent::SessionRollover {
                old_session_id,
                new_session_id,
                handoff_summary,
            } => {
                if self.selected_session_id.as_deref() == Some(old_session_id.as_str()) {
                    self.selected_session_id = Some(new_session_id.clone());
                }
                if let Some(sess) = self
                    .snapshot
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == *new_session_id)
                {
                    sess.rolled_over_from = Some(old_session_id.clone());
                    sess.handoff_summary = Some(handoff_summary.clone());
                }
            }
            DaemonStreamEvent::Error {
                session_id,
                code,
                message,
            } => {
                let text = match session_id {
                    Some(sid) => format!("[{sid}] {code}: {message}"),
                    None => format!("{code}: {message}"),
                };
                self.toasts.push(ToastSeverity::Error, text);
            }
            DaemonStreamEvent::ThinkingDelta {
                session_id,
                phase_label,
                delta,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                if let Some(phase) = phase_label {
                    stream.thinking_phase = Some(phase.clone());
                }
                stream.thinking_text.push_str(delta);
            }
            DaemonStreamEvent::ThinkingSummary {
                session_id,
                summary,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                stream.thinking_summary = Some(summary.clone());
                stream.thinking_collapsed = true;
            }
            DaemonStreamEvent::ToolActivityGroup {
                session_id, steps, ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                stream.tool_steps = steps.clone();
            }
        }
    }

    /// Transitions honestly to `Disconnected`, preserving exact error context without fake data.
    pub fn mark_disconnected(&mut self, reason: impl Into<String>) {
        let channel = self.connection.channel();
        self.connection = ConnectionState::Disconnected {
            channel,
            endpoint_label: self.endpoint_label.clone(),
            reason: reason.into(),
        };
    }

    /// Increments the reconnect attempt counter and transitions cleanly to `Connecting`.
    pub fn begin_reconnect(&mut self) {
        let channel = self.connection.channel();
        self.reconnect_attempt = self.reconnect_attempt.saturating_add(1);
        self.connection = ConnectionState::Connecting {
            channel,
            endpoint_label: self.endpoint_label.clone(),
            attempt: self.reconnect_attempt,
        };
    }

    pub fn switch_view(&mut self, view: ActiveView) {
        self.active_view = view;
        self.inline_confirm = None;
    }

    pub fn inspect(&mut self, target: InspectorTarget) {
        self.inspector_target = target;
        self.inspector_visible = true;
    }

    pub fn cycle_theme(&mut self) -> UiThemeMode {
        self.theme_mode = match self.theme_mode {
            UiThemeMode::System => UiThemeMode::Dark,
            UiThemeMode::Dark => UiThemeMode::Light,
            UiThemeMode::Light => UiThemeMode::System,
        };
        self.snapshot.preferences.theme = self.theme_mode;
        self.theme_mode
    }

    pub fn pending_approvals_count(&self) -> usize {
        self.snapshot
            .approvals
            .iter()
            .filter(|a| a.status == ApprovalStatusDto::Pending)
            .count()
    }

    pub fn apply_optimistic_spawn(&mut self, role: LocusRole) -> String {
        let idx = self.snapshot.field_topology.loci.len() + 1;
        let locus_id = format!("locus-d1-opt{idx:04x}");
        let now = Utc::now().to_rfc3339();
        let epoch = self.snapshot.field_topology.current_fencing_epoch;
        let prime_id = self.snapshot.field_topology.prime_locus_id.clone();

        self.snapshot
            .field_topology
            .loci
            .push(NoemaLocusDescriptor {
                locus_id: locus_id.clone(),
                field_root_id: self.snapshot.field_topology.field_root_id.clone(),
                entity_name: self.snapshot.field_topology.entity_name.clone(),
                host_id: "host-local-workstation".to_string(),
                parent_locus_id: (!prime_id.is_empty()).then_some(prime_id),
                lineage_depth: 1,
                role,
                fencing_epoch: epoch,
                healthy: true,
                version: ANIMUS_VERSION.to_string(),
                capabilities: LocusCapabilityMask {
                    can_spawn: false,
                    can_promote_prime: role == LocusRole::Shadow,
                    can_read_memory: true,
                    can_mutate_code: role == LocusRole::Fork,
                    can_hot_upgrade: false,
                },
                bind_addr: None,
                uds_path: None,
                pid: None,
                ed25519_public_key_b64: String::new(),
                x25519_public_key_b64: String::new(),
                cognitive_prefix_hash: self.snapshot.memory_frame.prefix_hash.clone(),
                ratchet_step: 1,
                active_sessions: 0,
                spawned_at: now.clone(),
                last_heartbeat_at: now,
            });
        self.snapshot.field_topology.total_parallel_loci = self
            .snapshot
            .field_topology
            .loci
            .iter()
            .filter(|l| l.role.is_active())
            .count();
        self.toasts
            .push(ToastSeverity::Success, format!("Spawned {locus_id}"));
        locus_id
    }

    pub fn apply_approval_decision(&mut self, approval_id: &str, kind: ApprovalActionKind) -> bool {
        if let Some(rec) = self
            .snapshot
            .approvals
            .iter_mut()
            .find(|a| a.challenge.approval_id == approval_id)
        {
            rec.status = match kind {
                ApprovalActionKind::Approve => ApprovalStatusDto::Approved,
                ApprovalActionKind::Reject => ApprovalStatusDto::Rejected,
            };
            rec.decided_by = Some("local-operator".to_string());
            rec.decided_at = Some(Utc::now());
            self.snapshot.metrics.pending_approvals = self.pending_approvals_count();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use animus_protocol::{
        AttributionVerdict, CardBlock, EvolutionProposal, GenUiMode, GeneComponent,
    };

    use super::*;
    use crate::demo_snapshot::DemoSnapshot;

    #[test]
    fn cold_start_begins_connecting_with_zero_fake_data() {
        let st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        assert_eq!(
            st.connection,
            ConnectionState::Connecting {
                channel: Channel::Dev,
                endpoint_label: "http://127.0.0.1:17421".to_string(),
                attempt: 1,
            }
        );
        assert!(!st.has_live_snapshot);
        assert!(st.snapshot.field_topology.loci.is_empty());
        assert!(st.snapshot.field_topology.mitosis_runs.is_empty());
        assert!(st.snapshot.sessions.is_empty());
        assert!(st.snapshot.approvals.is_empty());
        assert!(st.snapshot.cards.is_empty());
        assert!(st.snapshot.audit_rows.is_empty());
        assert!(st.snapshot.device_key_id.is_empty());
        assert!(st.selected_session_id.is_none());
        assert!(st.selected_approval_id.is_none());
        assert!(st.selected_run_id.is_none());
    }

    #[test]
    fn live_snapshot_and_sse_stream_events_transition_to_connected_and_update_state() {
        let mut st = WorkbenchState::new(Channel::Stable, "http://127.0.0.1:17420");
        let mut live = WorkspaceSnapshot::empty(Channel::Stable);
        live.health.status = "ok".to_string();
        live.health.version = "0.6.1".to_string();
        live.health.harness_id = "harness-live-01".to_string();
        live.health.bind_addr = "127.0.0.1:17420".to_string();
        live.dag_nodes.push(DagWaveNode {
            wave: 0,
            node_id: "node-check".to_string(),
            label: "cargo clippy".to_string(),
            kind: DagNodeKind::Code,
            state: DagNodeState::Pending,
            lane: ApprovalLane::Open,
            dependencies: Vec::new(),
            attempts: 1,
            rework_tickets: Vec::new(),
            learning_edge: None,
        });

        st.apply_live_snapshot(
            live,
            ActiveTransportKind::LoopbackHttp,
            "0.6.1".to_string(),
            "harness-live-01".to_string(),
        );
        assert!(st.has_live_snapshot);
        assert_eq!(
            st.connection,
            ConnectionState::Connected {
                channel: Channel::Stable,
                transport: ActiveTransportKind::LoopbackHttp,
                daemon_version: "0.6.1".to_string(),
                harness_id: "harness-live-01".to_string(),
                last_event_seq: 0,
            }
        );

        // 1. SessionStarted
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(1),
            event: DaemonStreamEvent::SessionStarted {
                session_id: "sess-live-1".to_string(),
                channel: Channel::Stable,
                genui_mode: GenUiMode::StrictGenUi,
            },
        });
        assert_eq!(st.snapshot.sessions.len(), 1);
        assert_eq!(st.selected_session_id.as_deref(), Some("sess-live-1"));

        // 2. ThinkingDelta + ThinkingSummary + ToolCallStarted/Completed
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(2),
            event: DaemonStreamEvent::ThinkingDelta {
                session_id: "sess-live-1".to_string(),
                turn_id: "t1".to_string(),
                phase_label: Some("Planning".to_string()),
                delta: "Checking daemon state".to_string(),
                elapsed_ms: 12,
            },
        });
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(3),
            event: DaemonStreamEvent::ToolCallStarted {
                session_id: "sess-live-1".to_string(),
                turn: 1,
                tool_call_id: "tc-1".to_string(),
                tool_name: "cargo_test".to_string(),
            },
        });
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(4),
            event: DaemonStreamEvent::ToolCallCompleted {
                session_id: "sess-live-1".to_string(),
                turn: 1,
                tool_call_id: "tc-1".to_string(),
                ok: true,
                summary: Some("23 passed".to_string()),
            },
        });
        let stream = st.snapshot.session_streams.get("sess-live-1");
        assert!(stream.is_some());
        if let Some(sv) = stream {
            assert_eq!(sv.thinking_phase.as_deref(), Some("Planning"));
            assert_eq!(sv.thinking_text, "Checking daemon state");
            assert_eq!(sv.tool_steps.len(), 1);
            assert_eq!(
                sv.tool_steps.first().map(|s| s.status.as_str()),
                Some("completed")
            );
        }

        // 3. ApprovalRequested + DagNodeUpdated + GenUiCard
        let now = Utc::now();
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(5),
            event: DaemonStreamEvent::ApprovalRequested {
                proposal: Box::new(EvolutionProposal {
                    proposal_id: "apr-live-1".to_string(),
                    component: GeneComponent::C7,
                    title: "Wire live SSE stream".to_string(),
                    rationale: "Eliminate static demo data".to_string(),
                    target_path: "crates/animus-ui-gpui/src/app.rs".to_string(),
                    unified_diff: "+live".to_string(),
                    lane: ApprovalLane::Guarded,
                    verdict: AttributionVerdict::Attributed,
                    experimental: true,
                    quantified_goal: "0 fake rows".to_string(),
                    kill_date: now + Duration::days(7),
                    revert_rate: 0.0,
                    parent_cas_hash: "nonce-live-1".to_string(),
                    candidate_cas_hash: Some("sha256-live-1".to_string()),
                    created_at: now,
                }),
            },
        });
        assert_eq!(st.pending_approvals_count(), 1);
        assert_eq!(st.selected_approval_id.as_deref(), Some("apr-live-1"));

        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(6),
            event: DaemonStreamEvent::DagNodeUpdated {
                dag_id: "dag-live-1".to_string(),
                node_id: "node-check".to_string(),
                state: DagNodeState::Succeeded,
            },
        });
        assert_eq!(
            st.snapshot.dag_nodes.first().map(|n| n.state),
            Some(DagNodeState::Succeeded)
        );

        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(7),
            event: DaemonStreamEvent::GenUiCard {
                session_id: "sess-live-1".to_string(),
                turn: 1,
                artifact_ref: animus_protocol::UiArtifactRef {
                    ui_artifact_id: "art-1".to_string(),
                    summary: "Status".to_string(),
                    kind: Some(animus_protocol::UiArtifactKind::CardSchema),
                    content_sha256: Some("abc".to_string()),
                },
                card: CardSchema {
                    schema_version: "1.0".to_string(),
                    title: Some("Live Summary".to_string()),
                    subtitle: None,
                    blocks: vec![CardBlock::Summary {
                        headline: "Daemon Connected".to_string(),
                        body: "Connected to daemon".to_string(),
                        severity: None,
                        badges: Vec::new(),
                    }],
                },
            },
        });
        assert_eq!(st.snapshot.cards.len(), 1);

        assert_eq!(
            st.connection,
            ConnectionState::Connected {
                channel: Channel::Stable,
                transport: ActiveTransportKind::LoopbackHttp,
                daemon_version: "0.6.1".to_string(),
                harness_id: "harness-live-01".to_string(),
                last_event_seq: 7,
            }
        );
    }

    #[test]
    fn disconnect_and_reconnect_preserve_honest_state_without_fake_fallback() {
        let mut st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        st.mark_disconnected("connection refused (127.0.0.1:17421)");
        assert_eq!(
            st.connection,
            ConnectionState::Disconnected {
                channel: Channel::Dev,
                endpoint_label: "http://127.0.0.1:17421".to_string(),
                reason: "connection refused (127.0.0.1:17421)".to_string(),
            }
        );
        assert!(!st.has_live_snapshot);
        assert!(st.snapshot.field_topology.loci.is_empty());
        assert!(st.snapshot.sessions.is_empty());
        assert!(st.snapshot.cards.is_empty());

        st.begin_reconnect();
        assert_eq!(
            st.connection,
            ConnectionState::Connecting {
                channel: Channel::Dev,
                endpoint_label: "http://127.0.0.1:17421".to_string(),
                attempt: 2,
            }
        );

        let live = WorkspaceSnapshot::empty(Channel::Dev);
        st.apply_live_snapshot(
            live,
            ActiveTransportKind::Uds,
            "0.6.1".to_string(),
            "harness-dev-02".to_string(),
        );
        assert!(st.connection.is_connected());
        assert!(st.has_live_snapshot);
        assert_eq!(st.reconnect_attempt, 0);
    }

    #[test]
    fn high_stakes_actions_apply_immediately_without_hitstop_delay() {
        let mut st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        st.switch_view(ActiveView::ApprovalsDiff);
        assert_eq!(st.active_view, ActiveView::ApprovalsDiff);

        let spawned = st.apply_optimistic_spawn(LocusRole::Fork);
        assert!(spawned.starts_with("locus-d1-"));
        assert_eq!(st.snapshot.field_topology.loci.len(), 1);

        assert!(st
            .decision_queue
            .enqueue(
                "apr-immediate".to_string(),
                ApprovalActionKind::Approve,
                "sha-0".to_string(),
                None,
                None,
                100,
            )
            .is_ok());
        assert!(st.decision_queue.get("apr-immediate").is_some());

        st.begin_reconnect();
        assert_eq!(st.connection.label(), "Connecting");
    }

    #[test]
    fn demo_snapshot_fixture_satisfies_protocol_invariants_across_all_6_views() {
        let snap = DemoSnapshot::build(Channel::Stable);
        assert!(!snap.field_topology.loci.is_empty());
        assert!(!snap.field_topology.mitosis_runs.is_empty());
        assert!(snap.memory_frame.validate_budget());
        assert_eq!(
            snap.memory_frame.prefix_hash,
            snap.memory_frame.compute_stable_prefix_hash()
        );
        assert!(!snap.memory_graph.edges.is_empty());
        assert!(!snap.memory_graph.skills.is_empty());
        assert!(!snap.sessions.is_empty());
        assert!(!snap.mesh_hosts.hosts.is_empty());
        assert!(!snap.dag_nodes.is_empty());
        assert!(!snap.self_improve.runs.is_empty());
        assert!(!snap.approvals.is_empty());
        assert!(!snap.cards.is_empty());
        assert_eq!(snap.cards.first().map(|c| c.blocks.len()), Some(7));
        assert!(!snap.audit_rows.is_empty());
    }

    #[test]
    fn coyote_time_queue_allows_undo_before_deadline_and_commits_after() {
        let mut q = OptimisticDecisionQueue::new(3_000);
        assert!(q
            .enqueue(
                "apr-1".to_string(),
                ApprovalActionKind::Approve,
                "abc".to_string(),
                Some("n1".to_string()),
                None,
                1_000,
            )
            .is_ok());
        assert_eq!(
            q.enqueue(
                "apr-1".to_string(),
                ApprovalActionKind::Reject,
                "abc".to_string(),
                None,
                None,
                1_500,
            ),
            Err(QueueError::AlreadyQueued("apr-1".to_string()))
        );
        assert_eq!(q.remaining_ms("apr-1", 2_200), Some(1_800));
        assert!(q.drain_ready_to_commit(3_999).is_empty());
        assert!(q.undo("apr-1", 3_500).is_ok());
        assert!(q.items().is_empty());

        assert!(q
            .enqueue(
                "apr-2".to_string(),
                ApprovalActionKind::Reject,
                "def".to_string(),
                None,
                Some("needs rework".to_string()),
                5_000,
            )
            .is_ok());
        let ready = q.drain_ready_to_commit(8_000);
        assert_eq!(ready.len(), 1);
        assert_eq!(
            q.undo("apr-2", 8_100),
            Err(QueueError::WindowExpired("apr-2".to_string()))
        );
        q.mark_committed("apr-2");
        assert!(q.items().is_empty());
    }

    #[test]
    fn workbench_state_switches_views_cycles_theme_and_spawns_optimistically() {
        let mut st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        let fixture = DemoSnapshot::build(Channel::Dev);
        st.apply_live_snapshot(
            fixture,
            ActiveTransportKind::LoopbackHttp,
            ANIMUS_VERSION.to_string(),
            "harness-test".to_string(),
        );
        assert_eq!(st.active_view, ActiveView::FieldTopology);
        st.switch_view(ActiveView::MemoryInspector);
        assert_eq!(st.active_view, ActiveView::MemoryInspector);

        let initial_loci = st.snapshot.field_topology.loci.len();
        let spawned = st.apply_optimistic_spawn(LocusRole::Fork);
        assert!(spawned.starts_with("locus-d1-"));
        assert_eq!(st.snapshot.field_topology.loci.len(), initial_loci + 1);

        let t1 = st.cycle_theme();
        let t2 = st.cycle_theme();
        let t3 = st.cycle_theme();
        assert_ne!(t1, t2);
        assert_ne!(t2, t3);
        assert_ne!(t1, t3);

        // ToastQueue FIFO eviction beyond MAX_VISIBLE_TOASTS + dismiss
        let mut tq = ToastQueue::default();
        let id1 = tq.push(ToastSeverity::Info, "m1");
        let id2 = tq.push(ToastSeverity::Info, "m2");
        let _id3 = tq.push(ToastSeverity::Info, "m3");
        let _id4 = tq.push(ToastSeverity::Warn, "m4");
        assert_eq!(tq.items().len(), MAX_VISIBLE_TOASTS);
        assert!(tq.items().iter().all(|t| t.id != id1));
        tq.dismiss(id2);
        assert_eq!(tq.items().len(), MAX_VISIBLE_TOASTS - 1);

        // Approval decision mutation & queue failure->re-enqueue + exact deadline boundary
        let mut q = OptimisticDecisionQueue::new(3_000);
        assert_eq!(
            q.undo("missing", 0),
            Err(QueueError::NotFound("missing".into()))
        );
        assert!(q
            .enqueue(
                "apr-x".into(),
                ApprovalActionKind::Approve,
                "h".into(),
                None,
                None,
                1_000
            )
            .is_ok());
        assert_eq!(
            q.undo("apr-x", 4_000),
            Err(QueueError::WindowExpired("apr-x".into()))
        );
        q.mark_failed("apr-x", "network timeout".into());
        assert!(q
            .enqueue(
                "apr-x".into(),
                ApprovalActionKind::Reject,
                "h".into(),
                None,
                None,
                5_000
            )
            .is_ok());

        let pending_before = st.pending_approvals_count();
        assert!(st.apply_approval_decision("apr-gpui-0001", ApprovalActionKind::Approve));
        assert_eq!(
            st.pending_approvals_count(),
            pending_before.saturating_sub(1)
        );
    }
}
