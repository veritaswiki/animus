use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use animus_core::profile::{
    ensure_outside_repo, load_profile_or_default, verify_profile_permissions,
};
use animus_protocol::{Channel, ChannelSpec, ProfileConfig};
use anyhow::{bail, Result};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt};

const BINARY_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PROBE_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
struct DoctorCheck {
    name: String,
    status: CheckStatus,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct DoctorReport {
    channel: Channel,
    profile_dir: PathBuf,
    passed: usize,
    warned: usize,
    failed: usize,
    checks: Vec<DoctorCheck>,
}

pub async fn run(spec: &ChannelSpec, strict: bool, json: bool) -> Result<()> {
    let mut checks = Vec::new();

    match ensure_outside_repo(&spec.profile_dir, None) {
        Ok(()) => checks.push(DoctorCheck {
            name: "channel_isolation".to_string(),
            status: CheckStatus::Pass,
            detail: format!(
                "channel={} profile_dir={} port={} (isolated outside repo)",
                spec.channel,
                spec.profile_dir.display(),
                spec.http_port
            ),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "channel_isolation".to_string(),
            status: CheckStatus::Fail,
            detail: e.to_string(),
        }),
    }

    let loaded_config: Option<ProfileConfig> = if spec.config_file.exists() {
        let raw_text = tokio::fs::read_to_string(&spec.config_file)
            .await
            .unwrap_or_default();
        let has_agent_flag_literal =
            animus_protocol::security::contains_forbidden_agent_flag_in_text(&raw_text).is_some();
        match load_profile_or_default(spec) {
            Ok(loaded) => {
                checks.push(DoctorCheck {
                    name: "profile_config".to_string(),
                    status: CheckStatus::Pass,
                    detail: format!("valid config.toml at {}", spec.config_file.display()),
                });
                if !loaded.config.acp.forbid_custom_agent_flag || has_agent_flag_literal {
                    checks.push(DoctorCheck {
                        name: "forbid_custom_agent_flag".to_string(),
                        status: CheckStatus::Fail,
                        detail: "config violates forbidden `--agent` quota-trap guardrail"
                            .to_string(),
                    });
                } else {
                    checks.push(DoctorCheck {
                        name: "forbid_custom_agent_flag".to_string(),
                        status: CheckStatus::Pass,
                        detail: "forbid_custom_agent_flag=true and no `--agent` flag configured"
                            .to_string(),
                    });
                }
                Some(loaded.config)
            }
            Err(e) => {
                checks.push(DoctorCheck {
                    name: "profile_config".to_string(),
                    status: CheckStatus::Fail,
                    detail: e.to_string(),
                });
                checks.push(DoctorCheck {
                    name: "forbid_custom_agent_flag".to_string(),
                    status: if has_agent_flag_literal {
                        CheckStatus::Fail
                    } else {
                        CheckStatus::Warn
                    },
                    detail: if has_agent_flag_literal {
                        "raw config.toml contains forbidden `--agent` flag".to_string()
                    } else {
                        "could not verify config.toml due to parse/validation failure".to_string()
                    },
                });
                None
            }
        }
    } else {
        checks.push(DoctorCheck {
            name: "profile_config".to_string(),
            status: CheckStatus::Warn,
            detail: format!(
                "profile not initialized at {}; run `animus init-profile --channel {}`",
                spec.config_file.display(),
                spec.channel
            ),
        });
        checks.push(DoctorCheck {
            name: "forbid_custom_agent_flag".to_string(),
            status: CheckStatus::Pass,
            detail: "default config enforces forbid_custom_agent_flag=true".to_string(),
        });
        None
    };

    if spec.profile_dir.exists() {
        let audit = verify_profile_permissions(spec);
        let bad: Vec<String> = audit
            .iter()
            .filter(|a| a.exists && !a.ok)
            .map(|a| {
                format!(
                    "{} (got {:04o}, expected {:04o})",
                    a.path.display(),
                    a.actual_mode.unwrap_or(0),
                    a.expected_mode
                )
            })
            .collect();
        if bad.is_empty() {
            checks.push(DoctorCheck {
                name: "profile_permissions".to_string(),
                status: CheckStatus::Pass,
                detail: "all existing profile dirs/files satisfy 0700/0600 policy".to_string(),
            });
        } else {
            checks.push(DoctorCheck {
                name: "profile_permissions".to_string(),
                status: CheckStatus::Fail,
                detail: format!("permission mismatch: {}", bad.join(", ")),
            });
        }
    } else {
        checks.push(DoctorCheck {
            name: "profile_permissions".to_string(),
            status: CheckStatus::Warn,
            detail: "profile directory does not exist yet".to_string(),
        });
    }

    let agy_bin = loaded_config
        .as_ref()
        .map(|c| c.acp.binary.as_str())
        .unwrap_or("agy");
    checks.push(probe_binary("agy_binary", agy_bin, &["--version"], None).await);

    let home_mygo = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("go/bin/mygo"));
    checks.push(probe_binary("mygo_binary", "mygo", &["version"], home_mygo.as_deref()).await);

    let bind_addr = loaded_config
        .as_ref()
        .map(|c| c.daemon.bind_addr.as_str())
        .unwrap_or(&spec.http_bind_addr);
    checks.push(probe_daemon_health(spec, bind_addr).await);

    let passed = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Pass)
        .count();
    let warned = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Warn)
        .count();
    let failed = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Fail)
        .count();

    let report = DoctorReport {
        channel: spec.channel,
        profile_dir: spec.profile_dir.clone(),
        passed,
        warned,
        failed,
        checks,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Animus Doctor ({}) — {} pass, {} warn, {} fail",
            report.channel, report.passed, report.warned, report.failed
        );
        for c in &report.checks {
            let tag = match c.status {
                CheckStatus::Pass => "PASS",
                CheckStatus::Warn => "WARN",
                CheckStatus::Fail => "FAIL",
            };
            println!("  [{tag:4}] {:26} {}", c.name, c.detail);
        }
    }

    if report.failed > 0 || (strict && report.warned > 0) {
        bail!(
            "doctor reported {} failure(s) and {} warning(s)",
            report.failed,
            report.warned
        );
    }
    Ok(())
}

async fn probe_binary(
    check_name: &str,
    bin: &str,
    args: &[&str],
    fallback_path: Option<&Path>,
) -> DoctorCheck {
    probe_binary_with_limits(
        check_name,
        bin,
        args,
        fallback_path,
        BINARY_PROBE_TIMEOUT,
        MAX_PROBE_OUTPUT_BYTES,
    )
    .await
}

async fn probe_binary_with_limits(
    check_name: &str,
    bin: &str,
    args: &[&str],
    fallback_path: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> DoctorCheck {
    let Some(path) = find_executable(bin, fallback_path) else {
        return DoctorCheck {
            name: check_name.to_string(),
            status: CheckStatus::Warn,
            detail: format!("'{bin}' not found on PATH"),
        };
    };

    let mut child = match tokio::process::Command::new(&path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            return DoctorCheck {
                name: check_name.to_string(),
                status: CheckStatus::Warn,
                detail: format!("found {} but failed to execute: {e}", path.display()),
            };
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let probe_fut = async {
        let ((stdout_bytes, stdout_truncated), (stderr_bytes, stderr_truncated)) = tokio::join!(
            read_bounded_pipe(stdout, max_output_bytes),
            read_bounded_pipe(stderr, max_output_bytes),
        );
        if stdout_truncated || stderr_truncated {
            let _ = child.kill().await;
        } else {
            let _ = child.wait().await;
        }
        (
            stdout_bytes,
            stdout_truncated,
            stderr_bytes,
            stderr_truncated,
        )
    };

    match tokio::time::timeout(timeout, probe_fut).await {
        Ok((stdout_bytes, stdout_truncated, stderr_bytes, stderr_truncated)) => {
            let (raw_bytes, truncated) = if !stdout_bytes.is_empty() {
                (stdout_bytes, stdout_truncated)
            } else {
                (stderr_bytes, stderr_truncated)
            };
            let raw = String::from_utf8_lossy(&raw_bytes);
            let first_line = raw.lines().next().unwrap_or("installed").trim();
            let summary = if first_line.is_empty() {
                "installed"
            } else {
                first_line
            };
            let suffix = if truncated { " [output truncated]" } else { "" };
            DoctorCheck {
                name: check_name.to_string(),
                status: CheckStatus::Pass,
                detail: format!("{} ({summary}{suffix})", path.display()),
            }
        }
        Err(_) => DoctorCheck {
            name: check_name.to_string(),
            status: CheckStatus::Warn,
            detail: format!(
                "found {} but probe timed out after {}ms",
                path.display(),
                timeout.as_millis()
            ),
        },
    }
}

async fn read_bounded_pipe<R: AsyncRead + Unpin>(
    reader: Option<R>,
    max_bytes: usize,
) -> (Vec<u8>, bool) {
    let Some(stream) = reader else {
        return (Vec::new(), false);
    };
    let mut buf = Vec::new();
    let mut limited = stream.take((max_bytes.saturating_add(1)) as u64);
    let _ = limited.read_to_end(&mut buf).await;
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    (buf, truncated)
}

fn find_executable(bin: &str, fallback_path: Option<&Path>) -> Option<PathBuf> {
    let direct = Path::new(bin);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(fb) = fallback_path {
        if fb.is_file() {
            return Some(fb.to_path_buf());
        }
    }
    None
}

async fn probe_daemon_health(spec: &ChannelSpec, bind_addr: &str) -> DoctorCheck {
    let uds_exists = spec.uds_socket_path.exists();
    let health_url = format!("http://{bind_addr}/api/v1/health");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(500))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build();

    let http_ok = match client {
        Ok(c) => matches!(c.get(&health_url).send().await, Ok(resp) if resp.status().is_success()),
        Err(_) => false,
    };

    if http_ok {
        DoctorCheck {
            name: "daemon_health".to_string(),
            status: CheckStatus::Pass,
            detail: format!(
                "healthy at {health_url} (uds_present={uds_exists}, socket={})",
                spec.uds_socket_path.display()
            ),
        }
    } else {
        DoctorCheck {
            name: "daemon_health".to_string(),
            status: CheckStatus::Warn,
            detail: format!(
                "daemon offline at {health_url} (uds_present={uds_exists}, socket={})",
                spec.uds_socket_path.display()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_binary_times_out_on_hung_process() {
        let start = Instant::now();
        let check = probe_binary_with_limits(
            "hung_bin",
            "/bin/sh",
            &["-c", "sleep 5"],
            None,
            Duration::from_millis(150),
            1024,
        )
        .await;
        assert_eq!(check.status, CheckStatus::Warn);
        assert!(check.detail.contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_binary_bounds_noisy_output() {
        let check = probe_binary_with_limits(
            "noisy_bin",
            "/bin/sh",
            &[
                "-c",
                "dd if=/dev/zero bs=1024 count=256 2>/dev/null | tr '\\0' 'x'",
            ],
            None,
            Duration::from_secs(3),
            256,
        )
        .await;
        assert_eq!(check.status, CheckStatus::Pass);
        assert!(check.detail.contains("[output truncated]"));
        assert!(check.detail.len() < 512);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_binary_reports_first_line_for_normal_binary() {
        let check = probe_binary_with_limits(
            "normal_bin",
            "/bin/sh",
            &["-c", "printf 'v1.2.3\\nextra line\\n'"],
            None,
            Duration::from_secs(3),
            1024,
        )
        .await;
        assert_eq!(check.status, CheckStatus::Pass);
        assert!(check.detail.contains("v1.2.3"));
        assert!(!check.detail.contains("[output truncated]"));
    }
}
