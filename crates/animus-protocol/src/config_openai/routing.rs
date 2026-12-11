use crate::error::ProtocolError;

use super::{
    is_valid_http_base_url, validate_reasoning_effort, OpenAiCompatConfig,
    OpenAiCompatModelProfile, OpenAiCompatRouteTarget, ENV_ANIMUS_OPENAI_BASE_URL,
    ENV_ANIMUS_OPENAI_ENABLED, ENV_ANIMUS_OPENAI_MODEL, ENV_ANIMUS_OPENAI_REASONING_EFFORT,
    ENV_ANIMUS_OPENAI_ROUTE,
};

impl OpenAiCompatConfig {
    pub fn effective_base_url(&self) -> String {
        env_non_empty(ENV_ANIMUS_OPENAI_BASE_URL)
            .unwrap_or_else(|| self.base_url.trim().to_string())
    }

    pub fn effective_model(&self) -> String {
        env_non_empty(ENV_ANIMUS_OPENAI_MODEL)
            .or_else(|| {
                self.effective_default_tier()
                    .and_then(|k| self.find_route(&k))
                    .and_then(|(_, p)| clean_str(Some(p.model.as_str())))
            })
            .or_else(|| clean_str(Some(self.model.as_str())))
            .or_else(|| {
                self.routes
                    .values()
                    .find_map(|p| clean_str(Some(p.model.as_str())))
            })
            .unwrap_or_default()
    }

    pub fn effective_reasoning_effort(&self) -> Option<String> {
        env_non_empty(ENV_ANIMUS_OPENAI_REASONING_EFFORT)
            .or_else(|| clean_str(self.reasoning_effort.as_deref()))
    }

    pub fn effective_default_tier(&self) -> Option<String> {
        env_non_empty(ENV_ANIMUS_OPENAI_ROUTE).or_else(|| clean_str(self.default_tier.as_deref()))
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
        let has_base_url = is_valid_http_base_url(&self.effective_base_url())
            || self
                .routes
                .values()
                .any(|p| p.base_url.as_deref().is_some_and(is_valid_http_base_url));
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
        let requested_tier = clean_str(role_or_tier);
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

        let model = clean_str(model_override)
            .or_else(|| {
                matched_route
                    .as_ref()
                    .map(|(_, p)| p.model.trim().to_string())
            })
            .unwrap_or_else(|| self.effective_model());
        if model.is_empty() {
            return Err(ProtocolError::ConfigValidation(
                "openai_compat model is not configured".to_string(),
            ));
        }

        let base_url = matched_route
            .as_ref()
            .and_then(|(_, p)| clean_str(p.base_url.as_deref()))
            .unwrap_or_else(|| self.effective_base_url());
        if !is_valid_http_base_url(&base_url) {
            return Err(ProtocolError::ConfigValidation(
                "openai_compat base_url must start with http:// or https://".to_string(),
            ));
        }

        let explicit_reasoning = clean_str(reasoning_override);
        if let Some(ref effort) = explicit_reasoning {
            validate_reasoning_effort(effort, "reasoning_effort")?;
        }

        let reasoning_effort = explicit_reasoning
            .or_else(|| {
                matched_route
                    .as_ref()
                    .and_then(|(_, p)| clean_str(p.reasoning_effort.as_deref()))
            })
            .or_else(|| self.effective_reasoning_effort());

        let system_prompt = matched_route
            .as_ref()
            .and_then(|(_, p)| clean_str(p.system_prompt.as_deref()))
            .or_else(|| clean_str(self.system_prompt.as_deref()));

        Ok(OpenAiCompatRouteTarget {
            route_key: matched_route.map(|(k, _)| k),
            base_url,
            model,
            reasoning_effort,
            system_prompt,
        })
    }
}

fn normalize_route_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

fn clean_str(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .and_then(|v| clean_str(Some(v.as_str())))
}
