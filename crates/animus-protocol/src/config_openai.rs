use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;
use crate::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;

mod routing;

#[cfg(test)]
mod tests;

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
            validate_optional_http_url(
                url,
                &format!("acp.openai_compat.routes.{route_name}.base_url"),
            )?;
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
        let trimmed_key = self.api_key.trim();
        let masked_key = match trimmed_key.strip_prefix(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
            _ if trimmed_key.is_empty() => "",
            Some(rest)
                if !rest.is_empty()
                    && !rest.chars().any(|c| c.is_whitespace() || c.is_control()) =>
            {
                trimmed_key
            }
            _ => "[REDACTED]",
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
        validate_optional_http_url(&self.base_url, "acp.openai_compat.base_url")?;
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
}

fn validate_optional_http_url(raw: &str, field_name: &str) -> Result<(), ProtocolError> {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && !is_valid_http_base_url(trimmed) {
        return Err(ProtocolError::ConfigValidation(format!(
            "{field_name} must start with http:// or https://"
        )));
    }
    Ok(())
}

pub fn is_valid_http_base_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    else {
        return false;
    };
    !trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        && rest
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|host| !host.is_empty() && !host.starts_with(':'))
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
