use std::collections::BTreeMap;

use animus_protocol::ANIMUS_VERSION;
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

use crate::wire::{deserialize_object, extract_optional, extract_or_default, extract_required};

/// Canonical 2-line minimal system prompt contract injected via
/// `session/new._meta.antigravity.systemPrompt.append` (single-source rule hygiene:
/// all detailed schema & layout rules live once in the `animus_render_ui` MCP tool schema).
pub const DEFAULT_SYSTEM_PROMPT_APPEND: &str = "\
Before ending any user-facing turn, call `animus_render_ui` once to present your response visually (default `card_schema`; use `html_widget` only for rich interactive views).\n\
Keep your prose summary concise and do not duplicate details already rendered inside the UI card.";

/// ACP `initialize` request parameters.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpInitializeParams {
    pub protocol_version: u32,
    pub client_info: AcpClientInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_capabilities: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for AcpInitializeParams {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            protocol_version: extract_required(&map, &["protocolVersion", "protocol_version"])?,
            client_info: extract_required(&map, &["clientInfo", "client_info"])?,
            client_capabilities: extract_optional(
                &map,
                &["clientCapabilities", "client_capabilities"],
            )?,
        })
    }
}

impl Default for AcpInitializeParams {
    fn default() -> Self {
        Self {
            protocol_version: 1,
            client_info: AcpClientInfo {
                name: "animus-daemon".to_string(),
                version: ANIMUS_VERSION.to_string(),
            },
            client_capabilities: Some(serde_json::json!({
                "fs": { "readTextFile": false, "writeTextFile": false }
            })),
        }
    }
}

/// Client identity sent during ACP `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpClientInfo {
    pub name: String,
    pub version: String,
}

/// Agent identity returned by ACP `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AcpAgentInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
}

/// MCP transport capabilities advertised by `agy acp`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AcpMcpCapabilities {
    #[serde(default)]
    pub http: bool,
    #[serde(default)]
    pub sse: bool,
}

/// Antigravity `_meta.antigravity.systemPrompt` capability block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySystemPromptCapability {
    #[serde(default)]
    pub append: bool,
}

/// Antigravity `_meta.antigravity` capability block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AntigravityMetaCapabilities {
    #[serde(default)]
    pub tier: bool,
    #[serde(default)]
    pub system_prompt: AntigravitySystemPromptCapability,
}

impl<'de> Deserialize<'de> for AntigravityMetaCapabilities {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            tier: extract_or_default(&map, &["tier"])?,
            system_prompt: extract_or_default(&map, &["systemPrompt", "system_prompt"])?,
        })
    }
}

/// Capabilities returned by ACP `initialize`.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AcpAgentCapabilities {
    #[serde(default)]
    pub load_session: bool,
    #[serde(default)]
    pub mcp_capabilities: Option<AcpMcpCapabilities>,
    #[serde(default)]
    pub prompt_capabilities: Option<serde_json::Value>,
    #[serde(default)]
    pub session_capabilities: Option<serde_json::Value>,
    #[serde(default, rename = "_meta")]
    pub meta: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for AcpAgentCapabilities {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            load_session: extract_or_default(&map, &["loadSession", "load_session"])?,
            mcp_capabilities: extract_optional(&map, &["mcpCapabilities", "mcp_capabilities"])?,
            prompt_capabilities: extract_optional(
                &map,
                &["promptCapabilities", "prompt_capabilities"],
            )?,
            session_capabilities: extract_optional(
                &map,
                &["sessionCapabilities", "session_capabilities"],
            )?,
            meta: extract_optional(&map, &["_meta", "meta"])?,
        })
    }
}

impl AcpAgentCapabilities {
    /// Returns `true` if the server advertised Streamable HTTP MCP support (`--process-per-session`).
    pub fn supports_http_mcp(&self) -> bool {
        self.mcp_capabilities.as_ref().is_some_and(|mcp| mcp.http)
    }

    /// Returns `true` if `_meta.antigravity.systemPrompt.append` is enabled.
    pub fn supports_system_prompt_append(&self) -> bool {
        self.meta
            .as_ref()
            .and_then(|m| m.get("antigravity"))
            .and_then(|a| serde_json::from_value::<AntigravityMetaCapabilities>(a.clone()).ok())
            .is_some_and(|caps| caps.system_prompt.append)
    }
}

/// Result payload of ACP `initialize`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpInitializeResult {
    pub protocol_version: u32,
    #[serde(default)]
    pub agent_info: AcpAgentInfo,
    #[serde(default)]
    pub agent_capabilities: AcpAgentCapabilities,
    #[serde(default)]
    pub auth_methods: Vec<serde_json::Value>,
}

impl<'de> Deserialize<'de> for AcpInitializeResult {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            protocol_version: extract_required(&map, &["protocolVersion", "protocol_version"])?,
            agent_info: extract_or_default(&map, &["agentInfo", "agent_info"])?,
            agent_capabilities: extract_or_default(
                &map,
                &["agentCapabilities", "agent_capabilities"],
            )?,
            auth_methods: extract_or_default(&map, &["authMethods", "auth_methods"])?,
        })
    }
}

/// MCP server registration entry passed to `session/new.mcpServers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AcpMcpServerSpec {
    /// Streamable HTTP MCP server (unlocked by `--process-per-session`).
    Http {
        name: String,
        url: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<AcpHttpHeader>,
    },
    /// Stdio MCP server (legacy fallback when HTTP is unavailable).
    Stdio {
        name: String,
        command: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        env: Vec<AcpEnvPair>,
    },
}

impl AcpMcpServerSpec {
    /// Builds the Control Plane Streamable HTTP MCP server descriptor.
    pub fn control_plane_http(url: impl Into<String>) -> Self {
        Self::Http {
            name: "animus-control-plane".to_string(),
            url: url.into(),
            headers: Vec::new(),
        }
    }
}

/// Key/value HTTP header entry for [`AcpMcpServerSpec::Http`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpHttpHeader {
    pub name: String,
    pub value: String,
}

/// Key/value environment entry for [`AcpMcpServerSpec::Stdio`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpEnvPair {
    pub name: String,
    pub value: String,
}

/// High-level request parameters for creating an ACP session via [`crate::AcpClient::session_new`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionNewRequest {
    pub cwd: String,
    pub additional_directories: Vec<String>,
    /// Local Streamable HTTP MCP server URL (e.g. `http://127.0.0.1:17421/mcp`).
    pub control_plane_mcp_url: Option<String>,
    /// Optional additional MCP server registrations (strictly Control Plane only).
    pub extra_mcp_servers: Vec<AcpMcpServerSpec>,
    /// Optional custom system prompt append; defaults to [`DEFAULT_SYSTEM_PROMPT_APPEND`] (2 lines).
    pub system_prompt_append: Option<String>,
}

impl SessionNewRequest {
    /// Creates a standard session request with default 2-line GenUI contract and local Control Plane MCP.
    pub fn new(cwd: impl Into<String>, control_plane_mcp_url: impl Into<String>) -> Self {
        Self {
            cwd: cwd.into(),
            additional_directories: Vec::new(),
            control_plane_mcp_url: Some(control_plane_mcp_url.into()),
            extra_mcp_servers: Vec::new(),
            system_prompt_append: None,
        }
    }

    /// Converts into wire-format JSON-RPC params for `session/new`.
    pub fn to_wire_params(&self) -> serde_json::Value {
        let mut mcp_servers = Vec::new();
        if let Some(url) = &self.control_plane_mcp_url {
            mcp_servers.push(AcpMcpServerSpec::control_plane_http(url.clone()));
        }
        mcp_servers.extend(self.extra_mcp_servers.iter().cloned());

        let append_text = self
            .system_prompt_append
            .as_deref()
            .unwrap_or(DEFAULT_SYSTEM_PROMPT_APPEND);

        let mut obj = serde_json::json!({
            "cwd": self.cwd,
            "mcpServers": mcp_servers,
            "_meta": {
                "antigravity": {
                    "systemPrompt": {
                        "append": append_text
                    }
                }
            }
        });

        if !self.additional_directories.is_empty() {
            if let Some(map) = obj.as_object_mut() {
                map.insert(
                    "additionalDirectories".to_string(),
                    serde_json::json!(self.additional_directories),
                );
            }
        }

        obj
    }
}

/// Result returned by ACP `session/new`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSessionNewResult {
    pub session_id: String,
    #[serde(default)]
    pub modes: Option<serde_json::Value>,
    #[serde(default)]
    pub config_options: Option<Vec<serde_json::Value>>,
}

impl<'de> Deserialize<'de> for AcpSessionNewResult {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            session_id: extract_required(&map, &["sessionId", "session_id"])?,
            modes: extract_optional(&map, &["modes"])?,
            config_options: extract_optional(&map, &["configOptions", "config_options"])?,
        })
    }
}

/// Content block passed inside `session/prompt.prompt`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AcpContentBlock {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
    Resource {
        resource: AcpEmbeddedResource,
    },
}

impl<'de> Deserialize<'de> for AcpContentBlock {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        let kind: String = extract_required(&map, &["type"])?;
        match kind.as_str() {
            "text" => Ok(Self::Text {
                text: extract_required(&map, &["text"])?,
            }),
            "image" => Ok(Self::Image {
                data: extract_required(&map, &["data"])?,
                mime_type: extract_required(&map, &["mimeType", "mime_type"])?,
            }),
            "resource" => Ok(Self::Resource {
                resource: extract_required(&map, &["resource"])?,
            }),
            other => Err(de::Error::unknown_variant(
                other,
                &["text", "image", "resource"],
            )),
        }
    }
}

impl AcpContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// Embedded resource content for [`AcpContentBlock::Resource`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpEmbeddedResource {
    pub uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl<'de> Deserialize<'de> for AcpEmbeddedResource {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            uri: extract_required(&map, &["uri"])?,
            mime_type: extract_optional(&map, &["mimeType", "mime_type"])?,
            text: extract_optional(&map, &["text"])?,
        })
    }
}

/// Final response payload of ACP `session/prompt`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSessionPromptResult {
    #[serde(default)]
    pub stop_reason: String,
    #[serde(default)]
    pub usage: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for AcpSessionPromptResult {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            stop_reason: extract_or_default(&map, &["stopReason", "stop_reason"])?,
            usage: extract_optional(&map, &["usage"])?,
        })
    }
}

/// Parsed streaming event from ACP `session/update` notifications.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcpSessionUpdateEvent {
    pub session_id: String,
    pub update: AcpSessionUpdate,
}

/// Typed representation of Antigravity ACP `session/update` variants.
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
    /// Parses an ACP `session/update` JSON-RPC notification `params` object.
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

/// Optional permission response payload returned for agent-to-client `session/request_permission`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPermissionDecision {
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, serde_json::Value>,
}

impl<'de> Deserialize<'de> for AcpPermissionDecision {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            outcome: extract_required(&map, &["outcome"])?,
            option_id: extract_optional(&map, &["optionId", "option_id"])?,
            meta: extract_or_default(&map, &["meta", "_meta"])?,
        })
    }
}
