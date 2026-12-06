//! Explicit state machines, Coyote-Time optimistic approval queue, inline
//! confirmation flows, and top-level headless workbench state.

mod queues;
mod snapshot;
mod stream;
mod types;
mod workbench;

#[cfg(test)]
mod state_test;

pub use queues::{
    ApprovalActionKind, OptimisticDecision, OptimisticDecisionQueue, QueueError,
    QueuedDecisionStatus, ToastItem, ToastQueue, ToastSeverity, DEFAULT_COYOTE_WINDOW_MS,
    MAX_VISIBLE_TOASTS,
};
pub use snapshot::{
    DagWaveNode, LatencyPercentiles, SessionStreamView, VerifiedAuditRow, VisualAuditSummary,
    WorkspaceSnapshot,
};
pub use types::{
    ActiveTransportKind, ActiveView, ConnectionState, InlineConfirmAction, InspectorTarget,
    MemoryLayerTab,
};
pub use workbench::WorkbenchState;
