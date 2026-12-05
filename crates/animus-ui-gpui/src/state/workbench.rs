//! Top-level headless workbench state (`WorkbenchState`) and operator mutations.

use animus_protocol::{
    Channel, LocusCapabilityMask, LocusRole, NoemaLocusDescriptor, UiThemeMode, ANIMUS_VERSION,
};
use chrono::Utc;

use crate::client::ApprovalStatusDto;

use super::queues::{ApprovalActionKind, OptimisticDecisionQueue, ToastQueue, ToastSeverity};
use super::snapshot::WorkspaceSnapshot;
use super::types::{
    ActiveTransportKind, ActiveView, ConnectionState, InlineConfirmAction, InspectorTarget,
    MemoryLayerTab,
};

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
