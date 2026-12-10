use std::collections::BTreeMap;

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

use crate::wire::{deserialize_object, extract_optional, extract_or_default, extract_required};

pub const DEFAULT_SYSTEM_PROMPT_APPEND: &str = "\
Before ending any user-facing turn, call `animus_render_ui` once to present your response visually (default `card_schema`; use `html_widget` only for rich interactive views).\n\
Keep your prose summary concise and do not duplicate details already rendered inside the UI card.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AcpMcpServerSpec {
    Http {
        name: String,
        url: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<AcpHttpHeader>,
    },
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
    pub fn control_plane_http(url: impl Into<String>) -> Self {
        Self::Http {
            name: "animus-control-plane".to_string(),
            url: url.into(),
            headers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpHttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpEnvPair {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionNewRequest {
    pub cwd: String,
    pub additional_directories: Vec<String>,
    pub control_plane_mcp_url: Option<String>,
    pub extra_mcp_servers: Vec<AcpMcpServerSpec>,
    pub system_prompt_append: Option<String>,
}

impl SessionNewRequest {
    pub fn new(cwd: impl Into<String>, control_plane_mcp_url: impl Into<String>) -> Self {
        Self {
            cwd: cwd.into(),
            additional_directories: Vec::new(),
            control_plane_mcp_url: Some(control_plane_mcp_url.into()),
            extra_mcp_servers: Vec::new(),
            system_prompt_append: None,
        }
    }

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
