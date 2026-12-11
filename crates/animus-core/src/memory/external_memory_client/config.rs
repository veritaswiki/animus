use std::fmt;
use std::time::Duration;

use animus_protocol::{MemoryProviderConfig, MemoryProviderKind, VarlockProxyConfig};
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::secret_proxy::SecretStore;

const KIND_ALIASES: &[&str] = &[
    "external_memory",
    "external-memory",
    "mcp_memory",
    "mcp-memory",
];
const ID_ALIASES: &[&str] = &["external_memory", "external-memory", "mcp-memory"];

#[derive(Clone)]
pub struct ExternalMemoryProviderConfig {
    pub provider_id: String,
    pub base_url: String,
    pub space_id: String,
    pub auth_token: Option<Zeroizing<String>>,
    pub read_timeout: Duration,
    pub write_timeout: Duration,
    pub max_active_rules: Option<usize>,
    pub session_start_max_bytes: Option<usize>,
    pub read_only: bool,
}

impl fmt::Debug for ExternalMemoryProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalMemoryProviderConfig")
            .field("provider_id", &self.provider_id)
            .field("base_url", &self.base_url)
            .field("space_id", &self.space_id)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("read_only", &self.read_only)
            .finish()
    }
}

fn matches_any(value: &str, aliases: &[&str]) -> bool {
    aliases
        .iter()
        .any(|alias| value.eq_ignore_ascii_case(alias))
}

pub(crate) fn matches_external_memory_config(cfg: &MemoryProviderConfig) -> bool {
    matches!(&cfg.kind, MemoryProviderKind::Custom(k) if matches_any(k, KIND_ALIASES))
        || matches_any(&cfg.id, ID_ALIASES)
        || cfg
            .extra
            .get("dialect")
            .and_then(|v| v.as_str())
            .is_some_and(|d| {
                matches_any(d, KIND_ALIASES) || d.eq_ignore_ascii_case("streamable_http_mcp")
            })
}

pub(crate) fn build_config_from_provider(
    cfg: &MemoryProviderConfig,
    varlock_cfg: &VarlockProxyConfig,
    secret_store: &SecretStore,
) -> Result<ExternalMemoryProviderConfig, CoreError> {
    let space_id = cfg
        .extra
        .get("space_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("default")
        .to_string();
    let auth_token = match cfg.extra.get("auth_token").and_then(|v| v.as_str()) {
        Some(raw) => match secret_store.resolve_placeholder(varlock_cfg, raw)? {
            Some(sec) => Some(Zeroizing::new(
                sec.expose_for_boundary_signing().to_string(),
            )),
            None if !raw.trim().is_empty() => Some(Zeroizing::new(raw.to_string())),
            None => None,
        },
        None => None,
    };
    Ok(ExternalMemoryProviderConfig {
        provider_id: cfg.id.clone(),
        base_url: cfg.endpoint.clone(),
        space_id,
        auth_token,
        read_timeout: Duration::from_millis(1500),
        write_timeout: Duration::from_millis(3000),
        max_active_rules: cfg.max_active_rules,
        session_start_max_bytes: cfg.session_start_max_bytes,
        read_only: cfg.read_only,
    })
}
