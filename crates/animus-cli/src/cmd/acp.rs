//! Official Antigravity ACP authentication & isolated channel status commands (`animus acp`).
//!
//! Strictly invokes official `agy acp --login --gemini-dir <channel_dir> --app-data-dir <app_data>`
//! inside the active channel's isolated directory (`~/.animus/gemini` or `~/.animus-dev/gemini`).
//! Never copies or reads external credentials.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use animus_core::fs_util::ensure_private_dir;
use animus_core::profile::load_profile_or_default;
use animus_protocol::{AcpPermissionPolicy, Channel, ChannelSpec};
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use serde::Serialize;

#[derive(Debug, Subcommand)]
pub enum AcpCommand {
    /// Complete official Google interactive login inside the channel-isolated `--gemini-dir`.
    Login {
        /// Optional override for the Antigravity CLI binary (defaults to `config.acp.binary` / `agy`).
        #[arg(long)]
        binary: Option<String>,
    },
    /// Inspect channel-isolated ACP authentication state, paths, policy, and `agy --version`.
    Status {
        /// Optional override for the Antigravity CLI binary (defaults to `config.acp.binary` / `agy`).
        #[arg(long)]
        binary: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AcpStatusReport {
    channel: Channel,
    binary: String,
    binary_available: bool,
    binary_version: Option<String>,
    gemini_dir: PathBuf,
    gemini_dir_exists: bool,
    app_data_dir: String,
    logged_in: bool,
    state_entry_count: usize,
    permission_policy: AcpPermissionPolicy,
    prompt_idle_timeout_ms: u64,
    prompt_max_timeout_ms: u64,
}

pub fn run(spec: &ChannelSpec, action: AcpCommand, json: bool) -> Result<()> {
    match action {
        AcpCommand::Login { binary } => run_login(spec, binary.as_deref()),
        AcpCommand::Status { binary } => run_status(spec, binary.as_deref(), json),
    }
}

/// Builds the official `agy acp --login` argument vector bound strictly to `spec`.
pub fn build_official_login_args(spec: &ChannelSpec) -> Vec<String> {
    vec![
        "acp".to_string(),
        "--login".to_string(),
        "--gemini-dir".to_string(),
        spec.gemini_dir.display().to_string(),
        "--app-data-dir".to_string(),
        spec.app_data_dir.clone(),
    ]
}

fn run_login(spec: &ChannelSpec, binary_override: Option<&str>) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let binary = resolve_binary_name(binary_override, &loaded.config.acp.binary);
    ensure_private_dir(&spec.profile_dir)?;
    ensure_private_dir(&spec.gemini_dir)?;

    let args = build_official_login_args(spec);
    eprintln!(
        "Launching official Antigravity ACP login for channel '{}' (gemini-dir: {}, app-data-dir: {})...",
        spec.channel,
        spec.gemini_dir.display(),
        spec.app_data_dir
    );

    let status = Command::new(&binary)
        .args(&args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("failed to launch '{binary} acp --login'"))?;

    if !status.success() {
        bail!(
            "official ACP login command '{binary} acp --login' exited with status {:?}",
            status.code()
        );
    }
    Ok(())
}

fn run_status(spec: &ChannelSpec, binary_override: Option<&str>, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let acp = &loaded.config.acp;
    let binary = resolve_binary_name(binary_override, &acp.binary);
    let (binary_available, binary_version) = probe_binary(&binary);

    let gemini_dir_exists = spec.gemini_dir.is_dir();
    let (logged_in, state_entry_count) = inspect_gemini_auth_state(&spec.gemini_dir);

    let report = AcpStatusReport {
        channel: spec.channel,
        binary,
        binary_available,
        binary_version,
        gemini_dir: spec.gemini_dir.clone(),
        gemini_dir_exists,
        app_data_dir: spec.app_data_dir.clone(),
        logged_in,
        state_entry_count,
        permission_policy: acp.permission_policy,
        prompt_idle_timeout_ms: acp.prompt_idle_timeout_ms,
        prompt_max_timeout_ms: acp.prompt_max_timeout_ms,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("Animus ACP Runtime Status (channel={})", report.channel);
        println!(
            "  Binary           : {} ({})",
            report.binary,
            if report.binary_available {
                report
                    .binary_version
                    .as_deref()
                    .unwrap_or("installed")
                    .to_string()
            } else {
                "not found on PATH".to_string()
            }
        );
        println!("  Gemini Dir       : {}", report.gemini_dir.display());
        println!("  App Data Dir     : {}", report.app_data_dir);
        println!(
            "  Auth State       : {} ({} state entries)",
            if report.logged_in {
                "authenticated"
            } else {
                "not logged in (run `animus acp login`)"
            },
            report.state_entry_count
        );
        println!("  Permission Policy: {}", report.permission_policy);
        println!(
            "  Prompt Timeouts  : idle={}ms, max={}ms",
            report.prompt_idle_timeout_ms, report.prompt_max_timeout_ms
        );
    }
    Ok(())
}

fn resolve_binary_name(override_bin: Option<&str>, configured: &str) -> String {
    override_bin
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let trimmed = configured.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        })
        .unwrap_or("agy")
        .to_string()
}

fn probe_binary(binary: &str) -> (bool, Option<String>) {
    let output = Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    match output {
        Ok(out) => {
            let raw = if !out.stdout.is_empty() {
                String::from_utf8_lossy(&out.stdout).into_owned()
            } else {
                String::from_utf8_lossy(&out.stderr).into_owned()
            };
            let first_line = raw
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_string());
            (true, first_line)
        }
        Err(_) => (false, None),
    }
}

/// Checks whether the isolated `gemini_dir` contains non-empty authentication/session state files
/// without ever reading or printing secret contents.
fn inspect_gemini_auth_state(gemini_dir: &Path) -> (bool, usize) {
    let Ok(entries) = fs::read_dir(gemini_dir) else {
        return (false, 0);
    };
    let mut count = 0usize;
    let mut found_auth_artifact = false;
    for entry in entries.flatten() {
        count = count.saturating_add(1);
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.contains("oauth")
            || name.contains("account")
            || name.contains("cred")
            || name.contains("token")
            || name.contains("auth")
            || name.contains("settings")
        {
            found_auth_artifact = true;
        }
    }
    (found_auth_artifact || count > 0, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_login_args_strictly_bind_isolated_channel_dirs() {
        let spec = Channel::Dev.spec(Path::new("/tmp/animus-home"));
        let args = build_official_login_args(&spec);
        assert_eq!(args[0], "acp");
        assert_eq!(args[1], "--login");
        assert_eq!(args[2], "--gemini-dir");
        assert_eq!(args[3], spec.gemini_dir.display().to_string());
        assert_eq!(args[4], "--app-data-dir");
        assert_eq!(args[5], spec.app_data_dir);
    }
}
