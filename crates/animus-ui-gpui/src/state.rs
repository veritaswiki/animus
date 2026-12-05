//! Explicit state machines, Coyote-Time optimistic approval queue, inline
//! confirmation flows, and top-level headless workbench state.

use std::collections::BTreeMap;

use animus_protocol::{
    AiMemoryFrame, ApprovalLane, CardSchema, Channel, DagNodeKind, DagNodeState, HealthResponse,
    LearningEdge, LocusCapabilityMask, LocusRole, MemoryGraphResponse, MeshHostsResponse,
    NoemaLocusDescriptor, NoemaTopologyResponse, OpsStatusResponse, SelfImproveResponse,
    ToolActivityStep, UiPreferences, UiThemeMode, UnitReworkTicket, ANIMUS_VERSION,
};
use chrono::Utc;

use crate::client::{
    ApprovalRecordDto, ApprovalStatusDto, DaemonMetricsDto, SessionRecordDto, WorkspaceChangesDto,
};
use crate::demo_snapshot::DemoSnapshot;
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
    Reconnecting {
        channel: Channel,
        attempt: u32,
        next_retry_ms: u64,
        last_error: String,
    },
    OfflineDemo {
        channel: Channel,
        reason: String,
    },
}

impl ConnectionState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Connecting { .. } => "Connecting",
            Self::Connected { .. } => "Live",
            Self::Reconnecting { .. } => "Reconnecting",
            Self::OfflineDemo { .. } => "Offline Demo",
        }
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

/// Game-Feel micro-feedback timing constants (Hitstop + Impact Frame + Coyote-Time).
pub const DEFAULT_HITSTOP_MS: u64 = 48;
pub const DEFAULT_IMPACT_FRAME_MS: u64 = 120;

/// Deterministic Game-Feel feedback state for high-stakes actions (Approve/Reject/Mitosis/Spawn).
///
/// Honors reduced-motion preferences by collapsing timed animations to instant state changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedbackFxState {
    pub hitstop_until_ms: u64,
    pub impact_until_ms: u64,
    pub impact_target_id: Option<String>,
    pub reduced_motion: bool,
}

impl FeedbackFxState {
    /// Triggers a crisp 48ms hitstop + 120ms high-contrast impact frame on `target_id`.
    pub fn trigger_impact(&mut self, target_id: impl Into<String>, now_ms: u64) {
        self.impact_target_id = Some(target_id.into());
        if self.reduced_motion {
            self.hitstop_until_ms = now_ms;
            self.impact_until_ms = now_ms;
        } else {
            self.hitstop_until_ms = now_ms.saturating_add(DEFAULT_HITSTOP_MS);
            self.impact_until_ms = now_ms.saturating_add(DEFAULT_IMPACT_FRAME_MS);
        }
    }

    /// Returns `true` while the UI is in the brief 48ms confirmation hitstop lock.
    pub const fn is_in_hitstop(&self, now_ms: u64) -> bool {
        !self.reduced_motion && now_ms < self.hitstop_until_ms
    }

    /// Returns `true` while `target_id` should display the high-contrast impact frame.
    pub fn is_impact_active(&self, target_id: &str, now_ms: u64) -> bool {
        !self.reduced_motion
            && now_ms < self.impact_until_ms
            && self.impact_target_id.as_deref() == Some(target_id)
    }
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

/// Unified workspace snapshot shared identically between live daemon mode and
/// offline graceful-degradation demo mode.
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
    pub demo_cards: Vec<CardSchema>,
    pub audit_rows: Vec<VerifiedAuditRow>,
    pub latency: LatencyPercentiles,
    pub local_auth_required: bool,
    pub device_key_id: String,
    pub redaction_env_rules: usize,
    pub varlock_enabled: bool,
    pub varlock_routes: usize,
}

/// Top-level headless workbench state (100% unit-testable without GPU).
#[derive(Debug, Clone)]
pub struct WorkbenchState {
    pub connection: ConnectionState,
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
    pub fn offline_demo(channel: Channel, reason: impl Into<String>) -> Self {
        let snapshot = DemoSnapshot::build(channel);
        let selected_session_id = snapshot.sessions.first().map(|s| s.session_id.clone());
        let selected_approval_id = snapshot
            .approvals
            .first()
            .map(|a| a.challenge.approval_id.clone());
        let selected_run_id = snapshot.self_improve.runs.first().map(|r| r.run_id.clone());
        let theme_mode = snapshot.preferences.theme;
        let inspector_visible = snapshot.preferences.inspector_visible;

        Self {
            connection: ConnectionState::OfflineDemo {
                channel,
                reason: reason.into(),
            },
            active_view: ActiveView::FieldTopology,
            memory_tab: MemoryLayerTab::L1Frame,
            inspector_target: InspectorTarget::None,
            inspector_visible,
            theme_mode,
            inline_confirm: None,
            selected_session_id,
            selected_approval_id,
            selected_run_id,
            decision_queue: OptimisticDecisionQueue::default(),
            toasts: ToastQueue::default(),
            snapshot,
        }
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
                parent_locus_id: Some(prime_id),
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
                bind_addr: Some(format!("127.0.0.1:{}", 17500 + idx)),
                uds_path: None,
                pid: Some(41_000 + idx as u32),
                ed25519_public_key_b64: "ed25519-pub-demo-key-placeholder".to_string(),
                x25519_public_key_b64: "x25519-pub-demo-key-placeholder".to_string(),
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
    use super::*;

    #[test]
    fn demo_snapshot_satisfies_protocol_invariants_across_all_6_views() {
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
        assert!(!snap.demo_cards.is_empty());
        assert_eq!(snap.demo_cards.first().map(|c| c.blocks.len()), Some(7));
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
        let mut st = WorkbenchState::offline_demo(Channel::Dev, "daemon not running");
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
