//! JWS-signed A2A v1.0.1 `AgentCard` builder.

use std::collections::BTreeMap;

use animus_protocol::a2a::{
    extensions, A2aStructuredError, AgentCapabilities, AgentCard, AgentExtension, AgentInterface,
    AgentProvider, AgentSkill, HttpAuthSecurityScheme, SecurityRequirement, SecurityScheme,
    StringList, A2A_WIRE_VERSION,
};
use animus_protocol::ANIMUS_VERSION;

use super::internal_err;
use crate::state::DaemonState;

/// Builds a signed A2A v1.0.1 [`AgentCard`] advertising `JSONRPC` and `HTTP+JSON`
/// interfaces plus all three official Animus extensions (`genui/v1`, `guarded-approval/v1`, `ops-control/v1`).
pub fn build_agent_card(
    state: &DaemonState,
    base_url: &str,
    extended: bool,
) -> Result<AgentCard, A2aStructuredError> {
    let trimmed = base_url.trim_end_matches('/');
    let mut skills = vec![
        AgentSkill {
            id: "coding-session".to_string(),
            name: "ACP Coding & Self-Evolution Session".to_string(),
            description: "Executes tasks via isolated Antigravity ACP with FreeHand context engineering and Tier 1/2 GenUI output.".to_string(),
            tags: vec![
                "coding".to_string(),
                "acp".to_string(),
                "genui".to_string(),
                "harness".to_string(),
            ],
            examples: vec!["Analyze workspace tests and render status card".to_string()],
            input_modes: vec!["text/plain".to_string(), "application/json".to_string()],
            output_modes: vec![
                "text/plain".to_string(),
                extensions::MEDIA_TYPE_CARD.to_string(),
                "application/json".to_string(),
            ],
            security_requirements: Vec::new(),
        },
        AgentSkill {
            id: "ops-control".to_string(),
            name: "Harness Lifecycle & Deploy Control".to_string(),
            description: "Inspect daemon health, trigger channel-scoped deploy, restart daemon, or roll back release.".to_string(),
            tags: vec!["ops".to_string(), "deploy".to_string(), "rollback".to_string()],
            examples: vec!["ops.status".to_string()],
            input_modes: vec!["application/json".to_string()],
            output_modes: vec!["application/json".to_string(), "text/plain".to_string()],
            security_requirements: vec![SecurityRequirement {
                schemes: BTreeMap::from([(
                    "animusBearer".to_string(),
                    StringList {
                        list: vec!["ops:admin".to_string()],
                    },
                )]),
            }],
        },
    ];

    if extended {
        skills.push(AgentSkill {
            id: "guarded-approval".to_string(),
            name: "Guarded Diff & Evolution HITL Approval".to_string(),
            description: "Resume TASK_STATE_INPUT_REQUIRED challenges with cryptographically bound diffSha256 decisions.".to_string(),
            tags: vec!["approval".to_string(), "hitl".to_string(), "evolution".to_string()],
            examples: Vec::new(),
            input_modes: vec!["application/json".to_string()],
            output_modes: vec![
                extensions::MEDIA_TYPE_APPROVAL_CHALLENGE.to_string(),
                extensions::MEDIA_TYPE_CARD.to_string(),
            ],
            security_requirements: Vec::new(),
        });
    }

    let mut genui_params = BTreeMap::new();
    genui_params.insert(
        "tiers".to_string(),
        serde_json::json!(["card_schema", "ui_template", "html_widget"]),
    );
    genui_params.insert("maxInlineBytes".to_string(), serde_json::json!(65536));

    let mut ops_params = BTreeMap::new();
    ops_params.insert(
        "channel".to_string(),
        serde_json::json!(state.spec.channel.as_str()),
    );
    ops_params.insert(
        "generation".to_string(),
        serde_json::json!(state.hot_reload_generation()),
    );

    let live_cfg = state.current_config();
    let jsonrpc_url = if trimmed.contains("/a2a/") || trimmed.ends_with("/a2a") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/a2a")
    };

    let mut card = AgentCard {
        name: format!("{} ({})", live_cfg.a2a.agent_name, state.spec.channel),
        description: live_cfg.a2a.agent_description,
        supported_interfaces: vec![
            AgentInterface {
                url: jsonrpc_url,
                protocol_binding: "JSONRPC".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some(state.harness_id.clone()),
            },
            AgentInterface {
                url: trimmed.to_string(),
                protocol_binding: "HTTP+JSON".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some(state.harness_id.clone()),
            },
        ],
        provider: Some(AgentProvider {
            organization: "Animus Open Source".to_string(),
            url: "https://animus.wiki".to_string(),
        }),
        version: ANIMUS_VERSION.to_string(),
        documentation_url: Some("https://animus.wiki/docs/a2a".to_string()),
        icon_url: None,
        capabilities: AgentCapabilities {
            streaming: Some(true),
            push_notifications: Some(false),
            extended_agent_card: Some(true),
            extensions: vec![
                AgentExtension {
                    uri: extensions::GENUI_V1.to_string(),
                    description: Some(
                        "Tier 1 CardSchema & Tier 2 sandboxed UiArtifactRef rendering".to_string(),
                    ),
                    required: false,
                    params: genui_params,
                },
                AgentExtension {
                    uri: extensions::GUARDED_APPROVAL_V1.to_string(),
                    description: Some(
                        "Cryptographically bound HITL approval over TASK_STATE_INPUT_REQUIRED"
                            .to_string(),
                    ),
                    required: false,
                    params: BTreeMap::new(),
                },
                AgentExtension {
                    uri: extensions::OPS_CONTROL_V1.to_string(),
                    description: Some(
                        "Channel-isolated deploy/restart/rollback lifecycle control".to_string(),
                    ),
                    required: false,
                    params: ops_params,
                },
            ],
        },
        security_schemes: BTreeMap::from([(
            "animusBearer".to_string(),
            SecurityScheme::HttpAuth(HttpAuthSecurityScheme {
                description: Some(
                    "Short-lived Ed25519-signed Harness JWT or Cloudflare Access session"
                        .to_string(),
                ),
                scheme: "Bearer".to_string(),
                bearer_format: Some("JWT".to_string()),
            }),
        )]),
        security_requirements: vec![SecurityRequirement {
            schemes: BTreeMap::from([(
                "animusBearer".to_string(),
                StringList {
                    list: vec!["a2a:invoke".to_string()],
                },
            )]),
        }],
        default_input_modes: vec!["text/plain".to_string(), "application/json".to_string()],
        default_output_modes: vec![
            "text/plain".to_string(),
            "application/json".to_string(),
            extensions::MEDIA_TYPE_CARD.to_string(),
        ],
        skills,
        signatures: Vec::new(),
    };

    state
        .identity
        .sign_agent_card(&mut card)
        .map_err(internal_err)?;
    Ok(card)
}
