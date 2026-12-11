use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::channel::Channel;
use crate::error::ProtocolError;
use crate::mesh::{
    AcpProviderCapabilities, AcpProviderKind, HotReloadReport, HotReloadRequest,
    MeshAgentDescriptor, MeshAgentStatus, MeshControlAction, MeshDispatchRequest,
    MeshDispatchResponse, MeshDispatchStatus, MeshHostSummary, MeshTransportKind,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn provider_kind_all_metadata_and_capabilities_matrix() -> TestResult {
    assert_eq!(AcpProviderKind::default(), AcpProviderKind::Antigravity);
    assert_eq!(AcpProviderKind::ALL.len(), 7);
    let unique: BTreeSet<AcpProviderKind> = AcpProviderKind::ALL.into_iter().collect();
    assert_eq!(unique.len(), 7);

    let expected = [
        (
            AcpProviderKind::Antigravity,
            "antigravity",
            "agy",
            true,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: true,
            },
        ),
        (
            AcpProviderKind::ClaudeCode,
            "claude-code",
            "claude",
            false,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: false,
            },
        ),
        (
            AcpProviderKind::Codex,
            "codex",
            "codex",
            false,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: false,
                forbid_custom_agent_flag: false,
            },
        ),
        (
            AcpProviderKind::Pi,
            "pi",
            "pi",
            false,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: false,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: false,
            },
        ),
        (
            AcpProviderKind::OpenCode,
            "opencode",
            "opencode",
            false,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: false,
            },
        ),
        (
            AcpProviderKind::OpenAiCompat,
            "openai-compat",
            "",
            false,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: false,
                json_schema_output: true,
                interactive_steer: false,
                fork_session: false,
                forbid_custom_agent_flag: false,
            },
        ),
        (
            AcpProviderKind::Custom,
            "custom",
            "",
            false,
            AcpProviderCapabilities {
                streaming: true,
                mcp_http: false,
                json_schema_output: false,
                interactive_steer: false,
                fork_session: false,
                forbid_custom_agent_flag: false,
            },
        ),
    ];

    for (kind, wire, bin, forbid, caps) in expected {
        assert_eq!(kind.as_str(), wire);
        assert_eq!(kind.to_string(), wire);
        assert_eq!(kind.default_binary(), bin);
        assert_eq!(kind.forbid_custom_agent_flag(), forbid);
        assert_eq!(kind.default_capabilities(), caps);
        assert_eq!(kind.default_capabilities().forbid_custom_agent_flag, forbid);

        let encoded = serde_json::to_string(&kind)?;
        assert_eq!(encoded, format!("\"{wire}\""));
        let decoded: AcpProviderKind = serde_json::from_str(&encoded)?;
        assert_eq!(decoded, kind);
        assert_eq!(AcpProviderKind::parse(wire)?, kind);
    }
    Ok(())
}

#[test]
fn provider_kind_aliases_whitespace_case_and_adversarial_rejections() -> TestResult {
    for (raw, expected) in [
        ("  ANTIGRAVITY \n", AcpProviderKind::Antigravity),
        ("Claude_Code", AcpProviderKind::ClaudeCode),
        ("OPEN-CODE", AcpProviderKind::OpenCode),
        ("open_code", AcpProviderKind::OpenCode),
        ("OPENAI_COMPAT", AcpProviderKind::OpenAiCompat),
        ("openai", AcpProviderKind::OpenAiCompat),
        ("\tCUSTOM ", AcpProviderKind::Custom),
    ] {
        assert_eq!(AcpProviderKind::parse(raw)?, expected);
    }

    for (wire_alias, expected) in [
        ("\"claude_code\"", AcpProviderKind::ClaudeCode),
        ("\"open-code\"", AcpProviderKind::OpenCode),
        ("\"open_code\"", AcpProviderKind::OpenCode),
        ("\"openai_compat\"", AcpProviderKind::OpenAiCompat),
    ] {
        let decoded: AcpProviderKind = serde_json::from_str(wire_alias)?;
        assert_eq!(decoded, expected);
        let canonical = serde_json::to_string(&decoded)?;
        assert_eq!(canonical, format!("\"{}\"", expected.as_str()));
    }

    for invalid in [
        "",
        "   ",
        "unknown-provider",
        "antigravity --custom foo",
        "codex\0",
        "codex\r\nextra",
        "claude-code;rm -rf /",
        "🤖",
    ] {
        assert!(
            matches!(
                AcpProviderKind::parse(invalid),
                Err(ProtocolError::ConfigValidation(_))
            ),
            "expected ConfigValidation for {invalid:?}"
        );
    }
    Ok(())
}

#[test]
fn mesh_control_action_roundtrip_case_and_rejections() -> TestResult {
    assert_eq!(MeshControlAction::default(), MeshControlAction::Prompt);
    assert_eq!(MeshControlAction::ALL.len(), 6);
    for action in MeshControlAction::ALL {
        let wire = action.as_str();
        assert_eq!(action.to_string(), wire);
        assert_eq!(MeshControlAction::parse(wire)?, action);
        assert_eq!(
            MeshControlAction::parse(&format!("  {} \t", wire.to_ascii_uppercase()))?,
            action
        );
        let json = serde_json::to_string(&action)?;
        assert_eq!(json, format!("\"{wire}\""));
        let back: MeshControlAction = serde_json::from_str(&json)?;
        assert_eq!(back, action);
    }
    for invalid in ["", "   ", "reboot", "prompt\0", "steer\nextra", "中断"] {
        assert!(matches!(
            MeshControlAction::parse(invalid),
            Err(ProtocolError::ConfigValidation(_))
        ));
    }
    Ok(())
}

#[test]
fn mesh_status_transport_and_dto_wire_contracts() -> TestResult {
    assert_eq!(MeshAgentStatus::default(), MeshAgentStatus::Offline);
    assert_eq!(MeshTransportKind::default(), MeshTransportKind::Local);

    for (val, wire) in [
        (serde_json::to_value(MeshAgentStatus::Ready)?, "ready"),
        (serde_json::to_value(MeshAgentStatus::Busy)?, "busy"),
        (serde_json::to_value(MeshAgentStatus::Offline)?, "offline"),
        (serde_json::to_value(MeshAgentStatus::Degraded)?, "degraded"),
        (serde_json::to_value(MeshTransportKind::Local)?, "local"),
        (
            serde_json::to_value(MeshTransportKind::RelayWs)?,
            "relay_ws",
        ),
        (
            serde_json::to_value(MeshTransportKind::DirectA2a)?,
            "direct_a2a",
        ),
        (
            serde_json::to_value(MeshDispatchStatus::Accepted)?,
            "accepted",
        ),
        (
            serde_json::to_value(MeshDispatchStatus::Running)?,
            "running",
        ),
        (
            serde_json::to_value(MeshDispatchStatus::Completed)?,
            "completed",
        ),
        (serde_json::to_value(MeshDispatchStatus::Failed)?, "failed"),
        (
            serde_json::to_value(MeshDispatchStatus::Rejected)?,
            "rejected",
        ),
    ] {
        assert_eq!(val, Value::String(wire.to_string()));
    }

    let req = MeshDispatchRequest {
        target_host_id: "host-1".to_string(),
        target_provider: AcpProviderKind::Antigravity,
        target_agent_id: None,
        session_id: None,
        action: MeshControlAction::Prompt,
        prompt: None,
        cwd: None,
        metadata: BTreeMap::new(),
    };
    let req_json = serde_json::to_value(&req)?;
    assert_eq!(req_json["targetHostId"], "host-1");
    assert_eq!(req_json["targetProvider"], "antigravity");
    assert_eq!(req_json["action"], "prompt");
    assert!(req_json.get("targetAgentId").is_none());
    assert!(req_json.get("metadata").is_none());

    let host = MeshHostSummary {
        host_id: "h1".to_string(),
        hostname: "node".to_string(),
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        channel: Channel::default(),
        version: "1.0.0".to_string(),
        online: true,
        transport: MeshTransportKind::Local,
        endpoint_url: None,
        last_seen_at: "2026-01-01T00:00:00Z".to_string(),
        agents: vec![MeshAgentDescriptor {
            agent_id: "a1".to_string(),
            host_id: "h1".to_string(),
            provider: AcpProviderKind::Antigravity,
            display_name: "Agy".to_string(),
            version: "1.0".to_string(),
            available: true,
            status: MeshAgentStatus::Ready,
            active_sessions: 1,
            capabilities: AcpProviderKind::Antigravity.default_capabilities(),
            tags: vec!["primary".to_string()],
        }],
        active_session_count: 1,
    };
    let host_json = serde_json::to_value(&host)?;
    assert!(host_json.get("endpointUrl").is_none());
    assert_eq!(host_json["activeSessionCount"], 1);
    let host_back: MeshHostSummary = serde_json::from_value(host_json)?;
    assert_eq!(host_back, host);

    let resp = MeshDispatchResponse {
        dispatch_id: "d1".to_string(),
        host_id: "h1".to_string(),
        agent_id: "a1".to_string(),
        provider: AcpProviderKind::Codex,
        session_id: "s1".to_string(),
        task_id: None,
        status: MeshDispatchStatus::Completed,
        reply: Some("ok".to_string()),
        genui_cards: Vec::new(),
        error: None,
        latency_ms: 12,
    };
    let resp_json = serde_json::to_value(&resp)?;
    assert!(resp_json.get("taskId").is_none());
    assert!(resp_json.get("error").is_none());
    assert_eq!(resp_json["latencyMs"], 12);
    let resp_back: MeshDispatchResponse = serde_json::from_value(resp_json)?;
    assert_eq!(resp_back, resp);
    Ok(())
}

#[test]
fn hot_reload_request_and_report_defaults_and_overrides() -> TestResult {
    let from_empty: HotReloadRequest = serde_json::from_str("{}")?;
    assert_eq!(from_empty, HotReloadRequest::default());
    assert!(from_empty.reload_config);
    assert!(from_empty.reload_harness);
    assert!(from_empty.reload_memory);
    assert!(from_empty.reason.is_none());

    let encoded_default = serde_json::to_value(&from_empty)?;
    assert!(encoded_default.get("reason").is_none());

    let overridden: HotReloadRequest = serde_json::from_value(json!({
        "reason": "manual",
        "reloadConfig": false,
        "reloadHarness": true,
        "reloadMemory": false
    }))?;
    assert_eq!(overridden.reason.as_deref(), Some("manual"));
    assert!(!overridden.reload_config);
    assert!(overridden.reload_harness);
    assert!(!overridden.reload_memory);

    let report: HotReloadReport = serde_json::from_value(json!({
        "reloadId": "r1",
        "reloadedAt": "2026-01-01T00:00:00Z",
        "generation": 2,
        "activeGeneCount": 3,
        "activeRuleCount": 4,
        "agentCardRebuilt": true
    }))?;
    assert!(report.reloaded_components.is_empty());
    assert!(report.warnings.is_empty());
    assert_eq!(report.generation, 2);
    Ok(())
}
