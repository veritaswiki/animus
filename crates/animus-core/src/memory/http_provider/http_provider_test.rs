#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use animus_protocol::{MemoryProviderConfig, MemoryProviderKind, VarlockProxyConfig};

    use super::super::transport::{
        bound_recall_records, join_endpoint_path, validate_memory_base_url,
        validate_relative_endpoint_path,
    };
    use super::super::{HttpMemoryDialect, HttpMemoryProvider};
    use crate::memory::spi::{MemoryProvider, MemoryRecord};
    use crate::secret_proxy::SecretStore;

    fn sample_config(
        endpoint: &str,
        extra: BTreeMap<String, serde_json::Value>,
    ) -> MemoryProviderConfig {
        MemoryProviderConfig {
            id: "test-mem".to_string(),
            kind: MemoryProviderKind::HttpMemory,
            endpoint: endpoint.to_string(),
            read_only: false,
            max_active_rules: Some(5),
            session_start_max_bytes: Some(2048),
            extra,
        }
    }

    #[test]
    fn validate_memory_base_url_blocks_ssrf_and_plaintext_remote() {
        for bad in [
            "ftp://example.com",
            "file:///etc/passwd",
            "https://user:pass@example.com",
            "https://metadata.google.internal/computeMetadata/v1",
            "https://metadata.goog./v1",
            "https://METADATA.AZURE.INTERNAL/v1",
            "https://metadata/v1",
            "https://169.254.169.254/latest/meta-data",
            "https://[fe80::1]/v1",
            "https://[fd00:ec2::254]/v1",
            "https://[::ffff:169.254.169.254]/v1",
            "http://memory.example.com/v1",
            "http://10.0.0.5:8080",
        ] {
            assert!(
                validate_memory_base_url(bad).is_err(),
                "expected rejection for {bad}"
            );
        }

        for good in [
            "https://memory.example.com/v1",
            "http://localhost:8080",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
        ] {
            assert!(
                validate_memory_base_url(good).is_ok(),
                "expected acceptance for {good}"
            );
        }
    }

    #[test]
    fn validate_relative_endpoint_path_and_join_enforce_origin() {
        for bad in [
            "",
            "   ",
            "http://evil.example.com/x",
            "//evil.example.com/x",
            "/a/../b",
            "..",
            "/health?a=1",
            "/health#frag",
            "/health\\win",
            "/health\r\nX-Inject: 1",
            "/health\0null",
        ] {
            assert!(
                validate_relative_endpoint_path(bad).is_err(),
                "expected path rejection for {bad:?}"
            );
        }

        let base =
            validate_memory_base_url("https://memory.example.com/prefix/").expect("valid base url");
        let joined = join_endpoint_path(&base, "/recall").expect("valid join");
        assert_eq!(joined.as_str(), "https://memory.example.com/prefix/recall");

        let root_base =
            validate_memory_base_url("https://memory.example.com").expect("valid root base");
        let root_joined = join_endpoint_path(&root_base, "health").expect("valid root join");
        assert_eq!(root_joined.as_str(), "https://memory.example.com/health");
    }

    #[test]
    fn from_config_redacts_auth_and_selects_dialect() {
        let dyn_tok = ["tok", "unit", "placeholder", "99"].join("_");
        let mut extra = BTreeMap::new();
        extra.insert("dialect".to_string(), serde_json::json!("nowledge-mem"));
        extra.insert("auth_token".to_string(), serde_json::json!(dyn_tok));
        extra.insert("deref_path".to_string(), serde_json::json!("/deref"));
        extra.insert("feedback_path".to_string(), serde_json::json!("/feedback"));

        let cfg = sample_config("https://memory.example.com", extra);
        let provider = HttpMemoryProvider::from_config(
            &cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default(),
        )
        .expect("valid provider");
        assert_eq!(provider.dialect(), HttpMemoryDialect::NowledgeMemStyle);
        let caps = provider.capabilities();
        assert!(caps.supports_deref);
        assert!(caps.supports_feedback);
        assert!(caps.supports_writeback);

        let dbg = format!("{provider:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&dyn_tok));

        let empty_cfg = sample_config("   ", BTreeMap::new());
        assert!(HttpMemoryProvider::from_config(
            &empty_cfg,
            &VarlockProxyConfig::default(),
            &SecretStore::default()
        )
        .is_err());
    }

    #[test]
    fn bound_recall_records_enforces_rules_and_utf8_byte_budget() {
        let rec1 = MemoryRecord {
            id: "r1".to_string(),
            title: "t1".to_string(),
            content: "🚀".repeat(10),
            confidence: 0.9,
            space_id: None,
            cas_hash: None,
            tags: Vec::new(),
            created_at: chrono::Utc::now(),
        };
        let rec2 = MemoryRecord {
            id: "r2".to_string(),
            title: "t2".to_string(),
            content: "second".to_string(),
            confidence: 0.8,
            space_id: None,
            cas_hash: None,
            tags: Vec::new(),
            created_at: chrono::Utc::now(),
        };
        let bounded = bound_recall_records(vec![rec1, rec2], Some(2), Some(10));
        assert_eq!(bounded.len(), 1);
        assert!(bounded[0].title.len() + bounded[0].content.len() <= 10);
        assert!(std::str::from_utf8(bounded[0].content.as_bytes()).is_ok());
    }
}
