//! Multi-ACP provider specification registry, safe argument guardrail, routing policy,
//! and non-invasive local ACP binary discovery.
//!
//! Enforces the hard Antigravity safety invariant at both compile time and runtime:
//! `AcpProviderKind::Antigravity` unconditionally rejects custom agent CLI flags.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use animus_protocol::{
    AcpConfig, AcpProviderCapabilities, AcpProviderKind, ChannelSpec, MeshAgentDescriptor,
    MeshAgentStatus,
};

use crate::auth::build_effective_search_path;
use crate::config::{assert_no_agent_flag, AcpLaunchSpec, AcpProcessConfig};
use crate::error::AcpError;

/// Environment variable exported to child ACP processes and lifecycle hooks identifying
/// the active ACP engine provider (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`).
pub const ENV_ANIMUS_ACP_PROVIDER: &str = "ANIMUS_ACP_PROVIDER";

/// Maximum wall-clock wait when probing a discovered binary's `--version` output.
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_millis(300);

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

/// Resolved routing decision selecting a concrete [`AcpProviderSpec`] for a session or dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRouteDecision {
    pub spec: AcpProviderSpec,
    pub reason: String,
}

/// Registry of built-in and custom ACP providers with multi-provider routing and discovery.
#[derive(Debug, Clone)]
pub struct AcpProviderRegistry {
    default_provider: AcpProviderKind,
    specs: BTreeMap<String, AcpProviderSpec>,
    order: Vec<String>,
}

impl AcpProviderRegistry {
    /// Builds a validated registry from [`AcpConfig`], registering all 5 built-in providers
    /// (`Antigravity`, `ClaudeCode`, `Codex`, `Pi`, `OpenCode`) plus configured `custom_providers`.
    pub fn from_config(cfg: &AcpConfig) -> Result<Self, AcpError> {
        if !cfg.forbid_custom_agent_flag {
            return Err(AcpError::InvalidConfig(
                "acp.forbid_custom_agent_flag must remain true".to_string(),
            ));
        }

        let mut specs = BTreeMap::new();
        let mut order = Vec::new();

        for kind in [
            AcpProviderKind::Antigravity,
            AcpProviderKind::ClaudeCode,
            AcpProviderKind::Codex,
            AcpProviderKind::Pi,
            AcpProviderKind::OpenCode,
        ] {
            let spec = AcpProviderSpec::builtin(kind, cfg);
            order.push(spec.id.clone());
            specs.insert(spec.id.clone(), spec);
        }

        for (raw_id, command) in &cfg.custom_providers {
            let spec = AcpProviderSpec::custom(raw_id, command)?;
            if !specs.contains_key(&spec.id) {
                order.push(spec.id.clone());
            }
            specs.insert(spec.id.clone(), spec);
        }

        Ok(Self {
            default_provider: cfg.default_provider,
            specs,
            order,
        })
    }

    /// Returns the configured default provider kind.
    pub fn default_provider(&self) -> AcpProviderKind {
        self.default_provider
    }

    /// Lists all registered provider specifications in deterministic display order.
    pub fn specs(&self) -> Vec<&AcpProviderSpec> {
        self.order
            .iter()
            .filter_map(|id| self.specs.get(id))
            .collect()
    }

    /// Looks up a registered provider specification by canonical ID (e.g. `"antigravity"` or custom ID).
    pub fn get(&self, id: &str) -> Option<&AcpProviderSpec> {
        self.specs.get(id)
    }

    /// Looks up the primary specification for a [`AcpProviderKind`].
    pub fn get_by_kind(&self, kind: AcpProviderKind) -> Option<&AcpProviderSpec> {
        if let Some(exact) = self.specs.get(kind.as_str()) {
            return Some(exact);
        }
        self.order
            .iter()
            .filter_map(|id| self.specs.get(id))
            .find(|spec| spec.kind == kind)
    }

    /// Resolves a session/dispatch provider using the canonical fallback chain:
    /// 1. Explicit `requested_agent_id` suffix matching a registered provider ID
    /// 2. Explicit `requested_provider`
    /// 3. Configured `AcpConfig.default_provider`
    /// 4. Safe fallback [`AcpProviderKind::Antigravity`]
    pub fn resolve_route(
        &self,
        requested_provider: Option<AcpProviderKind>,
        requested_agent_id: Option<&str>,
    ) -> Result<ProviderRouteDecision, AcpError> {
        if let Some(agent_id) = requested_agent_id.map(str::trim).filter(|s| !s.is_empty()) {
            let suffix = agent_id
                .rsplit_once(':')
                .map(|(_, right)| right)
                .unwrap_or(agent_id);
            if let Some(spec) = self.specs.get(suffix) {
                return Ok(ProviderRouteDecision {
                    spec: spec.clone(),
                    reason: format!("matched explicit agentId '{agent_id}'"),
                });
            }
            if let Ok(parsed_kind) = AcpProviderKind::parse(suffix) {
                if let Some(spec) = self.get_by_kind(parsed_kind) {
                    return Ok(ProviderRouteDecision {
                        spec: spec.clone(),
                        reason: format!("matched provider kind from agentId '{agent_id}'"),
                    });
                }
            }
        }

        if let Some(provider) = requested_provider {
            if let Some(spec) = self.get_by_kind(provider) {
                return Ok(ProviderRouteDecision {
                    spec: spec.clone(),
                    reason: format!("explicit provider '{provider}'"),
                });
            }
        }

        if let Some(spec) = self.get_by_kind(self.default_provider) {
            return Ok(ProviderRouteDecision {
                spec: spec.clone(),
                reason: format!("configured default_provider '{}'", self.default_provider),
            });
        }

        let fallback = self
            .get_by_kind(AcpProviderKind::Antigravity)
            .ok_or_else(|| {
                AcpError::InvalidConfig(
                    "Antigravity fallback provider missing from registry".to_string(),
                )
            })?;
        Ok(ProviderRouteDecision {
            spec: fallback.clone(),
            reason: "fallback to antigravity".to_string(),
        })
    }

    /// Scans `search_path` (or configured binary paths) non-invasively for all registered
    /// providers and returns sanitized [`MeshAgentDescriptor`] records with zero leaked host paths.
    pub fn discover_agents(
        &self,
        host_id: &str,
        search_path: Option<&OsStr>,
        probe_version: bool,
    ) -> Vec<MeshAgentDescriptor> {
        let safe_host = sanitize_provider_id(host_id);
        let host_label = if safe_host.is_empty() {
            "local".to_string()
        } else {
            safe_host
        };

        self.specs()
            .into_iter()
            .map(|spec| {
                let resolved = find_executable(&spec.binary, search_path);
                let (available, status, version) = match resolved {
                    Some(bin_path) => {
                        let ver = if probe_version {
                            probe_binary_version(&bin_path, &spec.version_args)
                                .unwrap_or_else(|| "detected".to_string())
                        } else {
                            "detected".to_string()
                        };
                        (true, MeshAgentStatus::Ready, ver)
                    }
                    None => (false, MeshAgentStatus::Offline, "unavailable".to_string()),
                };

                let mut capabilities = spec.capabilities;
                if spec.kind == AcpProviderKind::Antigravity {
                    capabilities.forbid_custom_agent_flag = true;
                }

                MeshAgentDescriptor {
                    agent_id: format!("{host_label}:{}", spec.id),
                    host_id: host_label.clone(),
                    provider: spec.kind,
                    display_name: spec.display_name.clone(),
                    version,
                    available,
                    status,
                    active_sessions: 0,
                    capabilities,
                    tags: spec.tags.clone(),
                }
            })
            .collect()
    }
}

/// Non-invasively discovers locally available ACP providers on the current process `PATH`
/// and standard user/system install fallback directories (plus any configured `AcpConfig.custom_providers`).
///
/// Returned [`MeshAgentDescriptor`] fields are strictly sanitized and NEVER expose absolute
/// host filesystem paths.
pub fn discover_local_agents(host_id: &str, acp_cfg: &AcpConfig) -> Vec<MeshAgentDescriptor> {
    let path_env = std::env::var_os("PATH");
    let effective_path = build_effective_search_path(path_env.as_deref());
    discover_local_agents_with_path(host_id, acp_cfg, effective_path.as_deref(), true)
}

/// Deterministic variant of [`discover_local_agents`] allowing explicit `PATH` and version-probing
/// control (ideal for unit tests and isolated discovery).
pub fn discover_local_agents_with_path(
    host_id: &str,
    acp_cfg: &AcpConfig,
    search_path: Option<&OsStr>,
    probe_version: bool,
) -> Vec<MeshAgentDescriptor> {
    match AcpProviderRegistry::from_config(acp_cfg) {
        Ok(registry) => registry.discover_agents(host_id, search_path, probe_version),
        Err(err) => {
            tracing::warn!(error = %err, "falling back to default ACP registry during discovery");
            match AcpProviderRegistry::from_config(&AcpConfig::default()) {
                Ok(fallback) => fallback.discover_agents(host_id, search_path, probe_version),
                Err(_) => Vec::new(),
            }
        }
    }
}

/// Resolves an ACP provider executable binary on the current process `PATH`, standard fallback
/// installation directories (`$HOME/.local/bin`, `$HOME/.npm-global/bin`, `$HOME/.bun/bin`,
/// `$HOME/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`), or as a direct path.
pub fn resolve_provider_binary(binary: &str) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH");
    let effective_path = build_effective_search_path(path_env.as_deref());
    find_executable(binary, effective_path.as_deref())
}

fn find_executable(binary: &str, search_path: Option<&OsStr>) -> Option<PathBuf> {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return None;
    }

    let direct = Path::new(trimmed);
    if trimmed.contains('/') || trimmed.contains('\\') {
        return is_executable_file(direct).then(|| direct.to_path_buf());
    }

    let paths = search_path?;
    for dir in std::env::split_paths(paths) {
        let candidate = dir.join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn probe_binary_version(binary_path: &Path, version_args: &[String]) -> Option<String> {
    let mut cmd = Command::new(binary_path);
    cmd.args(version_args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }

    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + VERSION_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let output = child.wait_with_output().ok()?;
    let combined = if !output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    sanitize_version_output(&combined)
}

/// Extracts a safe, path-free version string (<= 32 chars) from raw CLI version output.
pub fn sanitize_version_output(raw: &str) -> Option<String> {
    let first_line = raw.lines().find(|l| !l.trim().is_empty())?.trim();
    for raw_tok in first_line.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '[' | ']'));
        if tok.is_empty() || tok.contains('/') || tok.contains('\\') {
            continue;
        }
        let cleaned = tok.strip_prefix('v').unwrap_or(tok);
        let has_digit = cleaned.chars().any(|c| c.is_ascii_digit());
        let has_dot = cleaned.contains('.');
        let safe_chars = cleaned
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
        if has_digit && has_dot && safe_chars {
            let capped: String = cleaned.chars().take(32).collect();
            return Some(capped);
        }
    }
    None
}

fn sanitize_provider_id(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use animus_protocol::Channel;

    use super::*;

    fn create_fake_binary(dir: &Path, name: &str, version_line: &str) -> PathBuf {
        let path = dir.join(name);
        let script = format!("#!/bin/sh\necho \"{version_line}\"\n");
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[test]
    fn registry_enforces_antigravity_guardrail_and_isolates_launch_spec() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let cfg = AcpConfig::default();
        let registry = AcpProviderRegistry::from_config(&cfg).unwrap();

        let agy = registry.get("antigravity").expect("antigravity registered");
        assert!(agy.capabilities.forbid_custom_agent_flag);

        let ok_launch = agy
            .build_launch_spec(&spec, &cfg, &["--sandbox".to_string()])
            .expect("valid Antigravity launch spec");
        assert_eq!(ok_launch.binary, "agy");
        assert!(ok_launch
            .args
            .contains(&"--process-per-session".to_string()));
        assert!(ok_launch.args.contains(&"--gemini-dir".to_string()));
        assert!(ok_launch.args.contains(&"--app-data-dir".to_string()));

        // Every `--agent` form MUST be rejected for Antigravity!
        for bad in [
            vec!["--agent".to_string(), "custom".to_string()],
            vec!["--agent=custom".to_string()],
            vec!["-agent".to_string(), "foo".to_string()],
            vec!["--AGENT=bar".to_string()],
        ] {
            let err = validate_provider_args(AcpProviderKind::Antigravity, &bad)
                .expect_err("Antigravity must reject custom agent flags");
            assert!(matches!(err, AcpError::ForbiddenAgentFlag(_)));

            let build_err = agy
                .build_launch_spec(&spec, &cfg, &bad)
                .expect_err("Antigravity launch spec must reject custom agent flags");
            assert!(matches!(build_err, AcpError::ForbiddenAgentFlag(_)));
        }

        // Non-Antigravity provider validates clean args cleanly.
        assert!(
            validate_provider_args(AcpProviderKind::ClaudeCode, &["--verbose".to_string()]).is_ok()
        );
    }

    #[test]
    fn provider_routing_follows_explicit_then_default_then_antigravity_fallback() {
        let mut cfg = AcpConfig {
            default_provider: AcpProviderKind::Codex,
            ..Default::default()
        };
        cfg.custom_providers.insert(
            "lab-acp".to_string(),
            "/usr/local/bin/lab-acp --stdio".to_string(),
        );

        let registry = AcpProviderRegistry::from_config(&cfg).unwrap();

        // 1. Explicit agentId selects custom provider.
        let r1 = registry
            .resolve_route(None, Some("host-01:lab-acp"))
            .unwrap();
        assert_eq!(r1.spec.kind, AcpProviderKind::Custom);
        assert_eq!(r1.spec.id, "lab-acp");

        // 2. Explicit provider takes precedence over default_provider.
        let r2 = registry
            .resolve_route(Some(AcpProviderKind::Pi), None)
            .unwrap();
        assert_eq!(r2.spec.kind, AcpProviderKind::Pi);

        // 3. Unspecified falls back to AcpConfig.default_provider.
        let r3 = registry.resolve_route(None, None).unwrap();
        assert_eq!(r3.spec.kind, AcpProviderKind::Codex);

        // 4. Default AcpConfig falls back to Antigravity.
        let default_reg = AcpProviderRegistry::from_config(&AcpConfig::default()).unwrap();
        let r4 = default_reg.resolve_route(None, None).unwrap();
        assert_eq!(r4.spec.kind, AcpProviderKind::Antigravity);
    }

    #[test]
    fn discover_local_agents_probes_versions_and_never_exposes_host_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        create_fake_binary(
            &bin_dir,
            "agy",
            "antigravity-cli v1.9.4 (/secret/host/path)",
        );
        create_fake_binary(&bin_dir, "claude", "claude 2.1.0");
        let custom_bin = create_fake_binary(&bin_dir, "my-custom-acp", "custom-acp 0.4.2-beta");

        let mut cfg = AcpConfig::default();
        cfg.custom_providers.insert(
            "my-custom".to_string(),
            format!("{} --stdio", custom_bin.display()),
        );

        let search_path = OsString::from(bin_dir.as_os_str());
        let agents = discover_local_agents_with_path("host-01", &cfg, Some(&search_path), true);

        // 5 built-in + 1 custom = 6 descriptors
        assert_eq!(agents.len(), 6);

        let agy = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Antigravity)
            .unwrap();
        assert!(agy.available);
        assert_eq!(agy.status, MeshAgentStatus::Ready);
        assert_eq!(agy.version, "1.9.4");
        assert!(agy.capabilities.forbid_custom_agent_flag);

        let claude = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::ClaudeCode)
            .unwrap();
        assert!(claude.available);
        assert_eq!(claude.version, "2.1.0");

        let codex = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Codex)
            .unwrap();
        assert!(!codex.available);
        assert_eq!(codex.status, MeshAgentStatus::Offline);

        let custom = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Custom)
            .unwrap();
        assert!(custom.available);
        assert_eq!(custom.version, "0.4.2-beta");
        assert_eq!(custom.display_name, "Custom ACP (my-custom)");

        // Hard privacy invariant: NO absolute host path may leak into any descriptor field.
        let tmp_str = tmp.path().display().to_string();
        for agent in &agents {
            let encoded = serde_json::to_string(agent).unwrap();
            assert!(
                !encoded.contains(&tmp_str),
                "leaked host path in descriptor: {encoded}"
            );
            assert!(
                !agent.display_name.contains('/'),
                "display_name must never contain paths: {}",
                agent.display_name
            );
            assert!(
                !agent.version.contains('/'),
                "version must never contain paths: {}",
                agent.version
            );
        }
    }
}
