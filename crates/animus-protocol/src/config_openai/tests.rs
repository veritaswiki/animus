#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;

    use super::super::*;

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
            base_url: "http://127.0.0.1:8080/v1".to_string(),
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
        let sample_val = ["demo", "val", "123"].join("-");
        cfg.api_key.push_str(&sample_val);
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains(&sample_val));
        assert!(dbg.contains("[REDACTED]"));

        let placeholder = format!("{DEFAULT_VARLOCK_PLACEHOLDER_PREFIX}openai_key");
        cfg.api_key.clear();
        cfg.api_key.push_str(&placeholder);
        let dbg_varlock = format!("{cfg:?}");
        assert!(dbg_varlock.contains(&placeholder));

        let tainted = format!("{placeholder} leaked");
        cfg.api_key.clear();
        cfg.api_key.push_str(&tainted);
        let dbg_tainted = format!("{cfg:?}");
        assert!(!dbg_tainted.contains("leaked"));
        assert!(dbg_tainted.contains("[REDACTED]"));

        cfg.api_key.clear();
        cfg.api_key.push_str("   ");
        let dbg_empty = format!("{cfg:?}");
        assert!(!dbg_empty.contains("[REDACTED]"));
    }

    #[test]
    fn http_base_url_rejects_empty_host_and_control_chars() {
        assert!(is_valid_http_base_url("http://127.0.0.1:8080/v1"));
        assert!(is_valid_http_base_url("  https://api.example.com/v1  "));
        assert!(!is_valid_http_base_url("http://"));
        assert!(!is_valid_http_base_url("https://"));
        assert!(!is_valid_http_base_url("http:///v1"));
        assert!(!is_valid_http_base_url("http://:8080"));
        assert!(!is_valid_http_base_url("ftp://example.com"));
        assert!(!is_valid_http_base_url(
            "https://example.com/v1\nX-Inject: 1"
        ));
        assert!(!is_valid_http_base_url("http://example.com /v1"));
        assert!(!is_valid_http_base_url("http://example.com\0/v1"));
    }

    #[test]
    fn validate_enforces_numeric_and_route_boundaries() {
        let mut cfg = sample_tiered_config();
        cfg.timeout_ms = 0;
        assert!(cfg.validate().is_err());
        cfg.timeout_ms = 1;
        assert!(cfg.validate().is_ok());

        cfg.max_tool_steps = 0;
        assert!(cfg.validate().is_err());
        cfg.max_tool_steps = MAX_OPENAI_COMPAT_TOOL_STEPS + 1;
        assert!(cfg.validate().is_err());
        cfg.max_tool_steps = MAX_OPENAI_COMPAT_TOOL_STEPS;
        assert!(cfg.validate().is_ok());

        cfg.max_response_bytes = MIN_OPENAI_COMPAT_RESPONSE_BYTES - 1;
        assert!(cfg.validate().is_err());
        cfg.max_response_bytes = MIN_OPENAI_COMPAT_RESPONSE_BYTES;
        assert!(cfg.validate().is_ok());

        cfg.routes.insert(
            "   ".to_string(),
            OpenAiCompatModelProfile {
                model: "m".to_string(),
                ..Default::default()
            },
        );
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn route_lookup_normalizes_case_and_underscores_and_overrides_base_url() {
        let mut cfg = sample_tiered_config();
        cfg.routes.insert(
            "fast-code".to_string(),
            OpenAiCompatModelProfile {
                model: "model-fc".to_string(),
                reasoning_effort: Some("minimal".to_string()),
                base_url: Some("https://alt.example.com/v1".to_string()),
                system_prompt: None,
            },
        );

        let target = cfg.resolve_route(Some("  FAST_CODE "), None, None).unwrap();
        assert_eq!(target.route_key.as_deref(), Some("fast-code"));
        assert_eq!(target.model, "model-fc");
        assert_eq!(target.base_url, "https://alt.example.com/v1");
        assert_eq!(target.reasoning_effort.as_deref(), Some("minimal"));
        assert_eq!(
            target.system_prompt.as_deref(),
            Some("Default system prompt.")
        );

        assert!(cfg
            .resolve_route(Some("fast_code"), None, Some("invalid-effort"))
            .is_err());
    }

    #[test]
    fn resolve_route_rejects_missing_model_or_invalid_base_url() {
        let mut cfg = OpenAiCompatConfig::default();
        cfg.enabled = true;
        cfg.base_url = "https://api.example.com/v1".to_string();
        assert!(cfg.resolve_route(None, None, None).is_err());

        cfg.model = "demo-model".to_string();
        cfg.base_url = "https://".to_string();
        assert!(cfg.resolve_route(None, None, None).is_err());
    }
}
