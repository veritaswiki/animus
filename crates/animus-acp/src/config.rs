use std::collections::BTreeMap;
use std::path::PathBuf;

use animus_protocol::{AcpConfig, ChannelSpec, ProtocolError};

use crate::error::AcpError;

/// Default minimal system environment allowlist preserved when `scrub_env` is active.
const DEFAULT_SAFE_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "TERM",
    "TZ",
    "TMPDIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "ANIMUS_CHANNEL",
    "ANIMUS_PROFILE_DIR",
];

/// Prefixes allowed when scrubbing environment variables.
const DEFAULT_SAFE_ENV_PREFIXES: &[&str] = &["LC_", "XDG_"];

/// Sensitive key fragments that are ALWAYS stripped from scrubbed child environments.
const SENSITIVE_ENV_FRAGMENTS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "API_KEY",
    "APIKEY",
    "PASSWORD",
    "PASSWD",
    "PRIVATE_KEY",
    "CREDENTIAL",
    "COOKIE",
    "AUTH_HEADER",
    "CF_ACCESS",
    "CLOUDFLARE_",
    "OPENAI_",
    "ANTHROPIC_",
    "AWS_",
    "GITHUB_",
    "GH_TOKEN",
];

/// Hard-code guardrail asserting that NO CLI argument array ever includes `--agent`
/// (in any form: `--agent`, `--agent=...`, `-agent`, `-agent=...`).
///
/// Defensive red line against Antigravity custom `--agent` 4.00x quota-consumption traps.
pub fn assert_no_agent_flag(args: &[String]) -> Result<(), AcpError> {
    for arg in args {
        let normalized = arg.trim();
        let lower = normalized.to_ascii_lowercase();
        if lower == "--agent"
            || lower.starts_with("--agent=")
            || lower == "-agent"
            || lower.starts_with("-agent=")
        {
            return Err(AcpError::ForbiddenAgentFlag(arg.clone()));
        }
    }
    Ok(())
}

/// Scrubs a raw environment map into a minimal, secret-free child process environment
/// (`SCRUB_ENV` defense-in-depth).
pub fn scrub_environment(
    source_env: impl IntoIterator<Item = (String, String)>,
    extra_allowlist: &[String],
    explicit_overrides: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut scrubbed = BTreeMap::new();

    for (key, value) in source_env {
        if is_sensitive_env_key(&key) {
            continue;
        }
        let explicitly_allowed = extra_allowlist.iter().any(|allowed| allowed == &key);
        let default_allowed = DEFAULT_SAFE_ENV_KEYS.contains(&key.as_str())
            || DEFAULT_SAFE_ENV_PREFIXES
                .iter()
                .any(|prefix| key.starts_with(prefix));

        if explicitly_allowed || default_allowed {
            scrubbed.insert(key, value);
        }
    }

    for (key, value) in explicit_overrides {
        scrubbed.insert(key.clone(), value.clone());
    }

    scrubbed
}

fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    SENSITIVE_ENV_FRAGMENTS
        .iter()
        .any(|frag| upper.contains(frag))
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
    /// Default request timeout in milliseconds.
    pub request_timeout_ms: u64,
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
        debug_assert!(
            !args.iter().any(|a| a.eq_ignore_ascii_case("--agent")
                || a.to_ascii_lowercase().starts_with("--agent=")),
            "hard invariant violation: --agent must never be passed to agy acp"
        );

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

/// Builds a strictly isolated `agy acp` launch specification for the active channel.
///
/// Backwards-compatible convenience entrypoint wrapping [`AcpProcessConfig`].
pub fn build_acp_launch_spec(
    spec: &ChannelSpec,
    cfg: &AcpConfig,
) -> Result<AcpLaunchSpec, ProtocolError> {
    let process_cfg = AcpProcessConfig::from_channel_spec(spec, cfg).map_err(|err| match err {
        AcpError::Protocol(p) => p,
        other => ProtocolError::ConfigValidation(other.to_string()),
    })?;
    process_cfg
        .to_launch_spec()
        .map_err(|err| ProtocolError::ConfigValidation(err.to_string()))
}
