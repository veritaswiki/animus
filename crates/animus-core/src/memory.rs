//! Pluggable [`MemoryProvider`] async trait, external HTTP adapter (supporting out-of-repo
//! Nowledge Mem / OpenViking-style REST interfaces with zero hardcoded endpoints), and
//! strict `NO_ENTRY` + 3-field [`LearningEdge`] writeback gate.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use animus_protocol::{
    AttributionVerdict, LearningEdge, MemoryProviderConfig, MemoryProviderKind, VarlockProxyConfig,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::CoreError;
use crate::secret_proxy::SecretStore;

/// Query issued to external [`MemoryProvider`] backends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryQuery {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    pub limit: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<usize>,
}

/// Normalized memory record recalled from or written to an external provider.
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

/// Pluggable async external memory provider interface.
#[async_trait]
pub trait MemoryProvider: Send + Sync {
    /// Unique identifier declared in the user's out-of-repo `config.toml`.
    fn id(&self) -> &str;

    /// Returns `true` if this provider must never receive writeback mutations.
    fn is_read_only(&self) -> bool;

    /// Optional active-rule cap configured for this provider (e.g. `<= 15`).
    fn max_active_rules(&self) -> Option<usize> {
        None
    }

    /// Optional session-start byte budget configured for this provider (e.g. `6000`).
    fn session_start_max_bytes(&self) -> Option<usize> {
        None
    }

    /// Checks whether the backing service is healthy and reachable.
    async fn health(&self) -> Result<bool, CoreError>;

    /// Recalls relevant memories matching `query`.
    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError>;

    /// Persists a pre-gated [`MemoryRecord`] to the backing store, returning its assigned ID.
    async fn write_record(&self, record: &MemoryRecord) -> Result<String, CoreError>;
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

/// Coordinates budgeted recall and strictly gated writeback across out-of-repo [`MemoryProvider`]s.
pub struct GatedMemoryRouter {
    providers: Vec<Arc<dyn MemoryProvider>>,
}

impl GatedMemoryRouter {
    /// Creates a router over pre-built provider instances.
    pub fn new(providers: Vec<Arc<dyn MemoryProvider>>) -> Self {
        Self { providers }
    }

    /// Instantiates configured external HTTP providers strictly from out-of-repo [`MemoryProviderConfig`]s.
    pub fn from_configs(
        configs: &[MemoryProviderConfig],
        varlock_cfg: &VarlockProxyConfig,
        secret_store: &SecretStore,
    ) -> Result<Self, CoreError> {
        let mut providers: Vec<Arc<dyn MemoryProvider>> = Vec::new();
        for cfg in configs {
            if matches!(cfg.kind, MemoryProviderKind::HttpMemory) {
                let provider = HttpMemoryProvider::from_config(cfg, varlock_cfg, secret_store)?;
                providers.push(Arc::new(provider));
            }
        }
        Ok(Self { providers })
    }

    /// Number of configured providers.
    pub fn len(&self) -> usize {
        self.providers.len()
    }

    /// Returns `true` if no external providers are configured.
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// Recalls memories across all providers while enforcing each provider's `max_active_rules`
    /// and `session_start_max_bytes` budgets.
    pub async fn recall_budgeted(
        &self,
        query: &MemoryQuery,
    ) -> Result<Vec<MemoryRecord>, CoreError> {
        if self.providers.is_empty() {
            return Ok(Vec::new());
        }
        // Concurrent fan-out across all MemoryProviders (eliminates N+1 sequential I/O latency)
        // while preserving deterministic provider order in the combined output.
        let mut join_set = tokio::task::JoinSet::new();
        for (idx, provider) in self.providers.iter().enumerate() {
            let provider = Arc::clone(provider);
            let mut per_query = query.clone();
            let rule_cap = provider.max_active_rules();
            if let Some(cap) = rule_cap {
                per_query.limit = per_query.limit.min(cap);
            }
            let byte_budget = match (query.max_bytes, provider.session_start_max_bytes()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            per_query.max_bytes = byte_budget;

            join_set.spawn(async move {
                let mut records = provider.recall(&per_query).await?;
                if let Some(cap) = rule_cap {
                    records.truncate(cap);
                }
                if let Some(max_b) = byte_budget {
                    let mut used = 0usize;
                    let mut bounded = Vec::new();
                    for rec in records {
                        let cost = rec.title.len() + rec.content.len();
                        if used + cost > max_b && !bounded.is_empty() {
                            break;
                        }
                        used += cost;
                        bounded.push(rec);
                    }
                    records = bounded;
                }
                Ok::<(usize, Vec<MemoryRecord>), CoreError>((idx, records))
            });
        }

        let mut ordered: Vec<Option<Vec<MemoryRecord>>> = vec![None; self.providers.len()];
        while let Some(joined) = join_set.join_next().await {
            let (idx, recs) = joined.map_err(|err| {
                CoreError::MemoryError(format!("memory recall join error: {err}"))
            })??;
            if let Some(slot) = ordered.get_mut(idx) {
                *slot = Some(recs);
            }
        }

        let mut combined = Vec::new();
        for recs in ordered.into_iter().flatten() {
            combined.extend(recs);
        }
        Ok(combined)
    }

    /// Writes `candidate` back to all writable providers ONLY if it passes the mandatory
    /// `NO_ENTRY` / `Confounded` attribution gate AND 3-field [`LearningEdge`] gate.
    pub async fn write_gated(
        &self,
        candidate: &MemoryWriteCandidate,
    ) -> Result<Vec<MemoryWriteOutcome>, CoreError> {
        if let Err(reason) = validate_writeback_gate(candidate) {
            return Ok(self
                .providers
                .iter()
                .map(|p| MemoryWriteOutcome::Blocked {
                    provider_id: p.id().to_string(),
                    reason: reason.clone(),
                })
                .collect());
        }

        let Some(edge) = candidate.learning_edge.as_ref() else {
            return Ok(self
                .providers
                .iter()
                .map(|p| MemoryWriteOutcome::Blocked {
                    provider_id: p.id().to_string(),
                    reason: "blocked by LearningEdge gate: missing required 3-field LearningEdge"
                        .to_string(),
                })
                .collect());
        };
        let record = format_experience_record(candidate, edge);
        let mut outcomes = Vec::with_capacity(self.providers.len());
        for provider in &self.providers {
            if provider.is_read_only() {
                outcomes.push(MemoryWriteOutcome::SkippedReadOnly {
                    provider_id: provider.id().to_string(),
                });
                continue;
            }
            let record_id = provider.write_record(&record).await?;
            outcomes.push(MemoryWriteOutcome::Written {
                provider_id: provider.id().to_string(),
                record_id,
            });
        }
        Ok(outcomes)
    }
}

fn format_experience_record(c: &MemoryWriteCandidate, edge: &LearningEdge) -> MemoryRecord {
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

/// REST path dialect for out-of-repo external HTTP memory services.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMemoryDialect {
    GenericRest,
    NowledgeMemStyle,
    OpenVikingStyle,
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
            Some("openviking" | "ov") => Self::OpenVikingStyle,
            _ => Self::GenericRest,
        }
    }

    fn paths(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::GenericRest => ("/health", "/recall", "/memories"),
            Self::NowledgeMemStyle => ("/health", "/api/v1/memories/search", "/api/v1/memories"),
            Self::OpenVikingStyle => ("/health", "/api/v1/recall", "/api/v1/experience"),
        }
    }
}

/// External HTTP [`MemoryProvider`] configured strictly from out-of-repo `config.toml` (zero
/// hardcoded personal hosts, ports, or addresses inside the repository).
#[derive(Debug, Clone)]
pub struct HttpMemoryProvider {
    config: MemoryProviderConfig,
    base_url: Url,
    dialect: HttpMemoryDialect,
    health_path: String,
    recall_path: String,
    write_path: String,
    auth_header: Option<String>,
    http: reqwest::Client,
}

impl HttpMemoryProvider {
    /// Builds an [`HttpMemoryProvider`] from an out-of-repo [`MemoryProviderConfig`].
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
        let base_url = Url::parse(&config.endpoint).map_err(|e| CoreError::InvalidUrl {
            url: config.endpoint.clone(),
            reason: e.to_string(),
        })?;
        let dialect = HttpMemoryDialect::from_extra(&config.extra);
        let (default_health, default_recall, default_write) = dialect.paths();

        let health_path =
            extra_str(&config.extra, "health_path").unwrap_or_else(|| default_health.to_string());
        let recall_path =
            extra_str(&config.extra, "recall_path").unwrap_or_else(|| default_recall.to_string());
        let write_path =
            extra_str(&config.extra, "write_path").unwrap_or_else(|| default_write.to_string());

        let auth_header = if let Some(raw_token) = extra_str(&config.extra, "auth_token") {
            match secret_store.resolve_placeholder(varlock_cfg, &raw_token)? {
                Some(secret) => Some(format!("Bearer {}", secret.expose_for_boundary_signing())),
                None => Some(format!("Bearer {raw_token}")),
            }
        } else {
            None
        };

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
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
            auth_header,
            http,
        })
    }

    /// Configured REST dialect.
    pub const fn dialect(&self) -> HttpMemoryDialect {
        self.dialect
    }

    fn endpoint_url(&self, path: &str) -> Result<Url, CoreError> {
        self.base_url.join(path).map_err(|e| CoreError::InvalidUrl {
            url: format!("{}{path}", self.base_url),
            reason: e.to_string(),
        })
    }

    fn with_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth_header {
            Some(h) => builder.header("Authorization", h),
            None => builder,
        }
    }
}

#[async_trait]
impl MemoryProvider for HttpMemoryProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn is_read_only(&self) -> bool {
        self.config.read_only
    }

    fn max_active_rules(&self) -> Option<usize> {
        self.config.max_active_rules
    }

    fn session_start_max_bytes(&self) -> Option<usize> {
        self.config.session_start_max_bytes
    }

    async fn health(&self) -> Result<bool, CoreError> {
        let url = self.endpoint_url(&self.health_path)?;
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("health check failed: {e}")))?;
        Ok(resp.status().is_success())
    }

    async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        let url = self.endpoint_url(&self.recall_path)?;
        let resp = self
            .with_auth(self.http.post(url).json(query))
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
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| CoreError::MemoryError(format!("invalid recall JSON: {e}")))?;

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
        Ok(records)
    }

    async fn write_record(&self, record: &MemoryRecord) -> Result<String, CoreError> {
        if self.config.read_only {
            return Err(CoreError::MemoryError(format!(
                "provider '{}' is read-only",
                self.config.id
            )));
        }
        let url = self.endpoint_url(&self.write_path)?;
        let resp = self
            .with_auth(self.http.post(url).json(record))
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
        let body: serde_json::Value = resp
            .json()
            .await
            .unwrap_or_else(|_| serde_json::json!({"id": "accepted"}));
        Ok(body
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("accepted")
            .to_string())
    }
}

fn extra_str(extra: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<String> {
    extra
        .get(key)
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn http_memory_adapter_and_gated_writeback_enforce_no_entry_and_learning_edge() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let (status, body) = if first_line.starts_with("GET /health") {
                        ("200 OK", r#"{"ok":true}"#.to_string())
                    } else if first_line.starts_with("POST /api/v1/recall") {
                        let now = Utc::now().to_rfc3339();
                        (
                            "200 OK",
                            format!(
                                r#"{{"results":[{{"id":"m1","title":"Rule 1","content":"Keep always-on <= 3KB","confidence":0.95,"tags":["core"],"created_at":"{now}"}},{{"id":"m2","title":"Rule 2","content":"Never pass --agent","confidence":0.99,"tags":["acp"],"created_at":"{now}"}}]}}"#
                            ),
                        )
                    } else if first_line.starts_with("POST /api/v1/experience") {
                        ("200 OK", r#"{"id":"exp-42"}"#.to_string())
                    } else {
                        ("404 Not Found", r#"{"error":"not found"}"#.to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let cfg = MemoryProviderConfig {
            id: "ov-style".to_string(),
            kind: MemoryProviderKind::HttpMemory,
            endpoint: format!("http://{addr}"),
            max_active_rules: Some(1),
            session_start_max_bytes: Some(2048),
            read_only: false,
            extra: BTreeMap::from([(
                "dialect".to_string(),
                serde_json::Value::String("openviking".to_string()),
            )]),
        };

        let provider = HttpMemoryProvider::from_config(
            &cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .unwrap();
        assert_eq!(provider.dialect(), HttpMemoryDialect::OpenVikingStyle);
        assert!(provider.health().await.unwrap());

        let router = GatedMemoryRouter::new(vec![Arc::new(provider)]);

        // Budgeted recall enforces `max_active_rules = 1`.
        let recalled = router
            .recall_budgeted(&MemoryQuery {
                text: "always-on".to_string(),
                space_id: Some("default".to_string()),
                limit: 10,
                max_bytes: Some(4096),
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].id, "m1");

        // 1. NO_ENTRY verdict must be blocked!
        let no_entry = MemoryWriteCandidate {
            title: "Unproven tweak".to_string(),
            cue: "timeout".to_string(),
            lesson: "raise timeout".to_string(),
            evidence: "single run".to_string(),
            confidence: 0.4,
            cas_hash: None,
            verdict: AttributionVerdict::NoEntry,
            learning_edge: Some(LearningEdge {
                failure_pattern: "timeout".to_string(),
                root_cause: "slow IO".to_string(),
                splitter_rule_update: "increase timeout".to_string(),
            }),
            space_id: None,
            tags: Vec::new(),
        };
        let blocked1 = router.write_gated(&no_entry).await.unwrap();
        assert!(matches!(blocked1[0], MemoryWriteOutcome::Blocked { .. }));

        // 2. Attributed WITHOUT LearningEdge must be blocked!
        let missing_edge = MemoryWriteCandidate {
            verdict: AttributionVerdict::Attributed,
            learning_edge: None,
            ..no_entry.clone()
        };
        let blocked2 = router.write_gated(&missing_edge).await.unwrap();
        assert!(matches!(blocked2[0], MemoryWriteOutcome::Blocked { .. }));

        // 3. Attributed WITH complete 3-field LearningEdge writes back cleanly!
        let valid = MemoryWriteCandidate {
            verdict: AttributionVerdict::Attributed,
            cas_hash: Some("a".repeat(64)),
            ..no_entry
        };
        let written = router.write_gated(&valid).await.unwrap();
        assert_eq!(
            written,
            vec![MemoryWriteOutcome::Written {
                provider_id: "ov-style".to_string(),
                record_id: "exp-42".to_string(),
            }]
        );
    }
}
