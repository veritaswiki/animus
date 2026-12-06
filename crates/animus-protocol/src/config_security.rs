//! Relay authentication and Varlock security boundary configuration.

use serde::{Deserialize, Serialize};

/// `[a2a]` Google A2A multi-harness interop & outbound relay settings.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aRelayConfig {
    pub enabled: bool,
    pub agent_name: String,
    pub agent_description: String,
    pub relay_url: String,
    /// Varlock placeholder reference (e.g. `@secret:animus_relay_token`).
    pub relay_auth_token: String,
    pub reconnect_backoff_ms: u64,
}

impl Default for A2aRelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            agent_name: "animus-harness".to_string(),
            agent_description: "Self-evolving Generative UI & ACP agent harness".to_string(),
            relay_url: "wss://app.animus.wiki/relay/v1/connect".to_string(),
            relay_auth_token: "@secret:animus_relay_token".to_string(),
            reconnect_backoff_ms: 2000,
        }
    }
}

impl std::fmt::Debug for A2aRelayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("A2aRelayConfig")
            .field("enabled", &self.enabled)
            .field("agent_name", &self.agent_name)
            .field("relay_url", &self.relay_url)
            .field("relay_auth_token", &"[REDACTED]")
            .field("reconnect_backoff_ms", &self.reconnect_backoff_ms)
            .finish_non_exhaustive()
    }
}

/// `[security]` section wrapping Varlock placeholder credential proxying.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SecurityConfig {
    pub varlock: VarlockProxyConfig,
}

/// Varlock-style `@secret:<name>` credential boundary policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VarlockProxyConfig {
    pub enabled: bool,
    pub placeholder_prefix: String,
    pub scrub_env: bool,
    pub allowed_routes: Vec<VarlockRoute>,
}

impl Default for VarlockProxyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: Vec::new(),
        }
    }
}

impl VarlockProxyConfig {
    /// Returns `true` if `value` is a Varlock placeholder reference.
    pub fn is_placeholder(&self, value: &str) -> bool {
        self.extract_secret_name(value).is_some()
    }

    /// Extracts `<name>` from `<placeholder_prefix><name>` when non-empty.
    pub fn extract_secret_name<'a>(&self, value: &'a str) -> Option<&'a str> {
        let rest = value.strip_prefix(&self.placeholder_prefix)?;
        if rest.is_empty() || rest.chars().any(char::is_whitespace) {
            None
        } else {
            Some(rest)
        }
    }

    /// Checks whether a secret placeholder may be substituted at `(domain, path, method)`.
    pub fn is_route_allowed(
        &self,
        secret_name: &str,
        domain: &str,
        path: &str,
        method: &str,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let domain_lc = domain.to_ascii_lowercase();
        let method_uc = method.to_ascii_uppercase();
        self.allowed_routes.iter().any(|route| {
            route.secret_name == secret_name
                && route.domain.eq_ignore_ascii_case(&domain_lc)
                && path.starts_with(&route.path_prefix)
                && route
                    .methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&method_uc))
        })
    }
}

/// Single `(domain, path_prefix, methods)` allowlist entry for Varlock secret substitution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VarlockRoute {
    pub secret_name: String,
    pub domain: String,
    pub path_prefix: String,
    pub methods: Vec<String>,
}
