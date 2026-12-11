use std::collections::BTreeMap;
use std::time::Duration;

use animus_protocol::{MemoryProviderConfig, MemoryProviderKind};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::error::CoreError;

use super::codec::{clamp_recall_score, inspect_mcp_response, validate_mcp_session_id};
use super::{
    matches_external_memory_config, parse_recall_hits, ExternalMemoryClient,
    ExternalMemoryProviderConfig,
};

fn sample_cfg(base_url: &str, token: Option<&str>) -> ExternalMemoryProviderConfig {
    ExternalMemoryProviderConfig {
        provider_id: "ext-mem".to_string(),
        base_url: base_url.to_string(),
        space_id: "workspace".to_string(),
        auth_token: token.map(|t| Zeroizing::new(t.to_string())),
        read_timeout: Duration::from_millis(1500),
        write_timeout: Duration::from_millis(3000),
        max_active_rules: Some(64),
        session_start_max_bytes: Some(4096),
        read_only: false,
    }
}

fn provider_cfg(id: &str, kind: MemoryProviderKind, dialect: Option<&str>) -> MemoryProviderConfig {
    let mut extra = BTreeMap::new();
    if let Some(d) = dialect {
        extra.insert("dialect".to_string(), Value::String(d.to_string()));
    }
    MemoryProviderConfig {
        id: id.to_string(),
        kind,
        endpoint: "https://example.invalid".to_string(),
        max_active_rules: None,
        session_start_max_bytes: None,
        read_only: false,
        extra,
    }
}

#[test]
fn validate_mcp_session_id_boundaries_and_control_chars() {
    assert!(validate_mcp_session_id("").is_err());
    let exact_256 = "a".repeat(256);
    assert_eq!(
        validate_mcp_session_id(&exact_256).ok().as_deref(),
        Some(exact_256.as_str())
    );
    assert!(validate_mcp_session_id(&"a".repeat(257)).is_err());

    let printable: String = (0x21u8..=0x7Eu8).map(char::from).collect();
    assert!(validate_mcp_session_id(&printable).is_ok());

    for bad in [
        "abc\r\nX-Injected: 1",
        "abc\ndef",
        "abc\0def",
        "abc\tdef",
        "abc def",
        "abc\x7fdef",
        "café",
        "session-🚀",
    ] {
        assert!(
            validate_mcp_session_id(bad).is_err(),
            "expected rejection for {bad:?}"
        );
    }
}

#[test]
fn matches_external_memory_config_kind_id_and_dialect_scoping() {
    for kind_alias in [
        "EXTERNAL_MEMORY",
        "external-memory",
        "mcp_memory",
        "MCP-MEMORY",
    ] {
        assert!(matches_external_memory_config(&provider_cfg(
            "custom-id",
            MemoryProviderKind::Custom(kind_alias.to_string()),
            None,
        )));
    }
    for id_alias in ["external_memory", "External-Memory", "mcp-memory"] {
        assert!(matches_external_memory_config(&provider_cfg(
            id_alias,
            MemoryProviderKind::Custom("other".to_string()),
            None,
        )));
    }
    assert!(matches_external_memory_config(&provider_cfg(
        "other",
        MemoryProviderKind::Custom("other".to_string()),
        Some("STREAMABLE_HTTP_MCP"),
    )));
    assert!(!matches_external_memory_config(&provider_cfg(
        "streamable_http_mcp",
        MemoryProviderKind::Custom("streamable_http_mcp".to_string()),
        None,
    )));
}

#[test]
fn debug_redacts_auth_token_and_client_validates_url_and_statuses(
) -> Result<(), Box<dyn std::error::Error>> {
    let cfg = sample_cfg("https://example.invalid", Some("super-secret-value-999"));
    let dbg = format!("{cfg:?}");
    assert!(dbg.contains("[REDACTED]"));
    assert!(!dbg.contains("super-secret-value-999"));

    assert!(ExternalMemoryClient::new(&sample_cfg("   ", None)).is_err());
    assert!(ExternalMemoryClient::new(&sample_cfg("ftp://example.invalid", None)).is_err());

    let client = ExternalMemoryClient::new(&cfg)?;
    assert!(matches!(
        client.map_status("recall", 401),
        CoreError::Unauthorized(_)
    ));
    assert!(matches!(
        client.map_status("recall", 403),
        CoreError::Unauthorized(_)
    ));
    assert!(matches!(
        client.map_status("ingest", 422),
        CoreError::MemoryError(msg) if msg.contains("ingress firewall")
    ));
    assert!(matches!(
        client.map_status("recall", 500),
        CoreError::MemoryError(_)
    ));
    Ok(())
}

#[test]
fn parse_recall_hits_priority_clamping_truncation_and_limits() {
    assert_eq!(clamp_recall_score(Some(-0.5)), 0.0);
    assert_eq!(clamp_recall_score(Some(1.7)), 1.0);
    assert_eq!(clamp_recall_score(Some(f64::NAN)), 0.8);
    assert_eq!(clamp_recall_score(Some(f64::INFINITY)), 0.8);
    assert_eq!(clamp_recall_score(None), 0.8);

    let big_utf8 = "🦀".repeat(400);
    let body = json!({
        "hits": [
            { "atom_id": "a1", "clause": "from-clause", "summary": "s", "text": "t", "score": 1.5 },
            { "atom_id": "a2", "summary": "from-summary", "text": "t", "score": -0.2 },
            { "text": big_utf8 }
        ]
    });

    assert!(parse_recall_hits(&body, "sp", 0).is_empty());
    assert!(parse_recall_hits(&json!({"hits": "not-an-array"}), "sp", 5).is_empty());

    let limited = parse_recall_hits(&body, "sp", 2);
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].id, "a1");
    assert_eq!(limited[0].content, "from-clause");
    assert_eq!(limited[0].confidence, 1.0);
    assert_eq!(limited[1].content, "from-summary");
    assert_eq!(limited[1].confidence, 0.0);

    let all = parse_recall_hits(&body, "sp", 10);
    assert_eq!(all.len(), 3);
    assert_eq!(all[2].id, "unknown");
    assert_eq!(all[2].confidence, 0.8);
    assert!(all[2].content.len() <= 1024);
    assert!(std::str::from_utf8(all[2].content.as_bytes()).is_ok());
}

#[test]
fn inspect_mcp_response_handles_auth_retry_and_is_error() {
    let unauth = json!({"error": {"code": -32003, "message": "forbidden"}});
    assert!(matches!(
        inspect_mcp_response("recall", 0, unauth),
        Err(CoreError::Unauthorized(_))
    ));

    let session_err = json!({"error": {"code": -32000, "message": "Expired SESSION token"}});
    assert_eq!(
        inspect_mcp_response("recall", 0, session_err.clone()).ok(),
        Some(None)
    );
    assert!(matches!(
        inspect_mcp_response("recall", 1, session_err),
        Err(CoreError::MemoryError(_))
    ));

    let is_err = json!({"result": {"isError": true}});
    assert!(matches!(
        inspect_mcp_response("recall", 0, is_err),
        Err(CoreError::MemoryError(_))
    ));

    let ok_val = json!({"result": {"content": []}});
    assert_eq!(
        inspect_mcp_response("recall", 0, ok_val.clone()).ok(),
        Some(Some(ok_val))
    );
}
