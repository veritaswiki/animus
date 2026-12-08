use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;
use crate::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;

pub const ENV_ANIMUS_OPENAI_BASE_URL: &str = "ANIMUS_OPENAI_BASE_URL";
pub const ENV_ANIMUS_OPENAI_MODEL: &str = "ANIMUS_OPENAI_MODEL";
pub const ENV_ANIMUS_OPENAI_API_KEY: &str = "ANIMUS_OPENAI_API_KEY";
pub const ENV_ANIMUS_OPENAI_ENABLED: &str = "ANIMUS_OPENAI_ENABLED";
pub const ENV_ANIMUS_OPENAI_REASONING_EFFORT: &str = "ANIMUS_OPENAI_REASONING_EFFORT";
pub const ENV_ANIMUS_OPENAI_ROUTE: &str = "ANIMUS_OPENAI_ROUTE";

pub const DEFAULT_OPENAI_COMPAT_TIMEOUT_MS: u64 = 120_000;
pub const DEFAULT_OPENAI_COMPAT_MAX_TOOL_STEPS: u32 = 16;
pub const MAX_OPENAI_COMPAT_TOOL_STEPS: u32 = 64;
pub const DEFAULT_OPENAI_COMPAT_MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const MIN_OPENAI_COMPAT_RESPONSE_BYTES: usize = 1024;

const ALLOWED_REASONING_EFFORTS: &[&str] = &[
    "none", "disabled", "minimal", "light", "low", "balanced", "medium", "deep", "high", "xhigh",
    "max",
];

const fn default_timeout_ms() -> u64 {
    DEFAULT_OPENAI_COMPAT_TIMEOUT_MS
}

const fn default_max_tool_steps() -> u32 {
    DEFAULT_OPENAI_COMPAT_MAX_TOOL_STEPS
}

const fn default_max_response_bytes() -> usize {
    DEFAULT_OPENAI_COMPAT_MAX_RESPONSE_BYTES
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiCompatModelProfile {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

impl fmt::Debug for OpenAiCompatModelProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatModelProfile")
            .field("model", &self.model)
            .field("reasoning_effort", &self.reasoning_effort)
            .field("base_url", &self.base_url)
            .field("system_prompt", &self.system_prompt.as_ref().map(|_| "..."))
            .finish()
    }
}

impl OpenAiCompatModelProfile {
    pub fn validate(&self, route_name: &str) -> Result<(), ProtocolError> {
        if self.model.trim().is_empty() {
            return Err(ProtocolError::ConfigValidation(format!(
                "acp.openai_compat.routes.{route_name}.model cannot be empty"
            )));
        }
        if let Some(ref effort) = self.reasoning_effort {
            validate_reasoning_effort(
                effort,
                &format!("acp.openai_compat.routes.{route_name}.reasoning_effort"),
            )?;
        }
        if let Some(ref url) = self.base_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() && !is_valid_http_base_url(trimmed) {
                return Err(ProtocolError::ConfigValidation(format!(
                    "acp.openai_compat.routes.{route_name}.base_url must start with http:// or https://"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAiCompatRouteTarget {
    pub route_key: Option<String>,
    pub base_url: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub system_prompt: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiCompatConfig {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub api_key_env: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_max_tool_steps")]
    pub max_tool_steps: u32,
    #[serde(default = "default_max_response_bytes")]
    pub max_response_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_tier: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub routes: BTreeMap<String, OpenAiCompatModelProfile>,
}

impl Default for OpenAiCompatConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            model: String::new(),
            api_key: String::new(),
            api_key_env: String::new(),
            timeout_ms: DEFAULT_OPENAI_COMPAT_TIMEOUT_MS,
            max_tool_steps: DEFAULT_OPENAI_COMPAT_MAX_TOOL_STEPS,
            max_response_bytes: DEFAULT_OPENAI_COMPAT_MAX_RESPONSE_BYTES,
            system_prompt: None,
            reasoning_effort: None,
            default_tier: None,
            routes: BTreeMap::new(),
        }
    }
}

impl fmt::Debug for OpenAiCompatConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let masked_key = if self.api_key.trim().is_empty() {
            ""
        } else if self
            .api_key
            .trim()
            .starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX)
        {
            self.api_key.trim()
        } else {
            "[REDACTED]"
        };
        f.debug_struct("OpenAiCompatConfig")
            .field("enabled", &self.enabled)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &masked_key)
            .field("api_key_env", &self.api_key_env)
            .field("timeout_ms", &self.timeout_ms)
            .field("max_tool_steps", &self.max_tool_steps)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("system_prompt", &self.system_prompt.as_ref().map(|_| "..."))
            .field("reasoning_effort", &self.reasoning_effort)
            .field("default_tier", &self.default_tier)
            .field("routes", &self.routes)
            .finish()
    }
}

impl OpenAiCompatConfig {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.timeout_ms == 0 {
            return Err(ProtocolError::ConfigValidation(
                "acp.openai_compat.timeout_ms must be > 0".to_string(),
            ));
        }
        if self.max_tool_steps == 0 || self.max_tool_steps > MAX_OPENAI_COMPAT_TOOL_STEPS {
            return Err(ProtocolError::ConfigValidation(format!(
                "acp.openai_compat.max_tool_steps must be between 1 and {MAX_OPENAI_COMPAT_TOOL_STEPS}"
            )));
        }
        if self.max_response_bytes < MIN_OPENAI_COMPAT_RESPONSE_BYTES {
            return Err(ProtocolError::ConfigValidation(format!(
                "acp.openai_compat.max_response_bytes must be >= {MIN_OPENAI_COMPAT_RESPONSE_BYTES}"
            )));
        }
        let trimmed_url = self.base_url.trim();
        if !trimmed_url.is_empty() && !is_valid_http_base_url(trimmed_url) {
            return Err(ProtocolError::ConfigValidation(
                "acp.openai_compat.base_url must start with http:// or https://".to_string(),
            ));
        }
        if let Some(ref effort) = self.reasoning_effort {
            validate_reasoning_effort(effort, "acp.openai_compat.reasoning_effort")?;
        }
        for (route_name, profile) in &self.routes {
            let trimmed_name = route_name.trim();
            if trimmed_name.is_empty() {
                return Err(ProtocolError::ConfigValidation(
                    "acp.openai_compat.routes key cannot be empty".to_string(),
                ));
            }
            profile.validate(trimmed_name)?;
        }
        if let Some(ref tier) = self.default_tier {
            let trimmed = tier.trim();
            if !trimmed.is_empty() && !self.routes.is_empty() && self.find_route(trimmed).is_none()
            {
                return Err(ProtocolError::ConfigValidation(format!(
                    "acp.openai_compat.default_tier '{trimmed}' does not match any entry in acp.openai_compat.routes"
                )));
            }
        }
        Ok(())
    }

    pub fn effective_base_url(&self) -> String {
        env_non_empty(ENV_ANIMUS_OPENAI_BASE_URL)
            .unwrap_or_else(|| self.base_url.trim().to_string())
    }

    pub fn effective_model(&self) -> String {
        if let Some(env_model) = env_non_empty(ENV_ANIMUS_OPENAI_MODEL) {
            return env_model;
        }
        if let Some(route_key) = self.effective_default_tier() {
            if let Some((_, profile)) = self.find_route(&route_key) {
                let model = profile.model.trim();
                if !model.is_empty() {
                    return model.to_string();
                }
            }
        }
        let direct = self.model.trim();
        if !direct.is_empty() {
            return direct.to_string();
        }
        self.routes
            .values()
            .find_map(|p| {
                let m = p.model.trim();
                (!m.is_empty()).then(|| m.to_string())
            })
            .unwrap_or_default()
    }

    pub fn effective_reasoning_effort(&self) -> Option<String> {
        env_non_empty(ENV_ANIMUS_OPENAI_REASONING_EFFORT)
            .or_else(|| clean_optional(&self.reasoning_effort))
    }

    pub fn effective_default_tier(&self) -> Option<String> {
        env_non_empty(ENV_ANIMUS_OPENAI_ROUTE).or_else(|| clean_optional(&self.default_tier))
    }

    pub fn is_effectively_enabled(&self) -> bool {
        if let Some(raw) = env_non_empty(ENV_ANIMUS_OPENAI_ENABLED) {
            match raw.to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => return true,
                "0" | "false" | "no" | "off" => return false,
                _ => {}
            }
        }
        self.enabled || env_non_empty(ENV_ANIMUS_OPENAI_BASE_URL).is_some()
    }

    pub fn is_configured(&self) -> bool {
        if !self.is_effectively_enabled() {
            return false;
        }
        let base_url = self.effective_base_url();
        let has_base_url = is_valid_http_base_url(&base_url)
            || self.routes.values().any(|p| {
                p.base_url
                    .as_deref()
                    .map(is_valid_http_base_url)
                    .unwrap_or(false)
            });
        has_base_url && !self.effective_model().is_empty()
    }

    pub fn find_route<'a>(
        &'a self,
        raw_key: &str,
    ) -> Option<(&'a str, &'a OpenAiCompatModelProfile)> {
        let needle = normalize_route_key(raw_key);
        if needle.is_empty() {
            return None;
        }
        if let Some((k, v)) = self.routes.get_key_value(raw_key.trim()) {
            return Some((k.as_str(), v));
        }
        self.routes
            .iter()
            .find(|(k, _)| normalize_route_key(k) == needle)
            .map(|(k, v)| (k.as_str(), v))
    }

    pub fn resolve_route(
        &self,
        role_or_tier: Option<&str>,
        model_override: Option<&str>,
        reasoning_override: Option<&str>,
    ) -> Result<OpenAiCompatRouteTarget, ProtocolError> {
        let requested_tier = role_or_tier
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let effective_tier = requested_tier
            .clone()
            .or_else(|| self.effective_default_tier());

        let matched_route = match effective_tier.as_deref() {
            Some(tier) => match self.find_route(tier) {
                Some((key, profile)) => Some((key.to_string(), profile)),
                None if requested_tier.is_some() => {
                    return Err(ProtocolError::ConfigValidation(format!(
                        "unknown openai_compat model route/tier '{tier}'"
                    )));
                }
                None => None,
            },
            None => None,
        };

        let explicit_model = model_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let model = if let Some(m) = explicit_model {
            m
        } else if let Some((_, profile)) = &matched_route {
            profile.model.trim().to_string()
        } else {
            self.effective_model()
        };

        if model.is_empty() {
            return Err(ProtocolError::ConfigValidation(
                "openai_compat model is not configured".to_string(),
            ));
        }

        let base_url = matched_route
            .as_ref()
            .and_then(|(_, profile)| clean_optional(&profile.base_url))
            .unwrap_or_else(|| self.effective_base_url());

        if !is_valid_http_base_url(&base_url) {
            return Err(ProtocolError::ConfigValidation(
                "openai_compat base_url must start with http:// or https://".to_string(),
            ));
        }

        let explicit_reasoning = reasoning_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(ref effort) = explicit_reasoning {
            validate_reasoning_effort(effort, "reasoning_effort")?;
        }

        let reasoning_effort = explicit_reasoning
            .or_else(|| {
                matched_route
                    .as_ref()
                    .and_then(|(_, profile)| clean_optional(&profile.reasoning_effort))
            })
            .or_else(|| self.effective_reasoning_effort());

        let system_prompt = matched_route
            .as_ref()
            .and_then(|(_, profile)| clean_optional(&profile.system_prompt))
            .or_else(|| clean_optional(&self.system_prompt));

        Ok(OpenAiCompatRouteTarget {
            route_key: matched_route.map(|(k, _)| k),
            base_url,
            model,
            reasoning_effort,
            system_prompt,
        })
    }
}

pub fn is_valid_http_base_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && trimmed.len() > "http://".len()
}

pub fn validate_reasoning_effort(raw: &str, field_name: &str) -> Result<(), ProtocolError> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() || !ALLOWED_REASONING_EFFORTS.contains(&normalized.as_str()) {
        return Err(ProtocolError::ConfigValidation(format!(
            "{field_name} '{raw}' is invalid; expected one of: {}",
            ALLOWED_REASONING_EFFORTS.join(", ")
        )));
    }
    Ok(())
}

fn normalize_route_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

fn clean_optional(opt: &Option<String>) -> Option<String> {
    opt.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tiered_config() -> OpenAiCompatConfig {
        let mut routes = BTreeMap::new();
        routes.insert(
            "patrol".to_string(),
            OpenAiCompatModelProfile {
                model: "agy-tui/gemini-4-hydrogen".to_string(),
                reasoning_effort: Some("low".to_string()),
                base_url: None,
                system_prompt: Some("You are a fast patrol assistant.".to_string()),
            },
        );
        routes.insert(
            "verify".to_string(),
            OpenAiCompatModelProfile {
                model: "agy-tui/gemini-4-neon".to_string(),
                reasoning_effort: Some("medium".to_string()),
                base_url: None,
                system_prompt: None,
            },
        );
        routes.insert(
            "debug".to_string(),
            OpenAiCompatModelProfile {
                model: "agy-tui/gemini-4-carbon".to_string(),
                reasoning_effort: Some("high".to_string()),
                base_url: None,
                system_prompt: None,
            },
        );
        OpenAiCompatConfig {
            enabled: true,
            base_url: "http://127.0.0.1:3426/v1".to_string(),
            model: "agy-tui/gemini-4-neon".to_string(),
            api_key: String::new(),
            api_key_env: String::new(),
            timeout_ms: DEFAULT_OPENAI_COMPAT_TIMEOUT_MS,
            max_tool_steps: DEFAULT_OPENAI_COMPAT_MAX_TOOL_STEPS,
            max_response_bytes: DEFAULT_OPENAI_COMPAT_MAX_RESPONSE_BYTES,
            system_prompt: Some("Default system prompt.".to_string()),
            reasoning_effort: Some("medium".to_string()),
            default_tier: Some("verify".to_string()),
            routes,
        }
    }

    #[test]
    fn resolve_route_selects_tiered_models_and_overrides() {
        let cfg = sample_tiered_config();
        assert!(cfg.validate().is_ok());

        let patrol = cfg.resolve_route(Some("patrol"), None, None).unwrap();
        assert_eq!(patrol.route_key.as_deref(), Some("patrol"));
        assert_eq!(patrol.model, "agy-tui/gemini-4-hydrogen");
        assert_eq!(patrol.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(
            patrol.system_prompt.as_deref(),
            Some("You are a fast patrol assistant.")
        );

        let verify = cfg.resolve_route(None, None, None).unwrap();
        assert_eq!(verify.route_key.as_deref(), Some("verify"));
        assert_eq!(verify.model, "agy-tui/gemini-4-neon");
        assert_eq!(verify.reasoning_effort.as_deref(), Some("medium"));
        assert_eq!(
            verify.system_prompt.as_deref(),
            Some("Default system prompt.")
        );

        let debug = cfg
            .resolve_route(Some("DEBUG"), None, Some("xhigh"))
            .unwrap();
        assert_eq!(debug.route_key.as_deref(), Some("debug"));
        assert_eq!(debug.model, "agy-tui/gemini-4-carbon");
        assert_eq!(debug.reasoning_effort.as_deref(), Some("xhigh"));

        let custom = cfg
            .resolve_route(Some("patrol"), Some("agy-tui/gemini-4-neon"), None)
            .unwrap();
        assert_eq!(custom.model, "agy-tui/gemini-4-neon");
        assert_eq!(custom.reasoning_effort.as_deref(), Some("low"));

        assert!(cfg.resolve_route(Some("nonexistent"), None, None).is_err());
    }

    #[test]
    fn validate_rejects_invalid_reasoning_effort_and_unknown_default_tier() {
        let mut cfg = sample_tiered_config();
        cfg.default_tier = Some("missing-tier".to_string());
        assert!(cfg.validate().is_err());

        let mut bad_effort = sample_tiered_config();
        bad_effort.reasoning_effort = Some("turbo".to_string());
        assert!(bad_effort.validate().is_err());
    }

    #[test]
    fn debug_redacts_literal_api_key_but_keeps_varlock_placeholder() {
        let mut cfg = sample_tiered_config();
        cfg.api_key = "demo-token-value-123".to_string();
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("demo-token-value-123"));
        assert!(dbg.contains("[REDACTED]"));

        cfg.api_key = "@secret:OPENAI_KEY".to_string();
        let dbg_varlock = format!("{cfg:?}");
        assert!(dbg_varlock.contains("@secret:OPENAI_KEY"));
    }
}
