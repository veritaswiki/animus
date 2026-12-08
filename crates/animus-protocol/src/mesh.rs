//! Multi-ACP engine provider descriptors, cross-host Agent Mesh contracts, and hot-reload DTOs.
//!
//! Shared SSOT across Rust (`animus-core`, `animus-acp`, `animus-daemon`, `animus-cli`),
//! GPUI Desktop (`animus-ui-gpui`), and Web/Cloudflare Relay (`web/app/src/shared`).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::error::ProtocolError;
use crate::genui::GenUiCard;

/// Supported ACP execution engine providers across local and remote Animus Mesh hosts.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum AcpProviderKind {
    /// Antigravity native ACP engine (`agy`); custom agent CLI flags are strictly forbidden.
    #[default]
    #[serde(rename = "antigravity")]
    Antigravity,
    /// Anthropic Claude Code ACP adapter.
    #[serde(rename = "claude-code", alias = "claude_code")]
    ClaudeCode,
    /// OpenAI Codex ACP adapter.
    #[serde(rename = "codex")]
    Codex,
    /// Pi coding agent ACP adapter.
    #[serde(rename = "pi")]
    Pi,
    /// OpenCode ACP adapter.
    #[serde(rename = "opencode", alias = "open-code", alias = "open_code")]
    OpenCode,
    #[serde(rename = "openai-compat", alias = "openai_compat")]
    OpenAiCompat,
    /// Operator-configured custom ACP adapter registered via `acp.custom_providers`.
    #[serde(rename = "custom")]
    Custom,
}

impl AcpProviderKind {
    /// All canonical ACP provider variants in deterministic display order.
    pub const ALL: [Self; 7] = [
        Self::Antigravity,
        Self::ClaudeCode,
        Self::Codex,
        Self::Pi,
        Self::OpenCode,
        Self::OpenAiCompat,
        Self::Custom,
    ];

    /// Canonical wire string identifier for this provider.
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

    /// Returns `true` when custom agent CLI flags must be unconditionally forbidden.
    ///
    /// For [`AcpProviderKind::Antigravity`], this invariant is ALWAYS `true` to prevent
    /// quota-consumption traps.
    pub const fn forbid_custom_agent_flag(&self) -> bool {
        matches!(self, Self::Antigravity)
    }

    /// Default CLI binary name on `PATH` for built-in providers (`""` for [`Self::Custom`]).
    pub const fn default_binary(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
            Self::OpenAiCompat => "",
            Self::Custom => "",
        }
    }

    /// Baseline protocol capabilities advertised by each provider.
    pub const fn default_capabilities(self) -> AcpProviderCapabilities {
        match self {
            Self::Antigravity => AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: true,
            },
            Self::ClaudeCode => AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: false,
            },
            Self::Codex => AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: false,
                forbid_custom_agent_flag: false,
            },
            Self::Pi => AcpProviderCapabilities {
                streaming: true,
                mcp_http: false,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: false,
            },
            Self::OpenCode => AcpProviderCapabilities {
                streaming: true,
                mcp_http: true,
                json_schema_output: true,
                interactive_steer: true,
                fork_session: true,
                forbid_custom_agent_flag: false,
            },
            Self::OpenAiCompat => AcpProviderCapabilities {
                streaming: true,
                mcp_http: false,
                json_schema_output: true,
                interactive_steer: false,
                fork_session: false,
                forbid_custom_agent_flag: false,
            },
            Self::Custom => AcpProviderCapabilities {
                streaming: true,
                mcp_http: false,
                json_schema_output: false,
                interactive_steer: false,
                fork_session: false,
                forbid_custom_agent_flag: false,
            },
        }
    }

    /// Strict case-insensitive parser rejecting unrecognized provider identifiers.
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

/// Feature capabilities advertised by an ACP provider instance.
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

/// Live operational health state of a Mesh agent instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshAgentStatus {
    Ready,
    Busy,
    #[default]
    Offline,
    Degraded,
}

/// Descriptor for a single discoverable ACP agent registered on a Mesh host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshAgentDescriptor {
    pub agent_id: String,
    pub host_id: String,
    pub provider: AcpProviderKind,
    pub display_name: String,
    pub version: String,
    pub available: bool,
    pub status: MeshAgentStatus,
    #[serde(default)]
    pub active_sessions: u32,
    #[serde(default)]
    pub capabilities: AcpProviderCapabilities,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Transport channel used to reach a Mesh host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshTransportKind {
    #[default]
    Local,
    RelayWs,
    DirectA2a,
}

/// Summary snapshot of a host participating in the cross-machine Animus Agent Mesh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshHostSummary {
    pub host_id: String,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub channel: Channel,
    pub version: String,
    pub online: bool,
    pub transport: MeshTransportKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    pub last_seen_at: String,
    #[serde(default)]
    pub agents: Vec<MeshAgentDescriptor>,
    #[serde(default)]
    pub active_session_count: u32,
}

/// Interactive session control verb dispatched across the Agent Mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshControlAction {
    #[default]
    Prompt,
    Steer,
    Interrupt,
    Fork,
    Attach,
    Cancel,
}

impl MeshControlAction {
    /// All canonical Mesh control action variants.
    pub const ALL: [Self; 6] = [
        Self::Prompt,
        Self::Steer,
        Self::Interrupt,
        Self::Fork,
        Self::Attach,
        Self::Cancel,
    ];

    /// Canonical wire string identifier for this control verb.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Steer => "steer",
            Self::Interrupt => "interrupt",
            Self::Fork => "fork",
            Self::Attach => "attach",
            Self::Cancel => "cancel",
        }
    }

    /// Strict case-insensitive parser for route path parameters.
    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prompt" => Ok(Self::Prompt),
            "steer" => Ok(Self::Steer),
            "interrupt" => Ok(Self::Interrupt),
            "fork" => Ok(Self::Fork),
            "attach" => Ok(Self::Attach),
            "cancel" => Ok(Self::Cancel),
            other => Err(ProtocolError::ConfigValidation(format!(
                "invalid mesh control action '{other}': expected prompt, steer, interrupt, fork, attach, or cancel"
            ))),
        }
    }
}

impl fmt::Display for MeshControlAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Request payload for `POST /api/v1/mesh/dispatch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshDispatchRequest {
    pub target_host_id: String,
    #[serde(default)]
    pub target_provider: AcpProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub action: MeshControlAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

/// Execution outcome status returned by Mesh dispatch and session control calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshDispatchStatus {
    Accepted,
    Running,
    Completed,
    Failed,
    Rejected,
}

/// Response payload returned by `POST /api/v1/mesh/dispatch` and session control actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshDispatchResponse {
    pub dispatch_id: String,
    pub host_id: String,
    pub agent_id: String,
    pub provider: AcpProviderKind,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub status: MeshDispatchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(default)]
    pub genui_cards: Vec<GenUiCard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub latency_ms: u64,
}

use crate::noema::default_true;

/// Request payload for `POST /api/v1/hot-reload` to live-reload daemon configuration,
/// Harness² genes/hooks, and cognitive memory indexes without restarting active sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotReloadRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default = "default_true")]
    pub reload_config: bool,
    #[serde(default = "default_true")]
    pub reload_harness: bool,
    #[serde(default = "default_true")]
    pub reload_memory: bool,
}

impl Default for HotReloadRequest {
    fn default() -> Self {
        Self {
            reason: None,
            reload_config: true,
            reload_harness: true,
            reload_memory: true,
        }
    }
}

/// Result report returned by `POST /api/v1/hot-reload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotReloadReport {
    pub reload_id: String,
    pub reloaded_at: String,
    pub generation: u64,
    #[serde(default)]
    pub reloaded_components: Vec<String>,
    pub active_gene_count: usize,
    pub active_rule_count: usize,
    pub agent_card_rebuilt: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_kind_wire_names_and_antigravity_guardrail() {
        assert_eq!(AcpProviderKind::default(), AcpProviderKind::Antigravity);
        assert!(AcpProviderKind::Antigravity.forbid_custom_agent_flag());
        assert!(
            AcpProviderKind::Antigravity
                .default_capabilities()
                .forbid_custom_agent_flag
        );

        let expected = [
            (AcpProviderKind::Antigravity, "antigravity", true),
            (AcpProviderKind::ClaudeCode, "claude-code", false),
            (AcpProviderKind::Codex, "codex", false),
            (AcpProviderKind::Pi, "pi", false),
            (AcpProviderKind::OpenCode, "opencode", false),
            (AcpProviderKind::OpenAiCompat, "openai-compat", false),
            (AcpProviderKind::Custom, "custom", false),
        ];

        for (kind, wire, forbid) in expected {
            assert_eq!(kind.as_str(), wire);
            assert_eq!(kind.forbid_custom_agent_flag(), forbid);
            let encoded = serde_json::to_string(&kind).unwrap();
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: AcpProviderKind = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, kind);
            assert_eq!(AcpProviderKind::parse(wire).unwrap(), kind);
        }

        assert_eq!(
            serde_json::from_str::<AcpProviderKind>("\"openai_compat\"").unwrap(),
            AcpProviderKind::OpenAiCompat
        );
        assert_eq!(
            AcpProviderKind::parse("openai_compat").unwrap(),
            AcpProviderKind::OpenAiCompat
        );

        assert_eq!(
            serde_json::from_str::<AcpProviderKind>("\"open-code\"").unwrap(),
            AcpProviderKind::OpenCode
        );
        assert!(AcpProviderKind::parse("unknown-provider").is_err());
    }

    #[test]
    fn hot_reload_request_defaults_all_flags_true() {
        let from_empty: HotReloadRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(from_empty, HotReloadRequest::default());
        assert!(from_empty.reload_config);
        assert!(from_empty.reload_harness);
        assert!(from_empty.reload_memory);
        assert!(from_empty.reason.is_none());
    }

    #[test]
    fn mesh_control_action_roundtrip_and_parse() {
        for action in MeshControlAction::ALL {
            let wire = action.as_str();
            assert_eq!(MeshControlAction::parse(wire).unwrap(), action);
            let json = serde_json::to_string(&action).unwrap();
            assert_eq!(json, format!("\"{wire}\""));
            let back: MeshControlAction = serde_json::from_str(&json).unwrap();
            assert_eq!(back, action);
        }
        assert!(MeshControlAction::parse("reboot").is_err());
    }
}
