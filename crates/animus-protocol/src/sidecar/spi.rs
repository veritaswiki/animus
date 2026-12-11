use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;

pub const MAX_STATE_ENTRIES: usize = 1024;
pub const MAX_FACT_ENTRIES: usize = 4096;
pub const MAX_SECRET_ALIASES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryPlane {
    State,
    Fact,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryStateEntry {
    pub namespace: String,
    pub key: String,
    pub value: Value,
    pub version: u64,
    pub updated_at_ms: u64,
    pub redacted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryFactEntry {
    pub fact_id: String,
    pub namespace: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub content: String,
    pub created_at_ms: u64,
    pub redacted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemorySpiRequest {
    #[serde(default)]
    pub namespace: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemorySpiResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<MemoryPlane>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_entry: Option<MemoryStateEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<MemoryFactEntry>,
    pub state_count: usize,
    pub fact_count: usize,
    pub redacted: bool,
    pub redaction_hits: usize,
}

pub trait DualMemorySpi: Send + Sync {
    fn put_state(
        &mut self,
        namespace: &str,
        key: &str,
        value: Value,
        now_ms: u64,
        redacted: bool,
    ) -> Result<MemoryStateEntry, String>;
    fn get_state(&self, namespace: &str, key: &str) -> Option<MemoryStateEntry>;
    fn append_fact(
        &mut self,
        namespace: &str,
        tags: Vec<String>,
        content: String,
        now_ms: u64,
        redacted: bool,
    ) -> Result<MemoryFactEntry, String>;
    fn query_facts(
        &self,
        namespace: &str,
        query: Option<&str>,
        limit: usize,
    ) -> Vec<MemoryFactEntry>;
    fn counts(&self) -> (usize, usize);
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SecretSpiRequest {
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub raw_value: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub direction: Option<String>,
}

impl fmt::Debug for SecretSpiRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretSpiRequest")
            .field("alias", &self.alias)
            .field("raw_value", &self.raw_value.as_ref().map(|_| "[REDACTED]"))
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("payload", &self.payload.as_ref().map(|_| "[REDACTED]"))
            .field("direction", &self.direction)
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SecretSpiResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    pub registered: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub redacted: bool,
    pub redaction_hits: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrubbed_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrubbed_payload: Option<Value>,
}

pub trait SecretProviderSpi: Send + Sync {
    fn register_secret(&mut self, alias: &str, raw_value: &str) -> Result<String, String>;
    fn resolve_placeholder(&self, alias: &str) -> Option<String>;
    fn scrub_registered_secrets(&self, text: &str) -> (String, usize);
    fn list_aliases(&self) -> Vec<String>;
}

pub fn is_valid_secret_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 64
        && alias
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

#[derive(Debug, Default)]
pub struct InMemoryDualMemory {
    state: BTreeMap<(String, String), MemoryStateEntry>,
    facts: Vec<MemoryFactEntry>,
    next_fact_id: u64,
}

impl InMemoryDualMemory {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DualMemorySpi for InMemoryDualMemory {
    fn put_state(
        &mut self,
        ns: &str,
        key: &str,
        value: Value,
        now_ms: u64,
        redacted: bool,
    ) -> Result<MemoryStateEntry, String> {
        let map_key = (ns.to_string(), key.to_string());
        let version = match self.state.get(&map_key) {
            Some(prev) => prev.version.saturating_add(1),
            None if self.state.len() >= MAX_STATE_ENTRIES => {
                return Err(format!("state capacity exceeded ({MAX_STATE_ENTRIES})"));
            }
            None => 1,
        };
        let entry = MemoryStateEntry {
            namespace: ns.to_string(),
            key: key.to_string(),
            value,
            version,
            updated_at_ms: now_ms,
            redacted,
        };
        self.state.insert(map_key, entry.clone());
        Ok(entry)
    }

    fn get_state(&self, ns: &str, key: &str) -> Option<MemoryStateEntry> {
        self.state.get(&(ns.to_string(), key.to_string())).cloned()
    }

    fn append_fact(
        &mut self,
        ns: &str,
        tags: Vec<String>,
        content: String,
        now_ms: u64,
        redacted: bool,
    ) -> Result<MemoryFactEntry, String> {
        self.next_fact_id = self.next_fact_id.saturating_add(1);
        if self.facts.len() >= MAX_FACT_ENTRIES {
            self.facts.remove(0);
        }
        let entry = MemoryFactEntry {
            fact_id: format!("fact-{}", self.next_fact_id),
            namespace: ns.to_string(),
            tags,
            content,
            created_at_ms: now_ms,
            redacted,
        };
        self.facts.push(entry.clone());
        Ok(entry)
    }

    fn query_facts(&self, ns: &str, query: Option<&str>, limit: usize) -> Vec<MemoryFactEntry> {
        let cap = limit.clamp(1, 200);
        let needle = query
            .map(|q| q.trim().to_ascii_lowercase())
            .filter(|q| !q.is_empty());
        self.facts
            .iter()
            .rev()
            .filter(|f| f.namespace == ns)
            .filter(|f| match needle.as_deref() {
                None => true,
                Some(q) => {
                    f.content.to_ascii_lowercase().contains(q)
                        || f.tags.iter().any(|t| t.to_ascii_lowercase().contains(q))
                }
            })
            .take(cap)
            .cloned()
            .collect()
    }

    fn counts(&self) -> (usize, usize) {
        (self.state.len(), self.facts.len())
    }
}

#[derive(Default)]
pub struct InMemorySecretProvider {
    secrets: BTreeMap<String, String>,
}

impl InMemorySecretProvider {
    pub fn new() -> Self {
        Self::default()
    }
}

impl fmt::Debug for InMemorySecretProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemorySecretProvider")
            .field("alias_count", &self.secrets.len())
            .finish()
    }
}

impl SecretProviderSpi for InMemorySecretProvider {
    fn register_secret(&mut self, alias: &str, raw_value: &str) -> Result<String, String> {
        if !is_valid_secret_alias(alias) {
            return Err("invalid secret alias".to_string());
        }
        if raw_value.len() < 4 {
            return Err("secret value must be at least 4 bytes".to_string());
        }
        if !self.secrets.contains_key(alias) && self.secrets.len() >= MAX_SECRET_ALIASES {
            return Err(format!(
                "secret alias capacity exceeded ({MAX_SECRET_ALIASES})"
            ));
        }
        self.secrets
            .insert(alias.to_string(), raw_value.to_string());
        Ok(format!("{DEFAULT_VARLOCK_PLACEHOLDER_PREFIX}{alias}"))
    }

    fn resolve_placeholder(&self, alias: &str) -> Option<String> {
        self.secrets
            .contains_key(alias)
            .then(|| format!("{DEFAULT_VARLOCK_PLACEHOLDER_PREFIX}{alias}"))
    }

    fn scrub_registered_secrets(&self, text: &str) -> (String, usize) {
        if self.secrets.is_empty() {
            return (text.to_string(), 0);
        }
        let mut pairs: Vec<(&String, &String)> = self.secrets.iter().collect();
        pairs.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(b.0)));
        let (mut out, mut hits) = (text.to_string(), 0usize);
        for (alias, raw) in pairs {
            if !raw.is_empty() {
                let n = out.matches(raw.as_str()).count();
                if n > 0 {
                    hits = hits.saturating_add(n);
                    out = out.replace(
                        raw.as_str(),
                        &format!("{DEFAULT_VARLOCK_PLACEHOLDER_PREFIX}{alias}"),
                    );
                }
            }
        }
        (out, hits)
    }

    fn list_aliases(&self) -> Vec<String> {
        self.secrets.keys().cloned().collect()
    }
}
