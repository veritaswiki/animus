use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum AcpProviderKind {
    #[default]
    #[serde(rename = "antigravity")]
    Antigravity,
    #[serde(rename = "claude-code", alias = "claude_code")]
    ClaudeCode,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "pi")]
    Pi,
    #[serde(rename = "opencode", alias = "open-code", alias = "open_code")]
    OpenCode,
    #[serde(rename = "openai-compat", alias = "openai_compat")]
    OpenAiCompat,
    #[serde(rename = "custom")]
    Custom,
}

impl AcpProviderKind {
    pub const ALL: [Self; 7] = [
        Self::Antigravity,
        Self::ClaudeCode,
        Self::Codex,
        Self::Pi,
        Self::OpenCode,
        Self::OpenAiCompat,
        Self::Custom,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
            Self::OpenAiCompat => "openai-compat",
            Self::Custom => "custom",
        }
    }

    pub const fn forbid_custom_agent_flag(&self) -> bool {
        matches!(self, Self::Antigravity)
    }

    pub const fn default_binary(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
            Self::OpenAiCompat | Self::Custom => "",
        }
    }

    pub const fn default_capabilities(self) -> AcpProviderCapabilities {
        AcpProviderCapabilities {
            streaming: true,
            mcp_http: matches!(
                self,
                Self::Antigravity | Self::ClaudeCode | Self::Codex | Self::OpenCode
            ),
            json_schema_output: !matches!(self, Self::Custom),
            interactive_steer: !matches!(self, Self::OpenAiCompat | Self::Custom),
            fork_session: matches!(
                self,
                Self::Antigravity | Self::ClaudeCode | Self::Pi | Self::OpenCode
            ),
            forbid_custom_agent_flag: self.forbid_custom_agent_flag(),
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "antigravity" => Ok(Self::Antigravity),
            "claude-code" | "claude_code" => Ok(Self::ClaudeCode),
            "codex" => Ok(Self::Codex),
            "pi" => Ok(Self::Pi),
            "opencode" | "open-code" | "open_code" => Ok(Self::OpenCode),
            "openai-compat" | "openai_compat" | "openai" => Ok(Self::OpenAiCompat),
            "custom" => Ok(Self::Custom),
            other => Err(ProtocolError::ConfigValidation(format!(
                "invalid ACP provider '{other}': expected one of antigravity, claude-code, codex, pi, opencode, openai-compat, custom"
            ))),
        }
    }
}

impl fmt::Display for AcpProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpProviderCapabilities {
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub mcp_http: bool,
    #[serde(default)]
    pub json_schema_output: bool,
    #[serde(default)]
    pub interactive_steer: bool,
    #[serde(default)]
    pub fork_session: bool,
    #[serde(default)]
    pub forbid_custom_agent_flag: bool,
}
