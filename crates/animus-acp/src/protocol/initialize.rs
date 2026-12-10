use animus_protocol::ANIMUS_VERSION;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};

use crate::wire::{deserialize_object, extract_optional, extract_or_default, extract_required};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AcpAgentInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AcpMcpCapabilities {
    #[serde(default)]
    pub http: bool,
    #[serde(default)]
    pub sse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySystemPromptCapability {
    #[serde(default)]
    pub append: bool,
}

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
    pub fn supports_http_mcp(&self) -> bool {
        self.mcp_capabilities.as_ref().is_some_and(|mcp| mcp.http)
    }

    pub fn supports_system_prompt_append(&self) -> bool {
        self.meta
            .as_ref()
            .and_then(|m| m.get("antigravity"))
            .and_then(|a| serde_json::from_value::<AntigravityMetaCapabilities>(a.clone()).ok())
            .is_some_and(|caps| caps.system_prompt.append)
    }
}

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
