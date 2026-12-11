use animus_protocol::config::MAX_CONTROL_PLANE_TOOLS;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const MCP_SESSION_HEADER: &str = "Mcp-Session-Id";
pub const MAX_CONTROL_PLANE_SCHEMA_TOKENS: usize = 900;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlPlaneToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

pub fn control_plane_tools() -> Vec<ControlPlaneToolDescriptor> {
    let mut tools = vec![
        ControlPlaneToolDescriptor {
            name: "animus_render_ui".to_string(),
            description: "Render turn UI. Prefer card_schema (Tier 1). Use html_widget (Tier 2: offline self-contained, no http/https links, no 100vh/h-screen, inline <=450px) only for rich charts/diagrams. Returns UiArtifactRef only.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["mode"],
                "properties": {
                    "session_id": { "type": "string" },
                    "mode": { "type": "string", "enum": ["card_schema", "html_widget"] },
                    "card": {
                        "type": "object",
                        "required": ["blocks"],
                        "properties": {
                            "schema_version": { "type": "string" },
                            "title": { "type": "string" },
                            "subtitle": { "type": "string" },
                            "blocks": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "required": ["type"],
                                    "properties": {
                                        "type": {
                                            "type": "string",
                                            "enum": ["summary", "kpi_row", "compare_table", "diff_approval", "dag_status", "code_block", "action_bar"]
                                        }
                                    }
                                }
                            }
                        }
                    },
                    "widget": {
                        "type": "object",
                        "required": ["kind", "title"],
                        "properties": {
                            "kind": { "type": "string", "enum": ["ui_template", "html_widget"] },
                            "title": { "type": "string" },
                            "template_uri": { "type": "string", "pattern": "^ui://" },
                            "structured_content": { "type": "object" },
                            "html": { "type": "string" },
                            "summary": { "type": "string" },
                            "max_height_px": { "type": "integer", "maximum": 1800 }
                        }
                    }
                }
            }),
        },
        ControlPlaneToolDescriptor {
            name: "animus_control".to_string(),
            description: "Control harness session lifecycle: context_rollover (write handoff and start clean ACP session), spawn_child_session, or request_approval (Guarded HITL).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["context_rollover", "spawn_child_session", "request_approval"] },
                    "session_id": { "type": "string" },
                    "handoff_summary": { "type": "string" },
                    "prompt": { "type": "string" },
                    "task_id": { "type": "string" },
                    "approval_action": { "type": "string" },
                    "diff": { "type": "string" },
                    "lane": { "type": "string", "enum": ["open", "guarded", "closed"] }
                }
            }),
        },
    ];

    tools.truncate(MAX_CONTROL_PLANE_TOOLS);
    tools
}

pub fn estimate_schema_tokens(tools: &[ControlPlaneToolDescriptor]) -> usize {
    if tools.is_empty() {
        return 0;
    }
    let serialized = serde_json::to_string(tools).unwrap_or_default();
    ((serialized.len() as f64) / 3.5).ceil() as usize
}
