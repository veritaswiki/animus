use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use animus_protocol::{AcpConfig, MeshAgentDescriptor};

use crate::auth::build_effective_search_path;

use super::registry::AcpProviderRegistry;

/// Maximum wall-clock wait when probing a discovered binary's `--version` output.
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_millis(300);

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

pub(super) fn find_executable(binary: &str, search_path: Option<&OsStr>) -> Option<PathBuf> {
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

pub(super) fn probe_binary_version(binary_path: &Path, version_args: &[String]) -> Option<String> {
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

pub(super) fn sanitize_provider_id(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect()
}
