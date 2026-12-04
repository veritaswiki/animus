use std::collections::BTreeMap;
use std::path::PathBuf;

use animus_protocol::security::{scrub_env, validate_no_custom_agent_flag};
use animus_protocol::{AcpConfig, ChannelSpec, ProtocolError};

use crate::error::AcpError;

/// Hard-code guardrail asserting that NO CLI argument array ever includes `--agent`
/// (in any form: `--agent`, `--agent=...`, `-agent`, `-agent=...`).
///
/// Delegates to canonical [`animus_protocol::security::validate_no_custom_agent_flag`].
pub fn assert_no_agent_flag(args: &[String]) -> Result<(), AcpError> {
    validate_no_custom_agent_flag(args).map_err(|err| match err {
        ProtocolError::ForbiddenAgentFlag(flag) => AcpError::ForbiddenAgentFlag(flag),
        other => AcpError::Protocol(other),
    })
}

/// Scrubs a raw environment map into a minimal, secret-free child process environment
/// (`SCRUB_ENV` defense-in-depth).
///
/// Delegates to canonical [`animus_protocol::security::scrub_env`], ensuring `explicit_overrides`
/// can NEVER bypass sensitive-key filtering.
pub fn scrub_environment(
    source_env: impl IntoIterator<Item = (String, String)>,
    extra_allowlist: &[String],
    explicit_overrides: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    scrub_env(source_env, extra_allowlist, explicit_overrides)
}

/// Verified CLI argument specification for launching an isolated `agy acp` subprocess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpLaunchSpec {
    pub binary: String,
    pub args: Vec<String>,
}

/// Full configuration for spawning isolated `agy acp` subprocesses and warm pools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpProcessConfig {
    /// Executable name or path (defaults to `"agy"`).
    pub binary: String,
    /// Channel-isolated `--gemini-dir` directory (never shared with global/T3 defaults).
    pub gemini_dir: PathBuf,
    /// Channel-isolated `--app-data-dir` identifier (e.g. `antigravity-acp-dev`).
    pub app_data_dir: String,
    /// Always keep `true` to unlock native Streamable HTTP MCP (`mcpCapabilities.http: true`).
    pub process_per_session: bool,
    /// Hard guardrail; must always remain `true`.
    pub forbid_custom_agent_flag: bool,
    /// Disable telemetry in isolated ACP processes.
    pub disable_telemetry: bool,
    /// Optional OS sandbox flag for terminal tool execution.
    pub sandbox: bool,
    /// Additional workspace directories passed via repeated `--add-dir`.
    pub additional_dirs: Vec<PathBuf>,
    /// Optional extra CLI arguments (validated against `assert_no_agent_flag`).
    pub extra_args: Vec<String>,
    /// Optional working directory for the spawned subprocess.
    pub working_dir: Option<PathBuf>,
    /// Whether to scrub the child process environment (defaults to `true`).
    pub scrub_env: bool,
    /// Additional safe environment variable names preserved during scrubbing.
    pub env_allowlist: Vec<String>,
    /// Explicit environment variables injected into the child process.
    pub extra_env: BTreeMap<String, String>,
    /// Target warm pool size of pre-initialized ACP subprocesses.
    pub warm_pool_size: usize,
    /// Default control RPC timeout in milliseconds (`initialize`, `session/new`, `session/cancel`).
    pub request_timeout_ms: u64,
    /// Idle timeout (ms) without any `session/update` activity during `session/prompt` (default 180_000ms).
    pub prompt_idle_timeout_ms: u64,
    /// Hard wall-clock ceiling (ms) for a single `session/prompt` turn (default 1_800_000ms).
    pub prompt_max_timeout_ms: u64,
}

impl AcpProcessConfig {
    /// Builds a validated [`AcpProcessConfig`] bound strictly to the active [`ChannelSpec`].
    pub fn from_channel_spec(spec: &ChannelSpec, cfg: &AcpConfig) -> Result<Self, AcpError> {
        let mut extra_env = BTreeMap::new();
        extra_env.insert(
            animus_protocol::ENV_ANIMUS_CHANNEL.to_string(),
            spec.channel.as_str().to_string(),
        );
        extra_env.insert(
            animus_protocol::ENV_ANIMUS_PROFILE_DIR.to_string(),
            spec.profile_dir.display().to_string(),
        );
        extra_env.insert(
            crate::providers::ENV_ANIMUS_ACP_PROVIDER.to_string(),
            animus_protocol::AcpProviderKind::Antigravity
                .as_str()
                .to_string(),
        );

        let process_cfg = Self {
            binary: cfg.binary.clone(),
            gemini_dir: spec.gemini_dir.clone(),
            app_data_dir: spec.app_data_dir.clone(),
            process_per_session: cfg.process_per_session,
            forbid_custom_agent_flag: cfg.forbid_custom_agent_flag,
            disable_telemetry: true,
            sandbox: false,
            additional_dirs: Vec::new(),
            extra_args: Vec::new(),
            working_dir: None,
            scrub_env: true,
            env_allowlist: Vec::new(),
            extra_env,
            warm_pool_size: cfg.warm_pool_size,
            request_timeout_ms: 30_000,
            prompt_idle_timeout_ms: cfg.prompt_idle_timeout_ms,
            prompt_max_timeout_ms: cfg.prompt_max_timeout_ms,
        };
        process_cfg.validate()?;
        Ok(process_cfg)
    }

    /// Validates all isolation and safety invariants.
    pub fn validate(&self) -> Result<(), AcpError> {
        if self.binary.trim().is_empty() {
            return Err(AcpError::InvalidConfig(
                "ACP binary path cannot be empty".to_string(),
            ));
        }
        if !self.forbid_custom_agent_flag {
            return Err(AcpError::InvalidConfig(
                "forbid_custom_agent_flag must remain true to prevent --agent quota traps"
                    .to_string(),
            ));
        }
        if self.gemini_dir.as_os_str().is_empty() {
            return Err(AcpError::InvalidConfig(
                "channel-isolated gemini_dir must be non-empty".to_string(),
            ));
        }
        if self.app_data_dir.trim().is_empty() {
            return Err(AcpError::InvalidConfig(
                "channel-isolated app_data_dir must be non-empty".to_string(),
            ));
        }
        if self.request_timeout_ms == 0 {
            return Err(AcpError::InvalidConfig(
                "request_timeout_ms must be > 0".to_string(),
            ));
        }
        if self.prompt_idle_timeout_ms == 0 {
            return Err(AcpError::InvalidConfig(
                "prompt_idle_timeout_ms must be > 0".to_string(),
            ));
        }
        if self.prompt_max_timeout_ms < self.prompt_idle_timeout_ms {
            return Err(AcpError::InvalidConfig(
                "prompt_max_timeout_ms must be >= prompt_idle_timeout_ms".to_string(),
            ));
        }
        if self.extra_args.iter().any(|arg| {
            let trimmed = arg.trim();
            trimmed == "--dangerously-skip-permissions"
                || trimmed.starts_with("--dangerously-skip-permissions=")
        }) {
            return Err(AcpError::InvalidConfig(
                "forbidden silent '--dangerously-skip-permissions' flag; all tool permissions must route through JSON-RPC session/request_permission"
                    .to_string(),
            ));
        }
        assert_no_agent_flag(&self.extra_args)?;
        Ok(())
    }

    /// Builds the verified argv vector for `agy acp ...`, enforcing the post-condition
    /// that `--agent` can NEVER appear in the final argument list.
    pub fn build_args(&self) -> Result<Vec<String>, AcpError> {
        self.validate()?;

        let mut args = vec!["acp".to_string(), "--stdio".to_string()];
        if self.process_per_session {
            args.push("--process-per-session".to_string());
        }
        args.push("--gemini-dir".to_string());
        args.push(self.gemini_dir.display().to_string());
        args.push("--app-data-dir".to_string());
        args.push(self.app_data_dir.clone());

        if self.disable_telemetry {
            args.push("--disable-telemetry".to_string());
        }
        if self.sandbox {
            args.push("--sandbox".to_string());
        }
        for dir in &self.additional_dirs {
            args.push("--add-dir".to_string());
            args.push(dir.display().to_string());
        }
        args.extend(self.extra_args.iter().cloned());

        // Final hard post-condition assertion before any process spawn.
        assert_no_agent_flag(&args)?;
        Ok(args)
    }

    /// Converts this process configuration into a lightweight [`AcpLaunchSpec`].
    pub fn to_launch_spec(&self) -> Result<AcpLaunchSpec, AcpError> {
        Ok(AcpLaunchSpec {
            binary: self.binary.clone(),
            args: self.build_args()?,
        })
    }

    /// Computes the scrubbed environment map for spawning the child process.
    pub fn build_env(&self) -> BTreeMap<String, String> {
        if self.scrub_env {
            scrub_environment(std::env::vars(), &self.env_allowlist, &self.extra_env)
        } else {
            let mut env: BTreeMap<String, String> = std::env::vars().collect();
            for (k, v) in &self.extra_env {
                env.insert(k.clone(), v.clone());
            }
            env
        }
    }
}
