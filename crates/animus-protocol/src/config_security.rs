use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aRelayConfig {
    pub enabled: bool,
    pub agent_name: String,
    pub agent_description: String,
    pub relay_url: String,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SecurityConfig {
    pub varlock: VarlockProxyConfig,
}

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

fn is_safe_route_path(path: &str) -> bool {
    if !path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.split('/').any(|seg| seg == "..")
    {
        return false;
    }
    let path_lc = path.to_ascii_lowercase();
    !(path_lc.contains("%2e")
        || path_lc.contains("%2f")
        || path_lc.contains("%5c")
        || path_lc.contains("%00"))
}

fn path_matches_segment_prefix(path: &str, path_prefix: &str) -> bool {
    if path_prefix == "/" {
        return true;
    }
    let norm_prefix = path_prefix.trim_end_matches('/');
    if norm_prefix.is_empty() || !norm_prefix.starts_with('/') {
        return false;
    }
    path == norm_prefix
        || path
            .strip_prefix(norm_prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl VarlockProxyConfig {
    pub fn is_placeholder(&self, value: &str) -> bool {
        self.extract_secret_name(value).is_some()
    }

    pub fn extract_secret_name<'a>(&self, value: &'a str) -> Option<&'a str> {
        let rest = value.strip_prefix(&self.placeholder_prefix)?;
        if rest.is_empty() || rest.chars().any(char::is_whitespace) {
            None
        } else {
            Some(rest)
        }
    }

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
        let norm_domain = domain.trim_end_matches('.');
        if norm_domain.is_empty() || !is_safe_route_path(path) {
            return false;
        }
        let method_uc = method.to_ascii_uppercase();
        self.allowed_routes.iter().any(|route| {
            let norm_route_domain = route.domain.trim_end_matches('.');
            !norm_route_domain.is_empty()
                && route.secret_name == secret_name
                && norm_route_domain.eq_ignore_ascii_case(norm_domain)
                && path_matches_segment_prefix(path, &route.path_prefix)
                && route
                    .methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&method_uc))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VarlockRoute {
    pub secret_name: String,
    pub domain: String,
    pub path_prefix: String,
    pub methods: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config(path_prefix: &str) -> VarlockProxyConfig {
        VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "repo_tok".to_string(),
                domain: "api.example.com".to_string(),
                path_prefix: path_prefix.to_string(),
                methods: vec!["GET".to_string(), "POST".to_string()],
            }],
        }
    }

    #[test]
    fn route_matching_enforces_segment_boundaries_and_rejects_traversal() {
        let cfg = sample_config("/v1/repos");

        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos", "GET"));
        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/123", "GET"));
        assert!(cfg.is_route_allowed("repo_tok", "API.EXAMPLE.COM.", "/v1/repos/123", "post"));

        assert!(!cfg.is_route_allowed(
            "repo_tok",
            "api.example.com",
            "/v1/repos-evil/delete",
            "GET"
        ));
        assert!(!cfg.is_route_allowed(
            "repo_tok",
            "api.example.com",
            "/v1/repos/%2e%2e/admin",
            "GET"
        ));
        assert!(!cfg.is_route_allowed(
            "repo_tok",
            "api.example.com",
            "/v1/repos/%2E%2E/admin",
            "GET"
        ));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/%2fadmin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/%5cadmin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/%00admin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos\\admin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/../admin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/\nadmin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "v1/repos", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "", "/v1/repos", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "...", "/v1/repos", "GET"));
    }

    #[test]
    fn root_prefix_allows_any_valid_slash_path() {
        let cfg = sample_config("/");
        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/", "GET"));
        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/v2/items/42", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/../secret", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/%2e%2e/secret", "GET"));
    }
}
