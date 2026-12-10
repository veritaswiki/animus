use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcpSessionUpdateEvent {
    pub session_id: String,
    pub update: AcpSessionUpdate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AcpSessionUpdate {
    AgentMessageChunk {
        text: String,
    },
    AgentThoughtChunk {
        text: String,
    },
    ToolCall {
        tool_call_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_input: Option<serde_json::Value>,
    },
    ToolCallUpdate {
        tool_call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_input: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_output: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff: Option<serde_json::Value>,
    },
    UsageUpdate {
        #[serde(default)]
        used: u64,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        input_tokens: u64,
        #[serde(default)]
        output_tokens: u64,
        #[serde(default)]
        cache_read_tokens: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost: Option<f64>,
    },
    Plan {
        entries: Vec<serde_json::Value>,
    },
    ConfigOptionUpdate {
        options: Vec<serde_json::Value>,
    },
    CurrentModeUpdate {
        mode_id: String,
    },
    AvailableCommandsUpdate {
        commands: Vec<serde_json::Value>,
    },
    Unknown {
        update_type: String,
        raw: serde_json::Value,
    },
}

impl AcpSessionUpdateEvent {
    pub fn parse_params(params: &serde_json::Value) -> Option<Self> {
        let session_id = params
            .get("sessionId")
            .or_else(|| params.get("session_id"))
            .and_then(serde_json::Value::as_str)?
            .to_string();

        let update_obj = params.get("update")?;
        let update_type = update_obj
            .get("sessionUpdate")
            .or_else(|| update_obj.get("session_update"))
            .or_else(|| update_obj.get("type"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown");

        let update = match update_type {
            "agent_message_chunk" => {
                let text = extract_chunk_text(update_obj);
                AcpSessionUpdate::AgentMessageChunk { text }
            }
            "agent_thought_chunk" => {
                let text = extract_chunk_text(update_obj);
                AcpSessionUpdate::AgentThoughtChunk { text }
            }
            "tool_call" => AcpSessionUpdate::ToolCall {
                tool_call_id: get_str(update_obj, &["toolCallId", "tool_call_id", "id"])
                    .unwrap_or_default(),
                name: get_str(update_obj, &["name", "toolName", "tool_name", "title"])
                    .unwrap_or_default(),
                title: get_str(update_obj, &["title"]),
                status: get_str(update_obj, &["status"]),
                raw_input: update_obj
                    .get("rawInput")
                    .or_else(|| update_obj.get("raw_input"))
                    .or_else(|| update_obj.get("input"))
                    .cloned(),
            },
            "tool_call_update" => AcpSessionUpdate::ToolCallUpdate {
                tool_call_id: get_str(update_obj, &["toolCallId", "tool_call_id", "id"])
                    .unwrap_or_default(),
                status: get_str(update_obj, &["status"]),
                raw_input: update_obj
                    .get("rawInput")
                    .or_else(|| update_obj.get("raw_input"))
                    .cloned(),
                raw_output: update_obj
                    .get("rawOutput")
                    .or_else(|| update_obj.get("raw_output"))
                    .cloned(),
                diff: update_obj.get("diff").cloned(),
            },
            "usage_update" => {
                let used = get_u64(update_obj, &["used", "inputTokens", "input_tokens"]);
                let size = get_u64(update_obj, &["size", "contextWindow", "context_window"]);
                let input_tokens = get_u64(update_obj, &["inputTokens", "input_tokens", "used"]);
                let output_tokens = get_u64(update_obj, &["outputTokens", "output_tokens"]);
                let cache_read_tokens =
                    get_u64(update_obj, &["cacheReadTokens", "cache_read_tokens"]);
                let cost = update_obj.get("cost").and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.get("amount").and_then(|a| a.as_f64()))
                });
                AcpSessionUpdate::UsageUpdate {
                    used,
                    size,
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    cost,
                }
            }
            "plan" => AcpSessionUpdate::Plan {
                entries: update_obj
                    .get("entries")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            },
            "config_option_update" => AcpSessionUpdate::ConfigOptionUpdate {
                options: update_obj
                    .get("configOptions")
                    .or_else(|| update_obj.get("config_options"))
                    .or_else(|| update_obj.get("options"))
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            },
            "current_mode_update" => AcpSessionUpdate::CurrentModeUpdate {
                mode_id: get_str(
                    update_obj,
                    &["currentModeId", "current_mode_id", "modeId", "mode_id"],
                )
                .unwrap_or_default(),
            },
            "available_commands_update" => AcpSessionUpdate::AvailableCommandsUpdate {
                commands: update_obj
                    .get("availableCommands")
                    .or_else(|| update_obj.get("available_commands"))
                    .or_else(|| update_obj.get("commands"))
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            },
            other => AcpSessionUpdate::Unknown {
                update_type: other.to_string(),
                raw: update_obj.clone(),
            },
        };

        Some(Self { session_id, update })
    }
}

fn extract_chunk_text(update_obj: &serde_json::Value) -> String {
    if let Some(text) = update_obj
        .get("content")
        .and_then(|c| c.get("text"))
        .and_then(serde_json::Value::as_str)
    {
        return text.to_string();
    }
    if let Some(text) = update_obj.get("text").and_then(serde_json::Value::as_str) {
        return text.to_string();
    }
    String::new()
}

fn get_str(obj: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_str))
        .map(ToString::to_string)
}

fn get_u64(obj: &serde_json::Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_u64))
        .unwrap_or(0)
}
