use std::path::Path;
use std::sync::Mutex; // ASYNC-SYNC-OK: brief in-memory lock in MockPrPublisher only, never held across await
use std::time::Duration;

use animus_protocol::SelfPrRun;
use async_trait::async_trait;
use tokio::process::Command;

use super::executors::{run_command_bounded, MAX_SUBPROCESS_CAPTURE_BYTES};
use super::worktree::validate_git_ref_name;
use crate::error::CoreError;
use crate::self_improve::ui_visual_gate::{format_ui_visual_audit_section, UiVisualAuditEvidence};

const PR_CMD_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedPr {
    pub pr_url: String,
    pub pr_number: u64,
    pub evidence_card: String,
}

#[async_trait]
pub trait PrPublisher: Send + Sync {
    async fn open_pr(
        &self,
        worktree_path: &Path,
        run: &SelfPrRun,
        evidence_card: &str,
    ) -> Result<PublishedPr, CoreError>;
}

pub fn format_pr_evidence_card(run: &SelfPrRun) -> String {
    format_pr_evidence_card_with_visual_audit(run, None)
}

pub fn format_pr_evidence_card_with_visual_audit(
    run: &SelfPrRun,
    visual_audit: Option<&UiVisualAuditEvidence>,
) -> String {
    let diff_sha = run.diff_sha256.as_deref().unwrap_or("unavailable");
    let kill_date = run.kill_date.as_deref().unwrap_or("unset");
    let revert_after = run
        .revert_rate_after
        .map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| "pending post-reload watchdog".to_string());
    let challenge = run.approval_challenge_id.as_deref().unwrap_or("none");

    let mut out = format!(
        "## Animus Autonomous Self-PR Evidence Card\n\n\
         - **Run ID**: `{}`\n\
         - **Defect**: `{}` ({:?}, {:?})\n\
         - **Title**: {}\n\
         - **Definition of Done**: {}\n\
         - **diffSha256**: `{diff_sha}`\n\
         - **Kill Date**: `{kill_date}`\n\
         - **Revert Rate**: before `{:.1}%` -> after `{revert_after}`\n\
         - **Attribution Verdict**: `{:?}`\n\
         - **Approval Challenge ID**: `{challenge}`\n\n\
         ### 4-Layer Verification Gates\n\
         | Layer | Result | Duration (ms) | Summary |\n\
         |---|---|---:|---|\n",
        run.run_id,
        run.defect.defect_id,
        run.defect.severity,
        run.defect.source,
        run.defect.title,
        run.defect.definition_of_done,
        run.revert_rate_before * 100.0,
        run.attribution_verdict
    );

    for layer in &run.verification_layers {
        let status = if layer.passed { "PASS" } else { "FAIL" };
        out.push_str(&format!(
            "| `{:?}` | {status} | {} | {} |\n",
            layer.layer,
            layer.duration_ms,
            layer.summary.replace('|', "/").replace('\n', " ")
        ));
    }
    if let Some(ev) = visual_audit {
        out.push_str(&format_ui_visual_audit_section(ev));
    }
    out
}

pub(super) fn parse_published_pr_url(stdout: &str) -> Result<(String, u64), CoreError> {
    for raw_line in stdout.lines().rev() {
        let line = raw_line.trim();
        let rest = match line
            .strip_prefix("https://")
            .or_else(|| line.strip_prefix("http://"))
        {
            Some(rest) if !line.chars().any(char::is_whitespace) => rest,
            _ => continue,
        };
        let trimmed = rest.trim_end_matches('/');
        let Some((prefix, last_seg)) = trimmed.rsplit_once('/') else {
            continue;
        };
        if prefix.is_empty() || prefix.starts_with('/') {
            continue;
        }
        if let Ok(pr_number) = last_seg.parse::<u64>() {
            if pr_number > 0 {
                return Ok((line.trim_end_matches('/').to_string(), pr_number));
            }
        }
    }
    Err(CoreError::MemoryError(
        "gh pr create did not return a valid PR URL with a positive PR number".to_string(),
    ))
}

#[derive(Debug, Default, Clone)]
pub struct GhPrPublisher {
    base_branch: String,
}

impl GhPrPublisher {
    pub fn new(base_branch: impl Into<String>) -> Self {
        Self {
            base_branch: base_branch.into(),
        }
    }
}

#[async_trait]
impl PrPublisher for GhPrPublisher {
    async fn open_pr(
        &self,
        worktree_path: &Path,
        run: &SelfPrRun,
        evidence_card: &str,
    ) -> Result<PublishedPr, CoreError> {
        if run.dry_run || !run.all_gates_passed() {
            return Err(CoreError::ProposalBlocked {
                proposal_id: run.run_id.clone(),
                reason: "cannot open PR during dry-run or before all 4 verification gates pass"
                    .to_string(),
            });
        }
        let branch = run
            .worktree_branch
            .as_deref()
            .ok_or_else(|| CoreError::ProposalBlocked {
                proposal_id: run.run_id.clone(),
                reason: "missing worktree branch for PR publication".to_string(),
            })?;
        validate_git_ref_name(branch, "worktree branch")?;

        let base = if self.base_branch.trim().is_empty() {
            "main"
        } else {
            self.base_branch.as_str()
        };
        validate_git_ref_name(base, "base branch")?;

        let mut push_cmd = Command::new("git");
        push_cmd
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "protocol.ext.allow=never",
                "push",
                "-u",
                "origin",
                "--",
                branch,
            ])
            .current_dir(worktree_path);

        let push = run_command_bounded(&mut push_cmd, PR_CMD_TIMEOUT, MAX_SUBPROCESS_CAPTURE_BYTES)
            .await
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::TimedOut {
                    CoreError::MemoryError(format!(
                        "git push timed out after 60s for branch '{branch}'"
                    ))
                } else {
                    CoreError::Io(err)
                }
            })?;
        if !push.status.success() {
            return Err(CoreError::MemoryError(format!(
                "git push failed: {}",
                String::from_utf8_lossy(&push.stderr).trim()
            )));
        }

        let title = format!(
            "fix(evolve): {} [{}]",
            run.defect.title, run.defect.defect_id
        );
        let mut pr_cmd = Command::new("gh");
        pr_cmd
            .args([
                "pr",
                "create",
                "--base",
                base,
                "--head",
                branch,
                "--title",
                &title,
                "--body",
                evidence_card,
            ])
            .current_dir(worktree_path);

        let pr_out = run_command_bounded(&mut pr_cmd, PR_CMD_TIMEOUT, MAX_SUBPROCESS_CAPTURE_BYTES)
            .await
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::TimedOut {
                    CoreError::MemoryError(format!(
                        "gh pr create timed out after 60s for branch '{branch}'"
                    ))
                } else {
                    CoreError::Io(err)
                }
            })?;

        if !pr_out.status.success() {
            return Err(CoreError::MemoryError(format!(
                "gh pr create failed: {}",
                String::from_utf8_lossy(&pr_out.stderr).trim()
            )));
        }

        let stdout = String::from_utf8_lossy(&pr_out.stdout);
        let (pr_url, pr_number) = parse_published_pr_url(&stdout)?;

        Ok(PublishedPr {
            pr_url,
            pr_number,
            evidence_card: evidence_card.to_string(),
        })
    }
}

#[derive(Debug, Default)]
pub struct MockPrPublisher {
    opened: Mutex<Vec<PublishedPr>>,
}

impl MockPrPublisher {
    pub fn opened_prs(&self) -> Vec<PublishedPr> {
        self.opened
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

#[async_trait]
impl PrPublisher for MockPrPublisher {
    async fn open_pr(
        &self,
        _worktree_path: &Path,
        run: &SelfPrRun,
        evidence_card: &str,
    ) -> Result<PublishedPr, CoreError> {
        if run.dry_run || !run.all_gates_passed() {
            return Err(CoreError::ProposalBlocked {
                proposal_id: run.run_id.clone(),
                reason: "mock publisher refused PR: dry_run or incomplete gates".to_string(),
            });
        }
        let mut guard = self
            .opened
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let pr_number = (guard.len() as u64).saturating_add(100);
        let pr = PublishedPr {
            pr_url: format!("https://git.example.com/animus/animus/pull/{pr_number}"),
            pr_number,
            evidence_card: evidence_card.to_string(),
        };
        guard.push(pr.clone());
        Ok(pr)
    }
}
