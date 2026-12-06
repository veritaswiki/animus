//! 6-primitive async [`MemoryProvider`] Service Provider Interface (SPI),
//! mandatory `AttributionVerdict::Attributed` + 3-field [`LearningEdge`] writeback gate,
//! and sensitive-token redaction pre-filter.

use std::path::PathBuf;

use animus_protocol::security::RedactionPipeline;
use animus_protocol::{
    AiMemoryFrame, AttentionFrameSlot, AttributionVerdict, LearningEdge,
    DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Hard upper bound for [`MemoryProvider::deref`] payload size (`16 KiB`).
pub const MAX_DEREF_BYTES: usize = 16_384;

/// Default hard byte ceiling for Layer 1 [`crate::memory::SessionFrameProvider`] (`3 KiB`).
pub const DEFAULT_SESSION_FRAME_MAX_BYTES: usize = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES;

/// Declares the capabilities and safety budgets of a [`MemoryProvider`] implementation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCapabilities {
    pub supports_compile_context: bool,
    pub supports_recall: bool,
    pub supports_deref: bool,
    pub supports_writeback: bool,
    pub supports_feedback: bool,
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_active_rules: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_start_max_bytes: Option<usize>,
}

impl Default for MemoryCapabilities {
    fn default() -> Self {
        Self {
            supports_compile_context: true,
            supports_recall: true,
            supports_deref: false,
            supports_writeback: false,
            supports_feedback: false,
            read_only: true,
            max_active_rules: None,
            session_start_max_bytes: Some(DEFAULT_SESSION_FRAME_MAX_BYTES),
        }
    }
}

/// Health probe outcome returned by [`MemoryProvider::health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryProviderHealth {
    pub provider_id: String,
    pub healthy: bool,
    pub latency_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Input to [`MemoryProvider::compile_context`] supporting KV-cache `known_prefix_hash`
/// short-circuiting and hard byte budgeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCompileInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_goal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_hint: Option<String>,
    pub max_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_prefix_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<PathBuf>,
    #[serde(default)]
    pub identity_slots: Vec<AttentionFrameSlot>,
}

impl Default for MemoryCompileInput {
    fn default() -> Self {
        Self {
            active_goal: None,
            task_hint: None,
            max_bytes: DEFAULT_SESSION_FRAME_MAX_BYTES,
            known_prefix_hash: None,
            workspace_root: None,
            identity_slots: Vec::new(),
        }
    }
}

/// Compiled attention frame returned by [`MemoryProvider::compile_context`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledMemoryFrame {
    pub frame: AiMemoryFrame,
    /// `true` when `frame.prefix_hash` matched `input.known_prefix_hash` (KV-cache hit).
    pub prefix_unchanged: bool,
    pub provider_id: String,
}

/// Query issued to [`MemoryProvider::recall`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryQuery {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    pub limit: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<usize>,
}

/// Normalized memory record recalled from or written to a [`MemoryProvider`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub id: String,
    pub title: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas_hash: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
}

fn default_confidence() -> f64 {
    0.8
}

/// Input to [`MemoryProvider::deref`] with hard `<= 16 KiB` clamping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDerefInput {
    pub ref_uri: String,
    pub byte_limit: usize,
}

impl MemoryDerefInput {
    /// Returns the effective byte limit clamped strictly into `1..=MAX_DEREF_BYTES` (`16 KiB`).
    pub fn effective_byte_limit(&self) -> usize {
        self.byte_limit.clamp(1, MAX_DEREF_BYTES)
    }
}

/// Bounded dereferenced memory artifact returned by [`MemoryProvider::deref`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDerefBundle {
    pub ref_uri: String,
    pub content: String,
    pub byte_len: usize,
    pub truncated: bool,
    pub content_sha256: String,
}

/// Candidate experience/rule writeback that MUST pass both causal attribution (`Attributed` only;
/// `Confounded` and `NoEntry` blocked) and 3-field [`LearningEdge`] validation before reaching any
/// external memory backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryWriteCandidate {
    pub title: String,
    pub cue: String,
    pub lesson: String,
    pub evidence: String,
    pub confidence: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas_hash: Option<String>,
    pub verdict: AttributionVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_edge: Option<LearningEdge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Outcome of a gated memory writeback attempt for a single provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryWriteOutcome {
    Written {
        provider_id: String,
        record_id: String,
    },
    Blocked {
        provider_id: String,
        reason: String,
    },
    SkippedReadOnly {
        provider_id: String,
    },
}

/// Feedback signal recorded against a previously recalled memory record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryFeedbackVerdict {
    Helped,
    Ignored,
    Harmed,
}

/// Input to [`MemoryProvider::record_feedback`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFeedbackInput {
    pub record_id: String,
    pub verdict: MemoryFeedbackVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Pluggable 6-primitive async memory provider SPI.
#[async_trait]
pub trait MemoryProvider: Send + Sync {
    /// Unique identifier declared in the user's out-of-repo `config.toml` or built-in fallback.
    fn id(&self) -> &str;

    /// Declares supported primitives and budget caps.
    fn capabilities(&self) -> MemoryCapabilities;

    /// Returns `true` if this provider must never receive writeback mutations.
    fn is_read_only(&self) -> bool {
        self.capabilities().read_only
    }

    /// Optional active-rule cap configured for this provider (e.g. `<= 15`).
    fn max_active_rules(&self) -> Option<usize> {
        self.capabilities().max_active_rules
    }

    /// Optional session-start byte budget configured for this provider (e.g. `3072` / `6000`).
    fn session_start_max_bytes(&self) -> Option<usize> {
        self.capabilities().session_start_max_bytes
    }

    /// Primitive 1: Checks whether the backing service is healthy and reachable.
    async fn health(&self) -> Result<MemoryProviderHealth, CoreError>;

    /// Primitive 2: Compiles a KV-cache-stable attention frame respecting `known_prefix_hash`.
    async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError>;

    /// Primitive 3: Recalls relevant memories matching `query`.
    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError>;

    /// Primitive 4: Dereferences a memory URI clamped strictly to `<= 16 KiB`.
    async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError>;

    /// Primitive 5: Persists a gated learning candidate (`Attributed` + 3-field `LearningEdge`).
    async fn assert_learning(
        &self,
        candidate: &MemoryWriteCandidate,
    ) -> Result<MemoryWriteOutcome, CoreError>;

    /// Primitive 6: Records utility feedback (`helped` / `ignored` / `harmed`) for a record.
    async fn record_feedback(&self, input: &MemoryFeedbackInput) -> Result<(), CoreError>;
}

/// Validates the mandatory `NO_ENTRY` / `Confounded` + 3-field [`LearningEdge`] writeback gate.
pub fn validate_writeback_gate(candidate: &MemoryWriteCandidate) -> Result<(), String> {
    match candidate.verdict {
        AttributionVerdict::Attributed => {}
        AttributionVerdict::Confounded => {
            return Err("blocked by attribution gate: verdict is 'confounded'".to_string());
        }
        AttributionVerdict::NoEntry => {
            return Err("blocked by attribution gate: verdict is 'no_entry'".to_string());
        }
    }

    let Some(ref edge) = candidate.learning_edge else {
        return Err(
            "blocked by LearningEdge gate: missing required 3-field LearningEdge".to_string(),
        );
    };
    if let Err(err) = edge.validate() {
        return Err(format!("blocked by LearningEdge gate: {err}"));
    }

    if candidate.lesson.trim().is_empty() || candidate.evidence.trim().is_empty() {
        return Err("blocked: lesson and evidence must be non-empty".to_string());
    }

    Ok(())
}

/// Scrubs all sensitive tokens across every text field of `candidate` via
/// [`RedactionPipeline::redact_text`] before outbound persistence.
pub fn redact_write_candidate(candidate: &MemoryWriteCandidate) -> (MemoryWriteCandidate, usize) {
    let mut total_redactions = 0usize;
    let (title, n) = RedactionPipeline::redact_text(&candidate.title);
    total_redactions = total_redactions.saturating_add(n);
    let (cue, n) = RedactionPipeline::redact_text(&candidate.cue);
    total_redactions = total_redactions.saturating_add(n);
    let (lesson, n) = RedactionPipeline::redact_text(&candidate.lesson);
    total_redactions = total_redactions.saturating_add(n);
    let (evidence, n) = RedactionPipeline::redact_text(&candidate.evidence);
    total_redactions = total_redactions.saturating_add(n);

    let learning_edge = candidate.learning_edge.as_ref().map(|edge| {
        let (fp, n1) = RedactionPipeline::redact_text(&edge.failure_pattern);
        let (rc, n2) = RedactionPipeline::redact_text(&edge.root_cause);
        let (sr, n3) = RedactionPipeline::redact_text(&edge.splitter_rule_update);
        total_redactions = total_redactions
            .saturating_add(n1)
            .saturating_add(n2)
            .saturating_add(n3);
        LearningEdge {
            failure_pattern: fp,
            root_cause: rc,
            splitter_rule_update: sr,
        }
    });

    (
        MemoryWriteCandidate {
            title,
            cue,
            lesson,
            evidence,
            confidence: candidate.confidence,
            cas_hash: candidate.cas_hash.clone(),
            verdict: candidate.verdict,
            learning_edge,
            space_id: candidate.space_id.clone(),
            tags: candidate.tags.clone(),
        },
        total_redactions,
    )
}

/// Formats a validated [`MemoryWriteCandidate`] and its [`LearningEdge`] into a [`MemoryRecord`].
pub fn format_experience_record(c: &MemoryWriteCandidate, edge: &LearningEdge) -> MemoryRecord {
    let content = format!(
        "CUE: {}\nLESSON: {}\nEVIDENCE: {}\nCONFIDENCE: {:.2}\nCAS_HASH: {}\nLEARNING_EDGE:\n  failure_pattern: {}\n  root_cause: {}\n  splitter_rule_update: {}",
        c.cue.trim(),
        c.lesson.trim(),
        c.evidence.trim(),
        c.confidence,
        c.cas_hash.as_deref().unwrap_or("none"),
        edge.failure_pattern.trim(),
        edge.root_cause.trim(),
        edge.splitter_rule_update.trim(),
    );
    MemoryRecord {
        id: String::new(),
        title: c.title.clone(),
        content,
        space_id: c.space_id.clone(),
        confidence: c.confidence,
        cas_hash: c.cas_hash.clone(),
        tags: c.tags.clone(),
        created_at: Utc::now(),
    }
}
