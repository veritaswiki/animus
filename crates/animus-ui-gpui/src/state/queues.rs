//! Coyote-Time optimistic approval decision queue and bounded FIFO toast queue.

pub const DEFAULT_COYOTE_WINDOW_MS: u64 = 3_500;
pub const MAX_VISIBLE_TOASTS: usize = 3;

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
