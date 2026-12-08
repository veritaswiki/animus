use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use animus_protocol::{AcpConfig, MeshAgentDescriptor};

use crate::auth::build_effective_search_path;

use super::registry::AcpProviderRegistry;

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_millis(300);
pub(crate) const MAX_VERSION_PROBE_BYTES: usize = 64 * 1024;
const PIPE_DRAIN_CHUNK_BYTES: usize = 4096;

pub fn discover_local_agents(host_id: &str, acp_cfg: &AcpConfig) -> Vec<MeshAgentDescriptor> {
    let path_env = std::env::var_os("PATH");
    let effective_path = build_effective_search_path(path_env.as_deref());
    discover_local_agents_with_path(host_id, acp_cfg, effective_path.as_deref(), true)
}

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

fn drain_bounded_pipe<R: Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut captured = Vec::new();
    let mut chunk = [0u8; PIPE_DRAIN_CHUNK_BYTES];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if captured.len() < max_bytes {
                    let remaining = max_bytes.saturating_sub(captured.len());
                    let take = n.min(remaining);
                    if let Some(slice) = chunk.get(..take) {
                        captured.extend_from_slice(slice);
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    captured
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

    let deadline = Instant::now() + VERSION_PROBE_TIMEOUT;
    let mut child = loop {
        match cmd.spawn() {
            Ok(child) => break child,
            Err(err) if err.raw_os_error() == Some(26) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    };
    let stdout_handle = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || drain_bounded_pipe(stdout, MAX_VERSION_PROBE_BYTES))
    });
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || drain_bounded_pipe(stderr, MAX_VERSION_PROBE_BYTES))
    });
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

    let stdout = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();

    let combined = if !stdout.is_empty() {
        String::from_utf8_lossy(&stdout).into_owned()
    } else {
        String::from_utf8_lossy(&stderr).into_owned()
    };
    sanitize_version_output(&combined)
}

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
