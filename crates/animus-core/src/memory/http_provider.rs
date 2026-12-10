mod transport;

#[cfg(test)]
mod http_provider_test;

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    AttentionFrameSlot, MemoryProviderConfig, MemorySlotKind, VarlockProxyConfig,
};
use async_trait::async_trait;
use url::Url;
use zeroize::Zeroizing;

pub(crate) use transport::{
    join_endpoint_path, read_bounded_json, validate_memory_base_url,
    validate_relative_endpoint_path, MAX_MEMORY_HTTP_BODY_BYTES,
};

use self::transport::bound_recall_records;
use crate::ai_memory::{build_active_goal_slot, compile_attention_frame};
use crate::error::CoreError;
use crate::memory::spi::{
    format_experience_record, validate_writeback_gate, CompiledMemoryFrame, MemoryCapabilities,
    MemoryCompileInput, MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput, MemoryProvider,
    MemoryProviderHealth, MemoryQuery, MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome,
};
use crate::secret_proxy::SecretStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMemoryDialect {
    GenericRest,
    NowledgeMemStyle,
}

impl HttpMemoryDialect {
    fn from_extra(extra: &BTreeMap<String, serde_json::Value>) -> Self {
        match extra
            .get("dialect")
            .and_then(|v| v.as_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("nowledge_mem" | "nowledge-mem" | "nmem") => Self::NowledgeMemStyle,
            _ => Self::GenericRest,
        }
    }

    fn paths(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::GenericRest => ("/health", "/recall", "/memories"),
            Self::NowledgeMemStyle => ("/health", "/api/v1/memories/search", "/api/v1/memories"),
        }
    }
}

#[derive(Clone)]
pub struct HttpMemoryProvider {
    config: MemoryProviderConfig,
    base_url: Url,
    dialect: HttpMemoryDialect,
    health_path: String,
    recall_path: String,
    write_path: String,
    deref_path: Option<String>,
    feedback_path: Option<String>,
    auth_header: Option<Zeroizing<String>>,
    http: reqwest::Client,
}

impl fmt::Debug for HttpMemoryProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpMemoryProvider")
            .field("provider_id", &self.config.id)
            .field("base_url", &self.base_url.as_str())
            .field("dialect", &self.dialect)
            .field("health_path", &self.health_path)
            .field("recall_path", &self.recall_path)
            .field("write_path", &self.write_path)
            .field("deref_path", &self.deref_path)
            .field("feedback_path", &self.feedback_path)
            .field(
                "auth_header",
                &self.auth_header.as_ref().map(|_| "[REDACTED]"),
            )
            .field("read_only", &self.config.read_only)
            .finish()
    }
}

impl HttpMemoryProvider {
    pub fn from_config(
        config: &MemoryProviderConfig,
        varlock_cfg: &VarlockProxyConfig,
        secret_store: &SecretStore,
    ) -> Result<Self, CoreError> {
        if config.endpoint.trim().is_empty() {
            return Err(CoreError::MemoryError(format!(
                "memory provider '{}' must specify an explicit out-of-repo endpoint URL",
                config.id
            )));
        }
        let base_url = validate_memory_base_url(&config.endpoint)?;
        let dialect = HttpMemoryDialect::from_extra(&config.extra);
        let (default_health, default_recall, default_write) = dialect.paths();

        let health_path =
            extra_str(&config.extra, "health_path").unwrap_or_else(|| default_health.to_string());
        let recall_path =
            extra_str(&config.extra, "recall_path").unwrap_or_else(|| default_recall.to_string());
        let write_path =
            extra_str(&config.extra, "write_path").unwrap_or_else(|| default_write.to_string());
        let deref_path = extra_str(&config.extra, "deref_path");
        let feedback_path = extra_str(&config.extra, "feedback_path");

        validate_relative_endpoint_path(&health_path)?;
        validate_relative_endpoint_path(&recall_path)?;
        validate_relative_endpoint_path(&write_path)?;
        if let Some(ref p) = deref_path {
            validate_relative_endpoint_path(p)?;
        }
        if let Some(ref p) = feedback_path {
            validate_relative_endpoint_path(p)?;
        }

        let auth_header = if let Some(raw_token) = extra_str(&config.extra, "auth_token") {
            match secret_store.resolve_placeholder(varlock_cfg, &raw_token)? {
                Some(secret) => Some(Zeroizing::new(format!(
                    "Bearer {}",
                    secret.expose_for_boundary_signing()
                ))),
                None => Some(Zeroizing::new(format!("Bearer {raw_token}"))),
            }
        } else {
            None
        };

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;

        Ok(Self {
            config: config.clone(),
            base_url,
            dialect,
            health_path,
            recall_path,
            write_path,
            deref_path,
            feedback_path,
            auth_header,
            http,
        })
    }

    pub const fn dialect(&self) -> HttpMemoryDialect {
        self.dialect
    }

    fn endpoint_url(&self, path: &str) -> Result<Url, CoreError> {
        join_endpoint_path(&self.base_url, path)
    }

    fn with_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth_header {
            Some(h) => builder.header("Authorization", h.as_str()),
            None => builder,
        }
    }
}

#[async_trait]
impl MemoryProvider for HttpMemoryProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn capabilities(&self) -> MemoryCapabilities {
        MemoryCapabilities {
            supports_compile_context: true,
            supports_recall: true,
            supports_deref: self.deref_path.is_some(),
            supports_writeback: !self.config.read_only,
            supports_feedback: self.feedback_path.is_some(),
            read_only: self.config.read_only,
            max_active_rules: self.config.max_active_rules,
            session_start_max_bytes: self.config.session_start_max_bytes,
        }
    }

    async fn health(&self) -> Result<MemoryProviderHealth, CoreError> {
        let started = Instant::now();
        let url = self.endpoint_url(&self.health_path)?;
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("health check failed: {e}")))?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let healthy = resp.status().is_success();
        Ok(MemoryProviderHealth {
            provider_id: self.config.id.clone(),
            healthy,
            latency_ms,
            detail: (!healthy).then(|| format!("HTTP {}", resp.status())),
        })
    }

    async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError> {
        let budget = match self.config.session_start_max_bytes {
            Some(cap) => input.max_bytes.min(cap),
            None => input.max_bytes,
        }
        .max(1);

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

        let query_text = input
            .task_hint
            .as_deref()
            .or(input.active_goal.as_deref())
            .unwrap_or("")
            .trim()
            .to_string();
        if !query_text.is_empty() {
            let limit = self.config.max_active_rules.unwrap_or(8);
            let records = self
                .recall(&MemoryQuery {
                    text: query_text,
                    space_id: None,
                    limit,
                    max_bytes: Some(budget),
                })
                .await?;
            for (idx, rec) in records.into_iter().enumerate() {
                let raw = format!("{}: {}", rec.title.trim(), rec.content.trim());
                let content = truncate_utf8_bytes(&raw, 360).to_string();
                let byte_len = content.len();
                let prio = 80u8.saturating_sub(u8::try_from(idx.min(20)).unwrap_or(20));
                candidates.push(AttentionFrameSlot {
                    slot_id: format!("fed-{}", rec.id),
                    kind: MemorySlotKind::FederatedRecall,
                    priority: prio,
                    utility_score: rec.confidence.clamp(0.0, 1.0),
                    byte_len,
                    stable_prefix: false,
                    content,
                    source_ref: Some(format!("memory://{}/{}", self.config.id, rec.id)),
                });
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
            provider_id: self.config.id.clone(),
        })
    }

    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        let mut effective_query = query.clone();
        if let Some(cap) = self.config.max_active_rules {
            effective_query.limit = effective_query.limit.min(cap);
        }
        let byte_budget = match (query.max_bytes, self.config.session_start_max_bytes) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        effective_query.max_bytes = byte_budget;

        let url = self.endpoint_url(&self.recall_path)?;
        let resp = self
            .with_auth(self.http.post(url).json(&effective_query))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("recall request failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(CoreError::MemoryError(format!(
                "provider '{}' recall returned HTTP {}",
                self.config.id,
                resp.status()
            )));
        }
        let body = read_bounded_json(resp, MAX_MEMORY_HTTP_BODY_BYTES, "recall").await?;

        let items_val = if body.is_array() {
            body
        } else if let Some(arr) = body
            .get("memories")
            .or_else(|| body.get("items"))
            .or_else(|| body.get("results"))
        {
            arr.clone()
        } else {
            serde_json::Value::Array(Vec::new())
        };
        let records: Vec<MemoryRecord> = serde_json::from_value(items_val)?;
        Ok(bound_recall_records(
            records,
            self.config.max_active_rules,
            byte_budget,
        ))
    }

    async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError> {
        let Some(ref deref_path) = self.deref_path else {
            return Err(CoreError::MemoryError(format!(
                "provider '{}' does not configure a deref_path",
                self.config.id
            )));
        };
        let limit = input.effective_byte_limit();
        let url = self.endpoint_url(deref_path)?;
        let resp = self
            .with_auth(self.http.post(url).json(&serde_json::json!({
                "refUri": input.ref_uri,
                "byteLimit": limit,
            })))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("deref request failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(CoreError::MemoryError(format!(
                "provider '{}' deref returned HTTP {}",
                self.config.id,
                resp.status()
            )));
        }
        let body = read_bounded_json(resp, MAX_MEMORY_HTTP_BODY_BYTES, "deref").await?;
        let raw = body
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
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
                provider_id: self.config.id.clone(),
                reason,
            });
        }
        if self.config.read_only {
            return Ok(MemoryWriteOutcome::SkippedReadOnly {
                provider_id: self.config.id.clone(),
            });
        }
        let Some(ref edge) = candidate.learning_edge else {
            return Ok(MemoryWriteOutcome::Blocked {
                provider_id: self.config.id.clone(),
                reason: "blocked by LearningEdge gate: missing required 3-field LearningEdge"
                    .to_string(),
            });
        };
        let record = format_experience_record(candidate, edge);
        let url = self.endpoint_url(&self.write_path)?;
        let resp = self
            .with_auth(self.http.post(url).json(&record))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("write request failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(CoreError::MemoryError(format!(
                "provider '{}' write returned HTTP {}",
                self.config.id,
                resp.status()
            )));
        }
        let body = read_bounded_json(resp, MAX_MEMORY_HTTP_BODY_BYTES, "write").await?;
        let record_id = body
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("accepted")
            .to_string();
        Ok(MemoryWriteOutcome::Written {
            provider_id: self.config.id.clone(),
            record_id,
        })
    }

    async fn record_feedback(&self, input: &MemoryFeedbackInput) -> Result<(), CoreError> {
        let Some(ref feedback_path) = self.feedback_path else {
            return Ok(());
        };
        let url = self.endpoint_url(feedback_path)?;
        let resp = self
            .with_auth(self.http.post(url).json(input))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("feedback request failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(CoreError::MemoryError(format!(
                "provider '{}' feedback returned HTTP {}",
                self.config.id,
                resp.status()
            )));
        }
        Ok(())
    }
}

fn extra_str(extra: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<String> {
    extra
        .get(key)
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
}
