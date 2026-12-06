//! Layer 1 zero-dependency fallback [`SessionFrameProvider`].
//!
//! Carries only `IdentityInvariant` + `ActiveGoal` + optional `.animus/working_context.md`
//! under a strict `<= 3 KiB` byte ceiling with zero network or SQLite dependencies.

use std::path::PathBuf;

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{AttentionFrameSlot, MemorySlotKind};
use async_trait::async_trait;

use crate::ai_memory::{build_active_goal_slot, compile_attention_frame};
use crate::error::CoreError;
use crate::memory::spi::{
    validate_writeback_gate, CompiledMemoryFrame, MemoryCapabilities, MemoryCompileInput,
    MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput, MemoryProvider, MemoryProviderHealth,
    MemoryQuery, MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome,
    DEFAULT_SESSION_FRAME_MAX_BYTES,
};

/// Canonical URI for dereferencing `.animus/working_context.md` via [`SessionFrameProvider`].
pub const WORKING_CONTEXT_REF_URI: &str = "session://working-context";

/// Lightweight Layer 1 fallback [`MemoryProvider`] with zero network or SQLite dependencies.
#[derive(Debug, Clone)]
pub struct SessionFrameProvider {
    provider_id: String,
    default_identity_slots: Vec<AttentionFrameSlot>,
    default_workspace_root: Option<PathBuf>,
    max_bytes: usize,
}

impl Default for SessionFrameProvider {
    fn default() -> Self {
        Self::new(Vec::new(), None)
    }
}

impl SessionFrameProvider {
    /// Creates a zero-dependency [`SessionFrameProvider`] capped at `<= 3 KiB`.
    pub fn new(
        default_identity_slots: Vec<AttentionFrameSlot>,
        default_workspace_root: Option<PathBuf>,
    ) -> Self {
        Self {
            provider_id: "session-frame-fallback".to_string(),
            default_identity_slots,
            default_workspace_root,
            max_bytes: DEFAULT_SESSION_FRAME_MAX_BYTES,
        }
    }

    /// Overrides the frame byte cap (always clamped to `1..=DEFAULT_SESSION_FRAME_MAX_BYTES`).
    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes.clamp(1, DEFAULT_SESSION_FRAME_MAX_BYTES);
        self
    }

    /// Resolves `<workspace>/.animus/working_context.md` if a workspace root is configured.
    fn resolve_working_context_path(&self, override_root: Option<&PathBuf>) -> Option<PathBuf> {
        override_root
            .or(self.default_workspace_root.as_ref())
            .map(|root| root.join(".animus").join("working_context.md"))
    }
}

#[async_trait]
impl MemoryProvider for SessionFrameProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn capabilities(&self) -> MemoryCapabilities {
        MemoryCapabilities {
            supports_compile_context: true,
            supports_recall: false,
            supports_deref: true,
            supports_writeback: false,
            supports_feedback: false,
            read_only: true,
            max_active_rules: None,
            session_start_max_bytes: Some(self.max_bytes),
        }
    }

    async fn health(&self) -> Result<MemoryProviderHealth, CoreError> {
        Ok(MemoryProviderHealth {
            provider_id: self.provider_id.clone(),
            healthy: true,
            latency_ms: 0,
            detail: Some("zero-dependency Layer 1 session frame fallback".to_string()),
        })
    }

    async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError> {
        let budget = input
            .max_bytes
            .min(self.max_bytes)
            .clamp(1, DEFAULT_SESSION_FRAME_MAX_BYTES);

        let mut candidates = if input.identity_slots.is_empty() {
            self.default_identity_slots.clone()
        } else {
            input.identity_slots.clone()
        };

        if let Some(goal) = input
            .active_goal
            .as_deref()
            .filter(|g| !g.trim().is_empty())
        {
            candidates.push(build_active_goal_slot(
                "slot-active-goal",
                goal.trim(),
                95,
                Some("session://active-goal".to_string()),
            ));
        }

        if let Some(wc_path) = self.resolve_working_context_path(input.workspace_root.as_ref()) {
            if let Ok(raw) = tokio::fs::read_to_string(&wc_path).await {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    let bounded = truncate_utf8_bytes(trimmed, budget.min(1024)).to_string();
                    let byte_len = bounded.len();
                    candidates.push(AttentionFrameSlot {
                        slot_id: "slot-working-context".to_string(),
                        kind: MemorySlotKind::RecentOutcome,
                        priority: 80,
                        utility_score: 0.9,
                        byte_len,
                        stable_prefix: false,
                        content: bounded,
                        source_ref: Some(WORKING_CONTEXT_REF_URI.to_string()),
                    });
                }
            }
        }

        let frame = compile_attention_frame(candidates, budget);
        if !frame.validate_budget() {
            return Err(CoreError::BudgetExceeded {
                actual_bytes: frame.used_bytes,
                max_bytes: frame.max_bytes,
            });
        }

        let prefix_unchanged = input
            .known_prefix_hash
            .as_deref()
            .is_some_and(|known| known == frame.prefix_hash);

        Ok(CompiledMemoryFrame {
            frame,
            prefix_unchanged,
            provider_id: self.provider_id.clone(),
        })
    }

    async fn recall(&self, _query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        Ok(Vec::new())
    }

    async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError> {
        if input.ref_uri != WORKING_CONTEXT_REF_URI {
            return Err(CoreError::MemoryError(format!(
                "session frame fallback cannot deref unknown URI '{}'",
                input.ref_uri
            )));
        }

        let Some(wc_path) = self.resolve_working_context_path(None) else {
            return Err(CoreError::MemoryError(
                "session frame fallback has no workspace_root configured for working_context.md"
                    .to_string(),
            ));
        };

        let raw = tokio::fs::read_to_string(&wc_path).await.map_err(|err| {
            CoreError::MemoryError(format!("failed to read working context for deref: {err}"))
        })?;
        let limit = input.effective_byte_limit();
        let truncated = raw.len() > limit;
        let content = truncate_utf8_bytes(&raw, limit).to_string();
        let byte_len = content.len();
        let content_sha256 = sha256_hex(content.as_bytes());

        Ok(MemoryDerefBundle {
            ref_uri: input.ref_uri.clone(),
            content,
            byte_len,
            truncated,
            content_sha256,
        })
    }

    async fn assert_learning(
        &self,
        candidate: &MemoryWriteCandidate,
    ) -> Result<MemoryWriteOutcome, CoreError> {
        if let Err(reason) = validate_writeback_gate(candidate) {
            return Ok(MemoryWriteOutcome::Blocked {
                provider_id: self.provider_id.clone(),
                reason,
            });
        }
        Ok(MemoryWriteOutcome::SkippedReadOnly {
            provider_id: self.provider_id.clone(),
        })
    }

    async fn record_feedback(&self, _input: &MemoryFeedbackInput) -> Result<(), CoreError> {
        Ok(())
    }
}
