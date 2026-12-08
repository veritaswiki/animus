use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::error::ProtocolError;
use crate::genui::GenUiMode;
use crate::harness::{ApprovalLane, MAX_UNIT_REWORK_ROUNDS};
use crate::mesh::AcpProviderKind;
use crate::security::contains_forbidden_agent_flag_in_text;

/// Hard cap on Control Plane MCP tools (Dual-Plane MCP architecture).
pub const MAX_CONTROL_PLANE_TOOLS: usize = 2;

/// Default always-on compiled prompt cap (bytes) — ~1 screen, well under Antigravity's 24 KB limit.
pub const DEFAULT_ALWAYS_ON_MAX_BYTES: usize = 3072;

/// Default fallback token threshold for forced context rollover (~500k tokens).
pub const DEFAULT_ROLLOVER_FALLBACK_TOKENS: u64 = 500_000;

/// Default idle timeout (ms) for an active ACP `session/prompt` turn with zero `session/update` frames (3 min).
pub const DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS: u64 = 180_000;

/// Default maximum wall-clock ceiling (ms) for a single ACP `session/prompt` turn (30 min).
pub const DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS: u64 = 1_800_000;

const fn default_acp_prompt_idle_timeout_ms() -> u64 {
    DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS
}

const fn default_acp_prompt_max_timeout_ms() -> u64 {
    DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS
}

/// Interactive permission policy governing agent-to-client ACP `session/request_permission` RPCs.
///
/// Defaults to [`Self::ApprovalRequired`] (fail-safe human-in-the-loop approval via `/api/v1/approvals`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcpPermissionPolicy {
    /// Default fail-safe mode: route every tool permission request through Animus HITL `/api/v1/approvals`.
    #[default]
    ApprovalRequired,
    /// Automatically approve read-only & workspace code edit operations; escalate destructive,
    /// privileged, or out-of-workspace operations to `/api/v1/approvals`.
    AutoAcceptEdits,
    /// Explicitly operator-authorized full access selecting the first allow option and auditing every grant.
    FullAccess,
}

impl AcpPermissionPolicy {
    /// Canonical lowercase snake_case policy identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "approval_required",
            Self::AutoAcceptEdits => "auto_accept_edits",
            Self::FullAccess => "full_access",
        }
    }

    /// Parses either `snake_case` or `kebab-case` policy strings (e.g. `auto-accept-edits`).
    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "approval_required" | "approval-required" | "approval" => Ok(Self::ApprovalRequired),
            "auto_accept_edits" | "auto-accept-edits" | "auto_edits" | "auto-edits" => {
                Ok(Self::AutoAcceptEdits)
            }
            "full_access" | "full-access" | "full" => Ok(Self::FullAccess),
            other => Err(ProtocolError::ConfigValidation(format!(
                "invalid ACP permission policy '{other}'; expected 'approval_required', 'auto_accept_edits', or 'full_access'"
            ))),
        }
    }
}

impl std::fmt::Display for AcpPermissionPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Root out-of-repo profile configuration loaded from `~/.animus/config.toml` or `~/.animus-dev/config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProfileConfig {
    pub channel: ChannelConfig,
    pub daemon: DaemonConfig,
    pub acp: AcpConfig,
    pub mcp: McpPlaneConfig,
    pub genui: GenUiConfig,
    pub a2a: A2aRelayConfig,
    pub memory: MemoryConfig,
    pub evolution: EvolutionConfig,
    pub security: SecurityConfig,
    #[serde(default)]
    pub peers: Vec<StaticPeerConfig>,
}

impl ProfileConfig {
    /// Parses a TOML configuration document and validates all safety invariants.
    pub fn parse_toml(raw: &str) -> Result<Self, ProtocolError> {
        let cfg: Self = toml::from_str(raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Enforces protocol-level architectural and safety invariants.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if let Some(ref peer_bind_addr) = self.daemon.peer_bind_addr {
            validate_peer_bind_addr(peer_bind_addr)?;
        }
        validate_static_peers(&self.peers)?;
        if !self.acp.forbid_custom_agent_flag {
            return Err(ProtocolError::ConfigValidation(
                "acp.forbid_custom_agent_flag must remain true to prevent custom --agent quota traps"
                    .to_string(),
            ));
        }
        if self.acp.prompt_idle_timeout_ms == 0 {
            return Err(ProtocolError::ConfigValidation(
                "acp.prompt_idle_timeout_ms must be > 0".to_string(),
            ));
        }
        if self.acp.prompt_max_timeout_ms < self.acp.prompt_idle_timeout_ms {
            return Err(ProtocolError::ConfigValidation(
                "acp.prompt_max_timeout_ms must be >= acp.prompt_idle_timeout_ms".to_string(),
            ));
        }
        self.acp.openai_compat.validate()?;
        for (provider_id, command) in &self.acp.custom_providers {
            if provider_id.trim().is_empty() || command.trim().is_empty() {
                return Err(ProtocolError::ConfigValidation(
                    "acp.custom_providers entries must have non-empty provider IDs and commands"
                        .to_string(),
                ));
            }
            if let Some(flag) = contains_forbidden_agent_flag_in_text(command) {
                return Err(ProtocolError::ForbiddenAgentFlag(flag));
            }
        }
        if self.mcp.control_plane_max_tools > MAX_CONTROL_PLANE_TOOLS {
            return Err(ProtocolError::ConfigValidation(format!(
                "mcp.control_plane_max_tools ({}) exceeds hard cap ({MAX_CONTROL_PLANE_TOOLS})",
                self.mcp.control_plane_max_tools
            )));
        }
        if self.genui.persist_html_in_trajectory {
            return Err(ProtocolError::ConfigValidation(
                "genui.persist_html_in_trajectory must be false; store only UiArtifactRef in trace"
                    .to_string(),
            ));
        }
        if self.genui.max_inline_height_px == 0 {
            return Err(ProtocolError::ConfigValidation(
                "genui.max_inline_height_px must be > 0".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&self.evolution.max_revert_rate) {
            return Err(ProtocolError::ConfigValidation(
                "evolution.max_revert_rate must be between 0.0 and 1.0".to_string(),
            ));
        }
        if self.evolution.max_unit_rework_rounds == 0 {
            return Err(ProtocolError::ConfigValidation(
                "evolution.max_unit_rework_rounds must be >= 1".to_string(),
            ));
        }
        if self.security.varlock.enabled && self.security.varlock.placeholder_prefix.is_empty() {
            return Err(ProtocolError::ConfigValidation(
                "security.varlock.placeholder_prefix cannot be empty when Varlock is enabled"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// `[channel]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChannelConfig {
    pub mode: Channel,
    pub profile_dir: Option<String>,
}

/// `[daemon]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    pub bind_addr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_bind_addr: Option<String>,
    pub log_level: String,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            bind_addr: Channel::Stable.http_bind_addr().to_string(),
            peer_bind_addr: None,
            log_level: "info".to_string(),
        }
    }
}

/// `[acp]` configuration section for isolated ACP engine subprocesses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AcpConfig {
    pub binary: String,
    pub process_per_session: bool,
    pub warm_pool_size: usize,
    /// Hard safety guardrail forbidding custom `--agent` CLI flags.
    pub forbid_custom_agent_flag: bool,
    /// Default ACP engine provider when dispatching sessions (`antigravity` by default).
    #[serde(default)]
    pub default_provider: AcpProviderKind,
    /// Explicitly enabled ACP engine providers exposed on this host.
    #[serde(default)]
    pub enabled_providers: Vec<AcpProviderKind>,
    /// Optional mapping from custom provider IDs to executable binaries/commands.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_providers: BTreeMap<String, String>,
    /// Interactive permission policy for agent-to-client `session/request_permission` callbacks.
    #[serde(default)]
    pub permission_policy: AcpPermissionPolicy,
    /// Idle timeout (ms) without any `session/update` frame before aborting a `session/prompt` turn.
    #[serde(default = "default_acp_prompt_idle_timeout_ms")]
    pub prompt_idle_timeout_ms: u64,
    /// Maximum total wall-clock timeout (ms) for a single `session/prompt` turn.
    #[serde(default = "default_acp_prompt_max_timeout_ms")]
    pub prompt_max_timeout_ms: u64,
    #[serde(default)]
    pub openai_compat: OpenAiCompatConfig,
}

impl Default for AcpConfig {
    fn default() -> Self {
        Self {
            binary: "agy".to_string(),
            process_per_session: true,
            warm_pool_size: 1,
            forbid_custom_agent_flag: true,
            default_provider: AcpProviderKind::Antigravity,
            enabled_providers: Vec::new(),
            custom_providers: BTreeMap::new(),
            permission_policy: AcpPermissionPolicy::ApprovalRequired,
            prompt_idle_timeout_ms: DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS,
            prompt_max_timeout_ms: DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS,
            openai_compat: OpenAiCompatConfig::default(),
        }
    }
}

impl AcpConfig {
    /// Returns the effective list of enabled providers, falling back to `[default_provider]`
    /// when `enabled_providers` is empty (v0.1.1 config backward compatibility).
    pub fn effective_enabled_providers(&self) -> Vec<AcpProviderKind> {
        if self.enabled_providers.is_empty() {
            vec![self.default_provider]
        } else {
            self.enabled_providers.clone()
        }
    }
}

/// `[mcp]` Dual-Plane MCP configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpPlaneConfig {
    pub control_plane_enabled: bool,
    pub control_plane_max_tools: usize,
    pub data_plane_idle_ttl_secs: u64,
    pub data_plane_truncate_chars: usize,
}

impl Default for McpPlaneConfig {
    fn default() -> Self {
        Self {
            control_plane_enabled: true,
            control_plane_max_tools: MAX_CONTROL_PLANE_TOOLS,
            data_plane_idle_ttl_secs: 600,
            data_plane_truncate_chars: 8192,
        }
    }
}

/// `[genui]` Generative UI enforcement & rendering parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenUiConfig {
    pub mode: GenUiMode,
    pub stop_hook_enforced: bool,
    pub max_inline_height_px: u32,
    pub persist_html_in_trajectory: bool,
    pub capture_visual_self_check: bool,
}

impl Default for GenUiConfig {
    fn default() -> Self {
        Self {
            mode: GenUiMode::StrictGenUi,
            stop_hook_enforced: true,
            max_inline_height_px: 450,
            persist_html_in_trajectory: false,
            capture_visual_self_check: true,
        }
    }
}

pub use crate::config_openai::{
    is_valid_http_base_url, validate_reasoning_effort, OpenAiCompatConfig,
    OpenAiCompatModelProfile, OpenAiCompatRouteTarget, DEFAULT_OPENAI_COMPAT_MAX_RESPONSE_BYTES,
    DEFAULT_OPENAI_COMPAT_MAX_TOOL_STEPS, DEFAULT_OPENAI_COMPAT_TIMEOUT_MS,
    ENV_ANIMUS_OPENAI_API_KEY, ENV_ANIMUS_OPENAI_BASE_URL, ENV_ANIMUS_OPENAI_ENABLED,
    ENV_ANIMUS_OPENAI_MODEL, ENV_ANIMUS_OPENAI_REASONING_EFFORT, ENV_ANIMUS_OPENAI_ROUTE,
    MAX_OPENAI_COMPAT_TOOL_STEPS, MIN_OPENAI_COMPAT_RESPONSE_BYTES,
};
pub use crate::config_security::{
    decode_ed25519_pubkey_b64, validate_peer_bind_addr, validate_static_peers, A2aRelayConfig,
    SecurityConfig, StaticPeerConfig, VarlockProxyConfig, VarlockRoute, ALLOWED_PEER_CAPABILITIES,
};

/// `[memory]` configuration for compiled prompt budgets and external out-of-repo providers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    pub always_on_max_bytes: usize,
    pub rollover_fallback_tokens: u64,
    pub providers: Vec<MemoryProviderConfig>,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            always_on_max_bytes: DEFAULT_ALWAYS_ON_MAX_BYTES,
            rollover_fallback_tokens: DEFAULT_ROLLOVER_FALLBACK_TOKENS,
            providers: Vec::new(),
        }
    }
}

/// External memory provider integration kind (loaded strictly out-of-repo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryProviderKind {
    HttpMemory,
    PluginBinary,
    SqliteLocal,
    #[serde(untagged)]
    Custom(String),
}

/// Descriptor for an out-of-repo external memory provider plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryProviderConfig {
    pub id: String,
    pub kind: MemoryProviderKind,
    pub endpoint: String,
    #[serde(default)]
    pub max_active_rules: Option<usize>,
    #[serde(default)]
    pub session_start_max_bytes: Option<usize>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// `[evolution]` dual-speed self-evolution & Addy/Hanako governance settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvolutionConfig {
    pub fast_loop_trace: bool,
    pub slow_loop_shadow_replay: bool,
    pub default_approval_lane: ApprovalLane,
    pub default_kill_date_days: u32,
    pub max_revert_rate: f64,
    pub max_unit_rework_rounds: u8,
}

impl Default for EvolutionConfig {
    fn default() -> Self {
        Self {
            fast_loop_trace: true,
            slow_loop_shadow_replay: false,
            default_approval_lane: ApprovalLane::Guarded,
            default_kill_date_days: 21,
            max_revert_rate: 0.15,
            max_unit_rework_rounds: MAX_UNIT_REWORK_ROUNDS,
        }
    }
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;

    use super::*;

    #[test]
    fn parses_repo_config_example_toml() {
        let raw = include_str!("../../../config.example.toml");
        let cfg =
            ProfileConfig::parse_toml(raw).expect("config.example.toml must parse & validate");
        assert_eq!(cfg.channel.mode, Channel::Stable);
        assert_eq!(cfg.daemon.bind_addr, "127.0.0.1:17420");
        assert_eq!(cfg.daemon.peer_bind_addr, None);
        assert!(cfg.peers.is_empty());
        assert!(cfg.acp.process_per_session);
        assert!(cfg.acp.forbid_custom_agent_flag);
        assert_eq!(cfg.acp.default_provider, AcpProviderKind::Antigravity);
        assert!(cfg.acp.enabled_providers.is_empty());
        assert!(cfg.acp.custom_providers.is_empty());
        assert_eq!(
            cfg.acp.effective_enabled_providers(),
            vec![AcpProviderKind::Antigravity]
        );
        assert_eq!(cfg.mcp.control_plane_max_tools, 2);
        assert_eq!(cfg.genui.mode, GenUiMode::StrictGenUi);
        assert!(!cfg.genui.persist_html_in_trajectory);
        assert!(cfg.memory.providers.is_empty());
        assert_eq!(cfg.evolution.default_approval_lane, ApprovalLane::Guarded);
        assert!(cfg.security.varlock.enabled);
        assert!(cfg
            .security
            .varlock
            .is_placeholder(&cfg.a2a.relay_auth_token));
    }

    #[test]
    fn parses_peer_bind_addr_and_static_peers_toml() {
        let pubkey = URL_SAFE_NO_PAD.encode([42u8; 32]);
        let raw = format!(
            r#"
[daemon]
bind_addr = "127.0.0.1:17420"
peer_bind_addr = "192.168.10.5:17421"

[[peers]]
id = "workstation-1"
endpoint = "http://192.168.10.6:17421"
pubkey_b64 = "{pubkey}"
capabilities = ["mesh", "noema", "approve"]
"#
        );
        let cfg = ProfileConfig::parse_toml(&raw).expect("peer config must parse");
        assert_eq!(
            cfg.daemon.peer_bind_addr.as_deref(),
            Some("192.168.10.5:17421")
        );
        assert_eq!(cfg.peers.len(), 1);
        assert_eq!(cfg.peers[0].id, "workstation-1");
        assert_eq!(cfg.peers[0].capabilities, vec!["mesh", "noema", "approve"]);

        let bad_bind = r#"
[daemon]
peer_bind_addr = "0.0.0.0:17421"
"#;
        assert!(ProfileConfig::parse_toml(bad_bind).is_err());

        let bad_peer = format!(
            r#"
[[peers]]
id = "cloud-meta"
endpoint = "http://169.254.169.254/latest/meta-data"
pubkey_b64 = "{pubkey}"
"#
        );
        assert!(ProfileConfig::parse_toml(&bad_peer).is_err());
    }

    #[test]
    fn validation_rejects_safety_violations() {
        let mut cfg = ProfileConfig::default();
        cfg.acp.forbid_custom_agent_flag = false;
        assert!(cfg.validate().is_err());

        let mut cfg = ProfileConfig::default();
        cfg.mcp.control_plane_max_tools = 3;
        assert!(cfg.validate().is_err());

        let mut cfg = ProfileConfig::default();
        cfg.genui.persist_html_in_trajectory = true;
        assert!(cfg.validate().is_err());

        let mut cfg = ProfileConfig::default();
        cfg.acp
            .custom_providers
            .insert("bad".to_string(), "my-acp --agent=custom".to_string());
        assert!(matches!(
            cfg.validate(),
            Err(ProtocolError::ForbiddenAgentFlag(_))
        ));
    }

    #[test]
    fn parses_v02_multi_provider_acp_config() {
        let raw = r#"
[acp]
binary = "agy"
process_per_session = true
warm_pool_size = 2
forbid_custom_agent_flag = true
default_provider = "claude-code"
enabled_providers = ["antigravity", "claude-code", "codex", "pi", "opencode"]

[acp.custom_providers]
local-adapter = "/usr/local/bin/custom-acp"
"#;
        let cfg = ProfileConfig::parse_toml(raw).expect("v0.2 ACP config should parse");
        assert_eq!(cfg.acp.default_provider, AcpProviderKind::ClaudeCode);
        assert_eq!(cfg.acp.enabled_providers.len(), 5);
        assert_eq!(
            cfg.acp
                .custom_providers
                .get("local-adapter")
                .map(String::as_str),
            Some("/usr/local/bin/custom-acp")
        );
        // v0.4 defaults remain backward-compatible when omitted from older config files.
        assert_eq!(
            cfg.acp.permission_policy,
            AcpPermissionPolicy::ApprovalRequired
        );
        assert_eq!(
            cfg.acp.prompt_idle_timeout_ms,
            DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS
        );
        assert_eq!(
            cfg.acp.prompt_max_timeout_ms,
            DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS
        );
    }

    #[test]
    fn parses_v04_acp_permission_policy_and_dual_timeouts() {
        assert_eq!(
            AcpPermissionPolicy::parse("approval-required").unwrap(),
            AcpPermissionPolicy::ApprovalRequired
        );
        assert_eq!(
            AcpPermissionPolicy::parse("auto_accept_edits").unwrap(),
            AcpPermissionPolicy::AutoAcceptEdits
        );
        assert_eq!(
            AcpPermissionPolicy::parse("auto-accept-edits").unwrap(),
            AcpPermissionPolicy::AutoAcceptEdits
        );
        assert_eq!(
            AcpPermissionPolicy::parse("full-access").unwrap(),
            AcpPermissionPolicy::FullAccess
        );
        assert!(AcpPermissionPolicy::parse("unsafe-all").is_err());

        let raw = r#"
[acp]
permission_policy = "auto_accept_edits"
prompt_idle_timeout_ms = 240000
prompt_max_timeout_ms = 2400000
"#;
        let cfg = ProfileConfig::parse_toml(raw).expect("v0.4 ACP config must parse");
        assert_eq!(
            cfg.acp.permission_policy,
            AcpPermissionPolicy::AutoAcceptEdits
        );
        assert_eq!(cfg.acp.prompt_idle_timeout_ms, 240_000);
        assert_eq!(cfg.acp.prompt_max_timeout_ms, 2_400_000);

        let invalid = r#"
[acp]
prompt_idle_timeout_ms = 5000
prompt_max_timeout_ms = 1000
"#;
        assert!(ProfileConfig::parse_toml(invalid).is_err());
    }

    #[test]
    fn varlock_route_matching_enforces_domain_path_method() {
        let proxy = VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "animus_relay_token".to_string(),
                domain: "app.animus.wiki".to_string(),
                path_prefix: "/relay/".to_string(),
                methods: vec!["GET".to_string(), "POST".to_string()],
            }],
        };

        assert_eq!(
            proxy.extract_secret_name("@secret:animus_relay_token"),
            Some("animus_relay_token")
        );
        assert_eq!(proxy.extract_secret_name("plain-value"), None);
        assert!(proxy.is_route_allowed(
            "animus_relay_token",
            "app.animus.wiki",
            "/relay/ws",
            "get"
        ));
        assert!(!proxy.is_route_allowed(
            "animus_relay_token",
            "app.animus.wiki",
            "/relay/ws",
            "DELETE"
        ));
        assert!(!proxy.is_route_allowed(
            "animus_relay_token",
            "evil.example.com",
            "/relay/ws",
            "GET"
        ));
        assert!(!proxy.is_route_allowed("animus_relay_token", "app.animus.wiki", "/admin", "GET"));
    }
}
