use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use animus_core::profile::{
    ensure_outside_repo, load_profile_or_default, verify_profile_permissions,
};
use animus_protocol::security::contains_forbidden_agent_flag_in_text;
use animus_protocol::{Channel, ChannelSpec};
use anyhow::{bail, Result};
use clap::Subcommand;
use serde::Serialize;

use crate::cmd::task::inspect_ledger_health;

const GATE_SCHEMA_VERSION: &str = "1";
const MAX_CONFIG_READ_BYTES: usize = 1024 * 1024;

#[derive(Debug, Subcommand)]
pub enum GateCommand {
    Check {
        #[arg(
            long,
            default_value_t = false,
            help = "Treat warnings as gate failures"
        )]
        strict: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum GateStatus {
    Pass,
    Warn,
    Fail,
}

impl GateStatus {
    const fn tag(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateCheck {
    pub id: String,
    pub status: GateStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateSummary {
    pub pass: usize,
    pub warn: usize,
    pub fail: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateReport {
    pub schema_version: &'static str,
    pub channel: Channel,
    pub profile_dir: PathBuf,
    pub passed: bool,
    pub strict: bool,
    pub summary: GateSummary,
    pub checks: Vec<GateCheck>,
}

pub fn run(spec: &ChannelSpec, action: GateCommand, json: bool) -> Result<()> {
    match action {
        GateCommand::Check { strict } => {
            let report = evaluate_gate(spec, strict);
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Animus Gate ({}) — {} pass, {} warn, {} fail (passed={})",
                    report.channel,
                    report.summary.pass,
                    report.summary.warn,
                    report.summary.fail,
                    report.passed
                );
                for check in &report.checks {
                    println!(
                        "  [{:4}] {:24} {}",
                        check.status.tag(),
                        check.id,
                        check.detail
                    );
                }
            }
            if !report.passed {
                bail!(
                    "gate check failed: {} failure(s), {} warning(s) (strict={})",
                    report.summary.fail,
                    report.summary.warn,
                    report.strict
                );
            }
            Ok(())
        }
    }
}

fn evaluate_gate(spec: &ChannelSpec, strict: bool) -> GateReport {
    let checks = vec![
        check_channel_isolation(spec),
        check_dual_channel_boundary(spec),
        check_profile_permissions(spec),
        check_config_guardrails(spec),
        check_task_ledger_integrity(spec),
    ];

    let pass = checks
        .iter()
        .filter(|c| c.status == GateStatus::Pass)
        .count();
    let warn = checks
        .iter()
        .filter(|c| c.status == GateStatus::Warn)
        .count();
    let fail = checks
        .iter()
        .filter(|c| c.status == GateStatus::Fail)
        .count();
    let passed = fail == 0 && (!strict || warn == 0);

    GateReport {
        schema_version: GATE_SCHEMA_VERSION,
        channel: spec.channel,
        profile_dir: spec.profile_dir.clone(),
        passed,
        strict,
        summary: GateSummary { pass, warn, fail },
        checks,
    }
}

fn check_channel_isolation(spec: &ChannelSpec) -> GateCheck {
    if let Err(err) = ensure_outside_repo(&spec.profile_dir, None) {
        return GateCheck {
            id: "channel_isolation".to_string(),
            status: GateStatus::Fail,
            detail: err.to_string(),
        };
    }

    if let Some(parent) = spec.profile_dir.parent() {
        if let Err(err) = ChannelSpec::ensure_isolated(spec.channel, parent, &spec.profile_dir) {
            return GateCheck {
                id: "channel_isolation".to_string(),
                status: GateStatus::Fail,
                detail: err.to_string(),
            };
        }
    }

    if let Some(home) = std::env::var_os("HOME") {
        let home_path = PathBuf::from(home);
        if let Err(err) = ChannelSpec::ensure_isolated(spec.channel, &home_path, &spec.profile_dir)
        {
            return GateCheck {
                id: "channel_isolation".to_string(),
                status: GateStatus::Fail,
                detail: err.to_string(),
            };
        }
    }

    GateCheck {
        id: "channel_isolation".to_string(),
        status: GateStatus::Pass,
        detail: format!(
            "channel={} profile_dir={} isolated outside repo and opposite channel",
            spec.channel,
            spec.profile_dir.display()
        ),
    }
}

fn check_dual_channel_boundary(spec: &ChannelSpec) -> GateCheck {
    let opposite = spec.channel.opposite();
    let mut collisions = Vec::new();

    if spec.channel.profile_dir_name() == opposite.profile_dir_name() {
        collisions.push("profile_dir_name");
    }
    if spec.http_port == opposite.http_port() {
        collisions.push("http_port");
    }
    if spec.macos_bundle_id == opposite.macos_bundle_id() {
        collisions.push("macos_bundle_id");
    }
    if spec.systemd_service == opposite.systemd_service_name() {
        collisions.push("systemd_service");
    }
    if spec.daemon_binary_name == opposite.daemon_binary_name() {
        collisions.push("daemon_binary_name");
    }

    if collisions.is_empty() {
        GateCheck {
            id: "dual_channel_boundary".to_string(),
            status: GateStatus::Pass,
            detail: format!(
                "{} vs {} boundaries disjoint (port={}, bundle={}, service={}, bin={})",
                spec.channel,
                opposite,
                spec.http_port,
                spec.macos_bundle_id,
                spec.systemd_service,
                spec.daemon_binary_name
            ),
        }
    } else {
        GateCheck {
            id: "dual_channel_boundary".to_string(),
            status: GateStatus::Fail,
            detail: format!(
                "boundary collision with {}: {}",
                opposite,
                collisions.join(", ")
            ),
        }
    }
}

fn check_profile_permissions(spec: &ChannelSpec) -> GateCheck {
    if !spec.profile_dir.exists() {
        return GateCheck {
            id: "profile_permissions".to_string(),
            status: GateStatus::Warn,
            detail: format!(
                "profile directory '{}' not initialized yet",
                spec.profile_dir.display()
            ),
        };
    }

    let audit = verify_profile_permissions(spec);
    let bad: Vec<String> = audit
        .iter()
        .filter(|entry| entry.exists && !entry.ok)
        .map(|entry| {
            format!(
                "{} (got {:04o}, expected {:04o})",
                entry.path.display(),
                entry.actual_mode.unwrap_or(0),
                entry.expected_mode
            )
        })
        .collect();

    if bad.is_empty() {
        GateCheck {
            id: "profile_permissions".to_string(),
            status: GateStatus::Pass,
            detail: "all existing profile paths satisfy 0700/0600 permissions".to_string(),
        }
    } else {
        GateCheck {
            id: "profile_permissions".to_string(),
            status: GateStatus::Fail,
            detail: format!("permission mismatch: {}", bad.join(", ")),
        }
    }
}

fn read_regular_text_bounded(path: &Path, max_bytes: usize) -> Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        bail!(
            "config '{}' must be a regular file (symlinks are rejected)",
            path.display()
        );
    }
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        bail!(
            "config '{}' exceeds maximum allowed size of {} bytes",
            path.display(),
            max_bytes
        );
    }
    String::from_utf8(buf)
        .map_err(|err| anyhow::anyhow!("invalid UTF-8 in '{}': {err}", path.display()))
}

fn check_config_guardrails(spec: &ChannelSpec) -> GateCheck {
    if !spec.config_file.exists() {
        return GateCheck {
            id: "config_guardrails".to_string(),
            status: GateStatus::Warn,
            detail: format!(
                "config '{}' not initialized yet",
                spec.config_file.display()
            ),
        };
    }

    let raw = match read_regular_text_bounded(&spec.config_file, MAX_CONFIG_READ_BYTES) {
        Ok(text) => text,
        Err(err) => {
            return GateCheck {
                id: "config_guardrails".to_string(),
                status: GateStatus::Fail,
                detail: err.to_string(),
            };
        }
    };

    if let Some(flag) = contains_forbidden_agent_flag_in_text(&raw) {
        return GateCheck {
            id: "config_guardrails".to_string(),
            status: GateStatus::Fail,
            detail: format!("config contains forbidden agent flag '{flag}'"),
        };
    }

    match load_profile_or_default(spec) {
        Ok(loaded) => {
            if !loaded.config.acp.forbid_custom_agent_flag {
                GateCheck {
                    id: "config_guardrails".to_string(),
                    status: GateStatus::Fail,
                    detail: "acp.forbid_custom_agent_flag must remain true".to_string(),
                }
            } else {
                GateCheck {
                    id: "config_guardrails".to_string(),
                    status: GateStatus::Pass,
                    detail: "config valid and forbid_custom_agent_flag=true".to_string(),
                }
            }
        }
        Err(err) => GateCheck {
            id: "config_guardrails".to_string(),
            status: GateStatus::Fail,
            detail: err.to_string(),
        },
    }
}

fn check_task_ledger_integrity(spec: &ChannelSpec) -> GateCheck {
    match inspect_ledger_health(spec) {
        Ok(health) if !health.exists => GateCheck {
            id: "task_ledger_integrity".to_string(),
            status: GateStatus::Pass,
            detail: "no task ledger yet".to_string(),
        },
        Ok(health) => {
            let mode_str = health
                .file_mode
                .map(|m| format!("{m:04o}"))
                .unwrap_or_else(|| "n/a".to_string());
            let detail = format!(
                "mode={mode_str} total={} active={} stalled={}",
                health.total_tasks, health.active_tasks, health.stalled_tasks
            );
            if health.stalled_tasks > 0 {
                GateCheck {
                    id: "task_ledger_integrity".to_string(),
                    status: GateStatus::Warn,
                    detail,
                }
            } else {
                GateCheck {
                    id: "task_ledger_integrity".to_string(),
                    status: GateStatus::Pass,
                    detail,
                }
            }
        }
        Err(err) => GateCheck {
            id: "task_ledger_integrity".to_string(),
            status: GateStatus::Fail,
            detail: err.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
    use animus_core::profile::init_profile;
    use tempfile::tempdir;

    use super::*;
    use crate::cmd::task::ledger_path_for;

    #[test]
    fn initialized_profile_passes_strict_gate() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        init_profile(&spec, false).expect("init profile");

        let report = evaluate_gate(&spec, true);
        assert!(report.passed, "expected strict pass: {report:?}");
        assert_eq!(report.schema_version, "1");
        assert_eq!(report.summary.fail, 0);
        assert_eq!(report.summary.warn, 0);
        assert_eq!(report.summary.pass, 5);
    }

    #[test]
    fn uninitialized_profile_warns_and_fails_only_in_strict_mode() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());

        let non_strict = evaluate_gate(&spec, false);
        assert!(non_strict.passed);
        assert_eq!(non_strict.summary.fail, 0);
        assert_eq!(non_strict.summary.warn, 2);

        let strict = evaluate_gate(&spec, true);
        assert!(!strict.passed);
        assert_eq!(strict.summary.warn, 2);
    }

    #[test]
    fn detects_forbidden_agent_flag_and_corrupt_ledger() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        init_profile(&spec, false).expect("init profile");

        let mut raw = fs::read_to_string(&spec.config_file).unwrap();
        raw.push_str("\n# --agent=custom\n");
        write_private_bytes(&spec.config_file, raw.as_bytes()).unwrap();

        let ledger_path = ledger_path_for(&spec);
        ensure_private_dir(ledger_path.parent().unwrap()).unwrap();
        write_private_bytes(&ledger_path, b"{not-valid-json").unwrap();

        let report = evaluate_gate(&spec, false);
        assert!(!report.passed);
        assert_eq!(report.summary.fail, 2);
        let cfg_check = report
            .checks
            .iter()
            .find(|c| c.id == "config_guardrails")
            .unwrap();
        assert_eq!(cfg_check.status, GateStatus::Fail);
        let ledger_check = report
            .checks
            .iter()
            .find(|c| c.id == "task_ledger_integrity")
            .unwrap();
        assert_eq!(ledger_check.status, GateStatus::Fail);
    }

    #[test]
    fn detects_cross_channel_profile_collision() {
        let tmp = tempdir().unwrap();
        let bad_spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus"));

        let report = evaluate_gate(&bad_spec, false);
        assert!(!report.passed);
        let iso = report
            .checks
            .iter()
            .find(|c| c.id == "channel_isolation")
            .unwrap();
        assert_eq!(iso.status, GateStatus::Fail);
    }
}
