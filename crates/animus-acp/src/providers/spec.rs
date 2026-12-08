use super::discovery::sanitize_provider_id;

use animus_protocol::{AcpConfig, AcpProviderCapabilities, AcpProviderKind, ChannelSpec};

use crate::config::{assert_no_agent_flag, AcpLaunchSpec, AcpProcessConfig};
use crate::error::AcpError;

/// Environment variable exported to child ACP processes and lifecycle hooks identifying
/// the active ACP engine provider (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`).
pub const ENV_ANIMUS_ACP_PROVIDER: &str = "ANIMUS_ACP_PROVIDER";

// Compile-time invariants locking the Antigravity safety guardrail into the binary.
const _: () = assert!(
    AcpProviderKind::Antigravity.forbid_custom_agent_flag(),
    "Antigravity provider must unconditionally forbid custom agent flags"
);
const _: () = assert!(
    AcpProviderKind::Antigravity
        .default_capabilities()
        .forbid_custom_agent_flag,
    "Antigravity default capabilities must advertise forbid_custom_agent_flag"
);

/// Declarative specification of a single ACP execution engine provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpProviderSpec {
    /// Stable provider identifier (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`,
    /// or operator-defined custom provider key).
    pub id: String,
    /// Canonical provider kind.
    pub kind: AcpProviderKind,
    /// Human-readable display name (never exposes absolute host filesystem paths).
    pub display_name: String,
    /// Executable binary name on `PATH` or configured command path.
    pub binary: String,
    /// Baseline CLI arguments passed before provider/session arguments.
    pub base_args: Vec<String>,
    /// Arguments used for non-invasive version detection.
    pub version_args: Vec<String>,
    /// Advertised ACP feature capabilities.
    pub capabilities: AcpProviderCapabilities,
    /// Non-sensitive classification tags advertised in Mesh descriptors.
    pub tags: Vec<String>,
    /// Whether this provider is explicitly enabled in `AcpConfig`.
    pub enabled: bool,
}

impl AcpProviderSpec {
    /// Builds the canonical specification for a built-in [`AcpProviderKind`].
    pub fn builtin(kind: AcpProviderKind, cfg: &AcpConfig) -> Self {
        let mut capabilities = kind.default_capabilities();
        if kind == AcpProviderKind::Antigravity {
            capabilities.forbid_custom_agent_flag = true;
        }
        let enabled_set = cfg.effective_enabled_providers();
        let enabled = enabled_set.contains(&kind);
        let mut tags = Vec::new();
        if kind == cfg.default_provider {
            tags.push("primary".to_string());
        }
        if enabled {
            tags.push("enabled".to_string());
        }
        match kind {
            AcpProviderKind::Antigravity => {
                tags.push("genui".to_string());
                let binary = if cfg.binary.trim().is_empty() {
                    kind.default_binary().to_string()
                } else {
                    cfg.binary.trim().to_string()
                };
                Self {
                    id: kind.as_str().to_string(),
                    kind,
                    display_name: "Antigravity ACP".to_string(),
                    binary,
                    base_args: vec!["acp".to_string(), "--stdio".to_string()],
                    version_args: vec!["--version".to_string()],
                    capabilities,
                    tags,
                    enabled,
                }
            }
            AcpProviderKind::ClaudeCode => {
                tags.push("code-review".to_string());
                Self {
                    id: kind.as_str().to_string(),
                    kind,
                    display_name: "Claude Code ACP".to_string(),
                    binary: kind.default_binary().to_string(),
                    base_args: vec!["--output-format".to_string(), "stream-json".to_string()],
                    version_args: vec!["--version".to_string()],
                    capabilities,
                    tags,
                    enabled,
                }
            }
            AcpProviderKind::Codex => {
                tags.push("coding".to_string());
                Self {
                    id: kind.as_str().to_string(),
                    kind,
                    display_name: "Codex ACP".to_string(),
                    binary: kind.default_binary().to_string(),
                    base_args: vec!["--json".to_string()],
                    version_args: vec!["--version".to_string()],
                    capabilities,
                    tags,
                    enabled,
                }
            }
            AcpProviderKind::Pi => {
                tags.push("lightweight".to_string());
                Self {
                    id: kind.as_str().to_string(),
                    kind,
                    display_name: "Pi ACP".to_string(),
                    binary: kind.default_binary().to_string(),
                    base_args: vec!["--mode".to_string(), "rpc".to_string()],
                    version_args: vec!["--version".to_string()],
                    capabilities,
                    tags,
                    enabled,
                }
            }
            AcpProviderKind::OpenCode => {
                tags.push("coding".to_string());
                Self {
                    id: kind.as_str().to_string(),
                    kind,
                    display_name: "OpenCode ACP".to_string(),
                    binary: kind.default_binary().to_string(),
                    base_args: vec!["acp".to_string()],
                    version_args: vec!["--version".to_string()],
                    capabilities,
                    tags,
                    enabled,
                }
            }
            AcpProviderKind::OpenAiCompat => {
                let is_configured = cfg.openai_compat.is_configured();
                let effective_enabled = enabled || is_configured;
                if effective_enabled && !tags.iter().any(|t| t == "enabled") {
                    tags.push("enabled".to_string());
                }
                tags.push("direct-http".to_string());
                tags.push("llm".to_string());
                Self {
                    id: kind.as_str().to_string(),
                    kind,
                    display_name: "OpenAI-Compatible LLM".to_string(),
                    binary: String::new(),
                    base_args: Vec::new(),
                    version_args: Vec::new(),
                    capabilities,
                    tags,
                    enabled: effective_enabled,
                }
            }
            AcpProviderKind::Custom => Self {
                id: kind.as_str().to_string(),
                kind,
                display_name: "Custom ACP".to_string(),
                binary: String::new(),
                base_args: Vec::new(),
                version_args: vec!["--version".to_string()],
                capabilities,
                tags: vec!["custom".to_string()],
                enabled,
            },
        }
    }

    /// Parses an operator-configured `acp.custom_providers` entry into a validated [`Self`].
    pub fn custom(provider_id: &str, command: &str) -> Result<Self, AcpError> {
        let id = sanitize_provider_id(provider_id);
        if id.is_empty() {
            return Err(AcpError::InvalidConfig(
                "custom ACP provider ID cannot be empty".to_string(),
            ));
        }
        let tokens: Vec<String> = command
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        let Some((binary, rest)) = tokens.split_first() else {
            return Err(AcpError::InvalidConfig(format!(
                "custom ACP provider '{id}' command cannot be empty"
            )));
        };
        assert_no_agent_flag(&tokens)?;
        Ok(Self {
            id: id.clone(),
            kind: AcpProviderKind::Custom,
            display_name: format!("Custom ACP ({id})"),
            binary: binary.clone(),
            base_args: rest.to_vec(),
            version_args: vec!["--version".to_string()],
            capabilities: AcpProviderKind::Custom.default_capabilities(),
            tags: vec!["custom".to_string(), "enabled".to_string()],
            enabled: true,
        })
    }

    /// Builds a validated [`AcpLaunchSpec`] for spawning this provider on `channel_spec`.
    pub fn build_launch_spec(
        &self,
        channel_spec: &ChannelSpec,
        acp_cfg: &AcpConfig,
        extra_args: &[String],
    ) -> Result<AcpLaunchSpec, AcpError> {
        validate_provider_args(self.kind, &self.base_args)?;
        validate_provider_args(self.kind, extra_args)?;

        if self.kind == AcpProviderKind::Antigravity {
            let mut proc_cfg = AcpProcessConfig::from_channel_spec(channel_spec, acp_cfg)?;
            if !self.binary.trim().is_empty() {
                proc_cfg.binary = self.binary.clone();
            }
            proc_cfg.extra_args = extra_args.to_vec();
            let launch = proc_cfg.to_launch_spec()?;
            validate_provider_args(AcpProviderKind::Antigravity, &launch.args)?;
            return Ok(launch);
        }

        if self.binary.trim().is_empty() {
            return Err(AcpError::InvalidConfig(format!(
                "ACP provider '{}' has no configured executable binary",
                self.id
            )));
        }

        let mut args = self.base_args.clone();
        args.extend(extra_args.iter().cloned());
        validate_provider_args(self.kind, &args)?;

        Ok(AcpLaunchSpec {
            binary: self.binary.clone(),
            args,
        })
    }
}

/// Validates provider CLI arguments against safety guardrails.
///
/// For [`AcpProviderKind::Antigravity`], custom agent flags are unconditionally forbidden
/// (both compile-time and runtime) to prevent quota-consumption traps.
pub fn validate_provider_args(kind: AcpProviderKind, args: &[String]) -> Result<(), AcpError> {
    if kind.forbid_custom_agent_flag() {
        assert_no_agent_flag(args)?;
    }
    for arg in args {
        if arg.contains('\0') {
            return Err(AcpError::InvalidConfig(
                "ACP provider argument must not contain NUL bytes".to_string(),
            ));
        }
    }
    Ok(())
}
