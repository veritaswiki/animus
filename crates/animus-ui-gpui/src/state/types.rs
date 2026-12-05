//! Core workbench state enums: connection lifecycle, view routing, inspector targets,
//! inline confirmation actions, and memory layer sub-tabs.

use animus_protocol::Channel;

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
