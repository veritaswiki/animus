//! First-class default [`NormaMemoryProvider`] implementing the 6-primitive [`MemoryProvider`]
//! SPI against Norma HTTP `/v1/*` and Streamable HTTP `/mcp`.

use std::time::Instant;

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    AttentionFrameSlot, AttributionVerdict, MemoryProviderConfig, MemorySlotKind,
    VarlockProxyConfig,
};
use async_trait::async_trait;

use crate::ai_memory::{build_active_goal_slot, compile_attention_frame};
use crate::error::CoreError;
use crate::memory::norma_client::{
    build_config_from_provider, matches_norma_config, parse_recall_hits, NormaHttpTransport,
};
use crate::memory::spi::{
    validate_writeback_gate, CompiledMemoryFrame, MemoryCapabilities, MemoryCompileInput,
    MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput, MemoryFeedbackVerdict,
    MemoryProvider, MemoryProviderHealth, MemoryQuery, MemoryRecord, MemoryWriteCandidate,
    MemoryWriteOutcome, DEFAULT_SESSION_FRAME_MAX_BYTES,
};
use crate::secret_proxy::SecretStore;

pub use crate::memory::norma_client::NormaProviderConfig;

/// First-class Norma [`MemoryProvider`] with persistent HTTP keep-alive pool and lazy MCP session.
pub struct NormaMemoryProvider {
    config: NormaProviderConfig,
    transport: NormaHttpTransport,
}

impl NormaMemoryProvider {
    /// Returns `true` if `cfg` selects the first-class Norma provider.
    pub fn matches_config(cfg: &MemoryProviderConfig) -> bool {
        matches_norma_config(cfg)
    }

    /// Instantiates [`NormaMemoryProvider`] from an out-of-repo [`MemoryProviderConfig`].
    pub fn from_config(
        cfg: &MemoryProviderConfig,
        varlock_cfg: &VarlockProxyConfig,
        secret_store: &SecretStore,
    ) -> Result<Self, CoreError> {
        let norma_cfg = build_config_from_provider(cfg, varlock_cfg, secret_store)?;
        Self::new(norma_cfg)
    }

    /// Builds a [`NormaMemoryProvider`] with persistent HTTP/1.1 keep-alive connection pool.
    pub fn new(config: NormaProviderConfig) -> Result<Self, CoreError> {
        let transport = NormaHttpTransport::new(&config)?;
        Ok(Self { config, transport })
    }

    /// Returns the currently cached Streamable HTTP `Mcp-Session-Id`, if initialized.
    pub async fn current_mcp_session_id(&self) -> Option<String> {
        self.transport.current_mcp_session_id().await
    }
}

#[async_trait]
impl MemoryProvider for NormaMemoryProvider {
    fn id(&self) -> &str {
        &self.config.provider_id
    }

    fn capabilities(&self) -> MemoryCapabilities {
        MemoryCapabilities {
            supports_compile_context: true,
            supports_recall: true,
            supports_deref: true,
            supports_writeback: !self.config.read_only,
            supports_feedback: true,
            read_only: self.config.read_only,
            max_active_rules: self.config.max_active_rules,
            session_start_max_bytes: self
                .config
                .session_start_max_bytes
                .or(Some(DEFAULT_SESSION_FRAME_MAX_BYTES)),
        }
    }

    async fn health(&self) -> Result<MemoryProviderHealth, CoreError> {
        let started = Instant::now();
        let status = self.transport.get_healthz().await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let healthy = (200..300).contains(&status);
        Ok(MemoryProviderHealth {
            provider_id: self.config.provider_id.clone(),
            healthy,
            latency_ms,
            detail: (!healthy).then(|| format!("HTTP {status}")),
        })
    }

    async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError> {
        let budget = self
            .config
            .session_start_max_bytes
            .map(|c| input.max_bytes.min(c))
            .unwrap_or(input.max_bytes)
            .max(1);
        let payload = serde_json::json!({
            "space_id": self.config.space_id,
            "query": input.task_hint.as_deref().or(input.active_goal.as_deref()).unwrap_or(""),
            "budget_tokens": (budget / 4).max(128),
            "known_prefix_hash": input.known_prefix_hash,
        });
        let body = self
            .transport
            .post_json(
                "/v1/compile",
                "compile",
                self.transport.read_timeout,
                &payload,
            )
            .await?;

        let prefix_unchanged = body
            .get("prefix_unchanged")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut candidates = input.identity_slots.clone();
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
        let rendered = body
            .get("rendered_text")
            .or_else(|| body.get("context"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !rendered.is_empty() {
            let content = truncate_utf8_bytes(rendered, budget.min(1536)).to_string();
            let byte_len = content.len();
            candidates.push(AttentionFrameSlot {
                slot_id: "slot-norma-compiled".to_string(),
                kind: MemorySlotKind::FederatedRecall,
                priority: 85,
                utility_score: 0.95,
                byte_len,
                stable_prefix: false,
                content,
                source_ref: Some(format!("norma://space/{}", self.config.space_id)),
            });
        }

        let mut frame = compile_attention_frame(candidates, budget);
        if let Some(norma_hash) = body
            .get("prefix_hash")
            .and_then(|v| v.as_str())
            .filter(|h| !h.is_empty())
        {
            frame.prefix_hash = norma_hash.to_string();
        }
        Ok(CompiledMemoryFrame {
            frame,
            prefix_unchanged,
            provider_id: self.config.provider_id.clone(),
        })
    }

    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        let space = query.space_id.as_deref().unwrap_or(&self.config.space_id);
        let limit = self
            .config
            .max_active_rules
            .map(|c| query.limit.min(c))
            .unwrap_or(query.limit);
        let payload = serde_json::json!({
            "space_id": space,
            "query": query.text,
            "limit": limit,
        });
        let body = self
            .transport
            .post_json(
                "/v1/recall",
                "recall",
                self.transport.read_timeout,
                &payload,
            )
            .await?;
        Ok(parse_recall_hits(&body, space, limit))
    }

    async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError> {
        let limit = input.effective_byte_limit();
        let (atom_ids, blob_ids) = if let Some(bid) = input.ref_uri.strip_prefix("norma://blob/") {
            (Vec::new(), vec![bid.to_string()])
        } else {
            let aid = input
                .ref_uri
                .strip_prefix("norma://atom/")
                .unwrap_or(&input.ref_uri)
                .to_string();
            (vec![aid], Vec::new())
        };
        let payload = serde_json::json!({
            "space_id": self.config.space_id,
            "atom_ids": atom_ids,
            "blob_ids": blob_ids,
            "byte_limit": limit,
        });
        let body = self
            .transport
            .post_json("/v1/deref", "deref", self.transport.read_timeout, &payload)
            .await?;
        let raw = serde_json::to_string(&body).unwrap_or_default();
        let truncated = body
            .get("truncated")
            .and_then(|v| v.as_bool())
            .unwrap_or(raw.len() > limit);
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
                provider_id: self.config.provider_id.clone(),
                reason,
            });
        }
        if self.config.read_only {
            return Ok(MemoryWriteOutcome::SkippedReadOnly {
                provider_id: self.config.provider_id.clone(),
            });
        }
        let Some(ref edge) = candidate.learning_edge else {
            return Ok(MemoryWriteOutcome::Blocked {
                provider_id: self.config.provider_id.clone(),
                reason: "missing required 3-field LearningEdge".to_string(),
            });
        };
        let verdict_str = match candidate.verdict {
            AttributionVerdict::Attributed => "attributed",
            AttributionVerdict::Confounded => "confounded",
            AttributionVerdict::NoEntry => "no_entry",
        };
        let space = candidate
            .space_id
            .as_deref()
            .unwrap_or(&self.config.space_id);
        let args = serde_json::json!({
            "space_id": space,
            "kind": "guard",
            "target": candidate.cue.trim(),
            "polarity": "forbid",
            "rule": candidate.lesson.trim(),
            "redirect": edge.splitter_rule_update.trim(),
            "witness_kind": "tool_receipt",
            "evidence_ref": candidate.evidence.trim(),
            "attribution_verdict": verdict_str,
            "learning_failure_pattern": edge.failure_pattern.trim(),
            "learning_root_cause": edge.root_cause.trim(),
            "learning_splitter_rule_update": edge.splitter_rule_update.trim(),
        });
        let resp = self.transport.call_mcp_tool("mem_assert", args).await?;
        let record_id = resp
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("atom_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("norma-asserted")
            .to_string();
        Ok(MemoryWriteOutcome::Written {
            provider_id: self.config.provider_id.clone(),
            record_id,
        })
    }

    async fn record_feedback(&self, input: &MemoryFeedbackInput) -> Result<(), CoreError> {
        let verdict = match input.verdict {
            MemoryFeedbackVerdict::Helped => "helped",
            MemoryFeedbackVerdict::Ignored => "unused",
            MemoryFeedbackVerdict::Harmed => "harmed",
        };
        let args = serde_json::json!({
            "frame_id": input.record_id,
            "verdict": verdict,
            "evidence_ref": input.reason.as_deref().unwrap_or(""),
        });
        let _ = self.transport.call_mcp_tool("mem_feedback", args).await?;
        Ok(())
    }
}
