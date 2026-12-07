use std::collections::BTreeMap;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    AttentionFrameSlot, MemoryProviderConfig, MemorySlotKind, VarlockProxyConfig,
};
use async_trait::async_trait;
use url::{Host, Url};
use zeroize::Zeroizing;

use crate::ai_memory::{build_active_goal_slot, compile_attention_frame};
use crate::error::CoreError;
use crate::memory::spi::{
    format_experience_record, validate_writeback_gate, CompiledMemoryFrame, MemoryCapabilities,
    MemoryCompileInput, MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput, MemoryProvider,
    MemoryProviderHealth, MemoryQuery, MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome,
};
use crate::secret_proxy::SecretStore;

pub(crate) const MAX_MEMORY_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;

pub(crate) fn validate_memory_base_url(raw: &str) -> Result<Url, CoreError> {
    let url = Url::parse(raw).map_err(|e| CoreError::InvalidUrl {
        url: raw.to_string(),
        reason: e.to_string(),
    })?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: format!("unsupported URL scheme '{scheme}'; only http and https are allowed"),
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "embedded URL credentials are not allowed".to_string(),
        });
    }
    let is_explicit_loopback = match url.host() {
        None => {
            return Err(CoreError::InvalidUrl {
                url: raw.to_string(),
                reason: "URL must specify a host".to_string(),
            });
        }
        Some(Host::Domain(domain)) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            if normalized.is_empty() {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "URL host must not be empty".to_string(),
                });
            }
            if matches!(
                normalized.as_str(),
                "metadata.google.internal"
                    | "metadata.goog"
                    | "metadata.azure.internal"
                    | "metadata"
            ) {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "cloud metadata host is blocked".to_string(),
                });
            }
            normalized == "localhost"
        }
        Some(Host::Ipv4(v4)) => {
            if v4.is_link_local() {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "link-local IPv4 host is blocked".to_string(),
                });
            }
            v4 == Ipv4Addr::LOCALHOST
        }
        Some(Host::Ipv6(v6)) => {
            if is_blocked_ipv6(v6) {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "link-local or metadata IPv6 host is blocked".to_string(),
                });
            }
            v6 == Ipv6Addr::LOCALHOST
        }
    };
    if scheme == "http" && !is_explicit_loopback {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "plaintext http:// is only allowed for explicit loopback hosts (localhost, 127.0.0.1, ::1)".to_string(),
        });
    }
    Ok(url)
}

fn is_blocked_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        if v4.is_link_local() {
            return true;
        }
    }
    let segs = v6.segments();
    if (segs[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
}

pub(crate) fn validate_relative_endpoint_path(path: &str) -> Result<&str, CoreError> {
    if path.trim().is_empty() {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path must not be empty".to_string(),
        });
    }
    if path.contains("://") || path.starts_with("//") {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path must be relative and must not specify a scheme or authority"
                .to_string(),
        });
    }
    if path
        .chars()
        .any(|c| matches!(c, '\r' | '\n' | '\0' | '?' | '#' | '\\') || c.is_control())
    {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path contains forbidden characters".to_string(),
        });
    }
    if path.split('/').any(|seg| seg == "..") {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path must not contain '..' segments".to_string(),
        });
    }
    Ok(path)
}

pub(crate) fn join_endpoint_path(base_url: &Url, path: &str) -> Result<Url, CoreError> {
    let validated = validate_relative_endpoint_path(path)?;
    let mut joined = base_url.clone();
    let base_path = base_url.path().trim_end_matches('/');
    let rel_path = validated.trim_start_matches('/');
    let combined = if base_path.is_empty() {
        format!("/{rel_path}")
    } else if rel_path.is_empty() {
        base_path.to_string()
    } else {
        format!("{base_path}/{rel_path}")
    };
    joined.set_path(&combined);
    if joined.scheme() != base_url.scheme()
        || joined.host_str() != base_url.host_str()
        || joined.port_or_known_default() != base_url.port_or_known_default()
    {
        return Err(CoreError::InvalidUrl {
            url: joined.to_string(),
            reason: "endpoint path altered base_url origin".to_string(),
        });
    }
    Ok(joined)
}

pub(crate) async fn read_bounded_json(
    mut resp: reqwest::Response,
    max_bytes: usize,
    op: &str,
) -> Result<serde_json::Value, CoreError> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(CoreError::MemoryError(format!(
                "{op} response body exceeds maximum size of {max_bytes} bytes"
            )));
        }
    }
    let initial_cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map_or(0, |len| len.min(max_bytes));
    let mut buf = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CoreError::MemoryError(format!("failed reading {op} response body: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::MemoryError(format!(
                "{op} response body exceeds maximum size of {max_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|e| CoreError::MemoryError(format!("invalid {op} JSON: {e}")))
}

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
        let mut records: Vec<MemoryRecord> = serde_json::from_value(items_val)?;
        if let Some(cap) = self.config.max_active_rules {
            records.truncate(cap);
        }
        if let Some(max_b) = byte_budget {
            let mut used = 0usize;
            let mut bounded = Vec::new();
            for mut rec in records {
                let cost = rec.title.len().saturating_add(rec.content.len());
                if used.saturating_add(cost) > max_b {
                    if !bounded.is_empty() {
                        break;
                    }
                    if rec.title.len() > max_b {
                        rec.title = truncate_utf8_bytes(&rec.title, max_b).to_string();
                        rec.content.clear();
                    } else {
                        let rem = max_b.saturating_sub(rec.title.len());
                        rec.content = truncate_utf8_bytes(&rec.content, rem).to_string();
                    }
                }
                let final_cost = rec.title.len().saturating_add(rec.content.len());
                used = used.saturating_add(final_cost);
                bounded.push(rec);
            }
            records = bounded;
        }
        Ok(records)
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
