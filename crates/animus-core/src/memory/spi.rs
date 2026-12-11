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

pub const MAX_DEREF_BYTES: usize = 16_384;
pub const DEFAULT_SESSION_FRAME_MAX_BYTES: usize = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryProviderHealth {
    pub provider_id: String,
    pub healthy: bool,
    pub latency_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledMemoryFrame {
    pub frame: AiMemoryFrame,
    pub prefix_unchanged: bool,
    pub provider_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryQuery {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    pub limit: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<usize>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDerefInput {
    pub ref_uri: String,
    pub byte_limit: usize,
}

impl MemoryDerefInput {
    pub fn effective_byte_limit(&self) -> usize {
        self.byte_limit.clamp(1, MAX_DEREF_BYTES)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDerefBundle {
    pub ref_uri: String,
    pub content: String,
    pub byte_len: usize,
    pub truncated: bool,
    pub content_sha256: String,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryFeedbackVerdict {
    Helped,
    Ignored,
    Harmed,
}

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

#[async_trait]
pub trait MemoryProvider: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self) -> MemoryCapabilities;

    fn is_read_only(&self) -> bool {
        self.capabilities().read_only
    }

    fn max_active_rules(&self) -> Option<usize> {
        self.capabilities().max_active_rules
    }

    fn session_start_max_bytes(&self) -> Option<usize> {
        self.capabilities().session_start_max_bytes
    }

    async fn health(&self) -> Result<MemoryProviderHealth, CoreError>;

    async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError>;

    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError>;

    async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError>;

    async fn assert_learning(
        &self,
        candidate: &MemoryWriteCandidate,
    ) -> Result<MemoryWriteOutcome, CoreError>;

    async fn record_feedback(&self, input: &MemoryFeedbackInput) -> Result<(), CoreError>;
}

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
    let edge = candidate.learning_edge.as_ref().ok_or_else(|| {
        "blocked by LearningEdge gate: missing required 3-field LearningEdge".to_string()
    })?;
    edge.validate()
        .map_err(|err| format!("blocked by LearningEdge gate: {err}"))?;
    if candidate.lesson.trim().is_empty() || candidate.evidence.trim().is_empty() {
        return Err("blocked: lesson and evidence must be non-empty".to_string());
    }
    if !candidate.confidence.is_finite() {
        return Err("blocked: confidence must be finite".to_string());
    }
    Ok(())
}

fn redact_field(value: &str, total: &mut usize) -> String {
    let (redacted, count) = RedactionPipeline::redact_text(value);
    *total = total.saturating_add(count);
    redacted
}

pub fn redact_write_candidate(candidate: &MemoryWriteCandidate) -> (MemoryWriteCandidate, usize) {
    let mut total = 0usize;
    let redacted = MemoryWriteCandidate {
        title: redact_field(&candidate.title, &mut total),
        cue: redact_field(&candidate.cue, &mut total),
        lesson: redact_field(&candidate.lesson, &mut total),
        evidence: redact_field(&candidate.evidence, &mut total),
        confidence: candidate.confidence,
        cas_hash: candidate.cas_hash.clone(),
        verdict: candidate.verdict,
        learning_edge: candidate.learning_edge.as_ref().map(|edge| LearningEdge {
            failure_pattern: redact_field(&edge.failure_pattern, &mut total),
            root_cause: redact_field(&edge.root_cause, &mut total),
            splitter_rule_update: redact_field(&edge.splitter_rule_update, &mut total),
        }),
        space_id: candidate.space_id.clone(),
        tags: candidate.tags.clone(),
    };
    (redacted, total)
}

pub fn format_experience_record(c: &MemoryWriteCandidate, edge: &LearningEdge) -> MemoryRecord {
    let confidence = if c.confidence.is_finite() {
        c.confidence
    } else {
        0.0
    };
    let content = format!(
        "CUE: {}\nLESSON: {}\nEVIDENCE: {}\nCONFIDENCE: {:.2}\nCAS_HASH: {}\nLEARNING_EDGE:\n  failure_pattern: {}\n  root_cause: {}\n  splitter_rule_update: {}",
        c.cue.trim(),
        c.lesson.trim(),
        c.evidence.trim(),
        confidence,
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
        confidence,
        cas_hash: c.cas_hash.clone(),
        tags: c.tags.clone(),
        created_at: Utc::now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_edge() -> LearningEdge {
        LearningEdge {
            failure_pattern: "retry loop exhausted budget".to_string(),
            root_cause: "missing backoff cap on transient 503".to_string(),
            splitter_rule_update: "cap exponential backoff at 4 attempts".to_string(),
        }
    }

    fn valid_candidate() -> MemoryWriteCandidate {
        MemoryWriteCandidate {
            title: "Bounded retry policy".to_string(),
            cue: "transient 503 during sync".to_string(),
            lesson: "cap retries before saturating worker pool".to_string(),
            evidence: "trace-9421 showed 18 consecutive retries".to_string(),
            confidence: 0.9,
            cas_hash: Some("abc".to_string()),
            verdict: AttributionVerdict::Attributed,
            learning_edge: Some(valid_edge()),
            space_id: Some("space-core".to_string()),
            tags: vec!["resilience".to_string(), "sync".to_string()],
        }
    }

    #[test]
    fn deref_effective_byte_limit_clamps_boundaries() {
        for (raw, expected) in [
            (0usize, 1usize),
            (1, 1),
            (MAX_DEREF_BYTES, MAX_DEREF_BYTES),
            (MAX_DEREF_BYTES + 1, MAX_DEREF_BYTES),
            (usize::MAX, MAX_DEREF_BYTES),
        ] {
            let input = MemoryDerefInput {
                ref_uri: "mem://item".to_string(),
                byte_limit: raw,
            };
            assert_eq!(input.effective_byte_limit(), expected);
        }
    }

    #[test]
    fn capabilities_and_compile_input_defaults_hold_invariants() {
        let caps = MemoryCapabilities::default();
        assert!(caps.read_only);
        assert!(caps.supports_compile_context);
        assert!(caps.supports_recall);
        assert!(!caps.supports_writeback);
        assert_eq!(
            caps.session_start_max_bytes,
            Some(DEFAULT_SESSION_FRAME_MAX_BYTES)
        );

        let compile = MemoryCompileInput::default();
        assert_eq!(compile.max_bytes, DEFAULT_SESSION_FRAME_MAX_BYTES);
        assert!(compile.identity_slots.is_empty());
    }

    #[test]
    fn writeback_gate_accepts_valid_and_rejects_invalid_candidates() {
        assert_eq!(validate_writeback_gate(&valid_candidate()), Ok(()));

        let mut confounded = valid_candidate();
        confounded.verdict = AttributionVerdict::Confounded;
        assert!(validate_writeback_gate(&confounded)
            .unwrap_err()
            .contains("confounded"));

        let mut no_entry = valid_candidate();
        no_entry.verdict = AttributionVerdict::NoEntry;
        assert!(validate_writeback_gate(&no_entry)
            .unwrap_err()
            .contains("no_entry"));

        let mut no_edge = valid_candidate();
        no_edge.learning_edge = None;
        assert!(validate_writeback_gate(&no_edge)
            .unwrap_err()
            .contains("LearningEdge"));

        for blank in ["", "   ", "\t\n"] {
            let mut bad_edge = valid_candidate();
            bad_edge.learning_edge = Some(LearningEdge {
                failure_pattern: blank.to_string(),
                ..valid_edge()
            });
            assert!(validate_writeback_gate(&bad_edge)
                .unwrap_err()
                .contains("LearningEdge"));

            let mut bad_lesson = valid_candidate();
            bad_lesson.lesson = blank.to_string();
            assert!(validate_writeback_gate(&bad_lesson)
                .unwrap_err()
                .contains("lesson and evidence"));

            let mut bad_evidence = valid_candidate();
            bad_evidence.evidence = blank.to_string();
            assert!(validate_writeback_gate(&bad_evidence)
                .unwrap_err()
                .contains("lesson and evidence"));
        }

        for non_finite in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut bad_conf = valid_candidate();
            bad_conf.confidence = non_finite;
            assert!(validate_writeback_gate(&bad_conf)
                .unwrap_err()
                .contains("finite"));
        }
    }

    #[test]
    fn redact_write_candidate_preserves_clean_and_scrubs_secrets() {
        let clean = valid_candidate();
        let (same, count) = redact_write_candidate(&clean);
        assert_eq!(count, 0);
        assert_eq!(same, clean);

        let token_a = ["sk", "ant", "api03", "1234567890abcdef1234567890abcdef"].join("-");
        let token_b = ["ghp", "1234567890abcdef1234567890abcdef1234"].join("_");
        let jwt = [
            "eyJhbGciOiJIUzI1NiJ9",
            "eyJzdWIiOiJ0ZXN0In0",
            "sig1234567890abcd",
        ]
        .join(".");

        let dirty = MemoryWriteCandidate {
            title: format!("incident {token_a}"),
            cue: format!("header {jwt}"),
            lesson: format!("never log {token_b}"),
            evidence: format!("dump {token_a} {token_b}"),
            learning_edge: Some(LearningEdge {
                failure_pattern: format!("leaked {jwt}"),
                root_cause: format!("unfiltered {token_b}"),
                splitter_rule_update: format!("block {token_a}"),
            }),
            ..valid_candidate()
        };
        let (redacted, redactions) = redact_write_candidate(&dirty);
        assert_eq!(redactions, 8);
        let edge = redacted.learning_edge.as_ref().expect("edge preserved");
        for field in [
            &redacted.title,
            &redacted.cue,
            &redacted.lesson,
            &redacted.evidence,
            &edge.failure_pattern,
            &edge.root_cause,
            &edge.splitter_rule_update,
        ] {
            assert!(!field.contains(&token_a));
            assert!(!field.contains(&token_b));
            assert!(!field.contains(&jwt));
        }

        let no_edge_dirty = MemoryWriteCandidate {
            title: format!("title {token_a}"),
            learning_edge: None,
            ..valid_candidate()
        };
        let (redacted_no_edge, no_edge_count) = redact_write_candidate(&no_edge_dirty);
        assert!(no_edge_count >= 1);
        assert!(redacted_no_edge.learning_edge.is_none());
        assert!(!redacted_no_edge.title.contains(&token_a));
    }

    #[test]
    fn format_experience_record_trims_and_sanitizes_fields() {
        let edge = LearningEdge {
            failure_pattern: "  pattern  ".to_string(),
            root_cause: "\nroot\t".to_string(),
            splitter_rule_update: " rule ".to_string(),
        };
        let mut candidate = MemoryWriteCandidate {
            cue: "  cue line \n".to_string(),
            lesson: "\tlesson line  ".to_string(),
            evidence: " evidence line ".to_string(),
            cas_hash: None,
            confidence: f64::NAN,
            ..valid_candidate()
        };
        let rec_none = format_experience_record(&candidate, &edge);
        assert_eq!(rec_none.confidence, 0.0);
        assert!(rec_none.content.contains("CAS_HASH: none"));
        assert!(rec_none.content.contains(
            "CUE: cue line\nLESSON: lesson line\nEVIDENCE: evidence line\nCONFIDENCE: 0.00"
        ));
        assert!(rec_none.content.contains(
            "  failure_pattern: pattern\n  root_cause: root\n  splitter_rule_update: rule"
        ));

        candidate.cas_hash = Some("abc".to_string());
        candidate.confidence = 0.75;
        let rec_some = format_experience_record(&candidate, &edge);
        assert!(rec_some.content.contains("CAS_HASH: abc"));
        assert!(rec_some.content.contains("CONFIDENCE: 0.75"));
    }

    #[test]
    fn serde_roundtrips_and_default_confidence() {
        for (verdict, expected) in [
            (MemoryFeedbackVerdict::Helped, "\"helped\""),
            (MemoryFeedbackVerdict::Ignored, "\"ignored\""),
            (MemoryFeedbackVerdict::Harmed, "\"harmed\""),
        ] {
            let encoded = serde_json::to_string(&verdict).expect("serialize verdict");
            assert_eq!(encoded, expected);
            let decoded: MemoryFeedbackVerdict =
                serde_json::from_str(&encoded).expect("deserialize verdict");
            assert_eq!(decoded, verdict);
        }

        let fb = MemoryFeedbackInput {
            record_id: "rec-1".to_string(),
            verdict: MemoryFeedbackVerdict::Helped,
            reason: Some("ok".to_string()),
            session_id: Some("sess-1".to_string()),
        };
        let fb_val = serde_json::to_value(&fb).expect("serialize feedback");
        assert_eq!(
            fb_val.get("recordId").and_then(|v| v.as_str()),
            Some("rec-1")
        );
        assert_eq!(
            fb_val.get("sessionId").and_then(|v| v.as_str()),
            Some("sess-1")
        );
        let fb_roundtrip: MemoryFeedbackInput =
            serde_json::from_value(fb_val).expect("deserialize feedback");
        assert_eq!(fb_roundtrip, fb);

        let rec = format_experience_record(&valid_candidate(), &valid_edge());
        let mut rec_val = serde_json::to_value(&rec).expect("serialize record");
        rec_val
            .as_object_mut()
            .expect("object")
            .remove("confidence");
        let defaulted: MemoryRecord =
            serde_json::from_value(rec_val).expect("deserialize default confidence");
        assert!((defaulted.confidence - 0.8).abs() < 1e-9);
    }
}
