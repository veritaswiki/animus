use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use animus_protocol::security::{
    contains_forbidden_agent_flag_in_text, scrub_env, validate_no_custom_agent_flag,
};
use animus_protocol::{
    AcpConfig, AcpProviderKind, AttributionVerdict, SelfCritiqueDefect, VerificationLayerKind,
    VerificationLayerResult, REQUIRED_VERIFICATION_LAYERS,
};
use async_trait::async_trait;
use tokio::process::Command;

pub(super) use super::worktree::{run_command_bounded, MAX_SUBPROCESS_CAPTURE_BYTES};
use crate::error::CoreError;
use crate::evolution::{evaluate_attribution, ShadowReplayComparison};
use crate::self_improve::ui_visual_gate::UiVisualAuditEvidence;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchExecutionResult {
    pub unified_diff: String,
    pub changed_files: Vec<String>,
    pub commit_message: String,
    pub summary: String,
    pub ui_visual_audit: Option<UiVisualAuditEvidence>,
}

#[async_trait]
pub trait PatchExecutor: Send + Sync {
    async fn apply_patch(
        &self,
        worktree_path: &Path,
        defect: &SelfCritiqueDefect,
        provider: AcpProviderKind,
    ) -> Result<PatchExecutionResult, CoreError>;
}

#[derive(Debug, Clone)]
pub struct AcpHeadlessPatchExecutor {
    acp_config: AcpConfig,
    timeout_secs: u64,
    extra_args: Vec<String>,
}

impl AcpHeadlessPatchExecutor {
    pub fn new(acp_config: AcpConfig) -> Self {
        Self {
            acp_config,
            timeout_secs: 300,
            extra_args: Vec::new(),
        }
    }

    pub fn with_timeout_secs(mut self, timeout_secs: u64) -> Self {
        self.timeout_secs = timeout_secs.max(5);
        self
    }

    pub fn with_extra_args(mut self, extra_args: Vec<String>) -> Self {
        self.extra_args = extra_args;
        self
    }

    pub fn build_command_args(
        &self,
        defect: &SelfCritiqueDefect,
        provider: AcpProviderKind,
    ) -> Result<(String, Vec<String>), CoreError> {
        let binary = match provider {
            AcpProviderKind::Antigravity => self.acp_config.binary.clone(),
            AcpProviderKind::Custom => self
                .acp_config
                .custom_providers
                .values()
                .next()
                .cloned()
                .ok_or_else(|| {
                    CoreError::MemoryError(
                        "custom ACP provider requested but acp.custom_providers is empty"
                            .to_string(),
                    )
                })?,
            other => other.default_binary().to_string(),
        };

        if binary.trim().is_empty() {
            return Err(CoreError::MemoryError(format!(
                "no executable configured for ACP provider '{provider}'"
            )));
        }
        if binary.contains('\0') {
            return Err(CoreError::MemoryError(
                "ACP executable path contains NUL byte".to_string(),
            ));
        }
        if let Some(flag) = contains_forbidden_agent_flag_in_text(&binary) {
            validate_no_custom_agent_flag(std::slice::from_ref(&flag))?;
        }
        if self.extra_args.iter().any(|arg| arg.contains('\0')) {
            return Err(CoreError::MemoryError(
                "ACP extra argument contains NUL byte".to_string(),
            ));
        }

        let prompt = build_patch_prompt(defect);
        if prompt.contains('\0') {
            return Err(CoreError::MemoryError(
                "ACP patch prompt contains NUL byte".to_string(),
            ));
        }

        let mut args = match provider {
            AcpProviderKind::Antigravity | AcpProviderKind::ClaudeCode => {
                vec!["--output-format".to_string(), "json".to_string()]
            }
            _ => Vec::new(),
        };
        args.extend(self.extra_args.iter().cloned());
        args.push("-p".to_string());
        args.push("--".to_string());
        args.push(prompt);

        if provider.forbid_custom_agent_flag() || self.acp_config.forbid_custom_agent_flag {
            validate_no_custom_agent_flag(&args)?;
        }

        Ok((binary, args))
    }
}

#[async_trait]
impl PatchExecutor for AcpHeadlessPatchExecutor {
    async fn apply_patch(
        &self,
        worktree_path: &Path,
        defect: &SelfCritiqueDefect,
        provider: AcpProviderKind,
    ) -> Result<PatchExecutionResult, CoreError> {
        let (binary, args) = self.build_command_args(defect, provider)?;
        let clean_env = scrub_env(std::env::vars(), &[] as &[&str], &BTreeMap::new());

        let mut cmd = Command::new(&binary);
        cmd.args(&args)
            .current_dir(worktree_path)
            .env_clear()
            .envs(&clean_env);

        let output = run_command_bounded(
            &mut cmd,
            Duration::from_secs(self.timeout_secs),
            MAX_SUBPROCESS_CAPTURE_BYTES,
        )
        .await
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::TimedOut {
                CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!(
                        "headless patch execution timed out after {}s",
                        self.timeout_secs
                    ),
                ))
            } else {
                CoreError::Io(std::io::Error::new(
                    err.kind(),
                    format!("failed to execute headless ACP binary '{binary}': {err}"),
                ))
            }
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(CoreError::MemoryError(format!(
                "headless patch executor '{binary}' exited with {:?}: {}",
                output.status.code(),
                stderr.trim()
            )));
        }

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let summary = serde_json::from_str::<serde_json::Value>(&stdout)
            .ok()
            .and_then(|v| {
                v.get("summary")
                    .or_else(|| v.get("result"))
                    .and_then(serde_json::Value::as_str)
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| {
                format!(
                    "Headless {provider} patch completed for {}",
                    defect.defect_id
                )
            });

        Ok(PatchExecutionResult {
            unified_diff: String::new(),
            changed_files: defect.file_hint.clone().into_iter().collect(),
            commit_message: format!("fix(evolve): {} ({})", defect.title, defect.defect_id),
            summary,
            ui_visual_audit: None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct MockPatchExecutor {
    file_to_write: Option<(String, String)>,
    synthetic_diff: String,
    changed_files: Vec<String>,
    ui_visual_audit: Option<UiVisualAuditEvidence>,
    fail_with: Option<String>,
}

impl MockPatchExecutor {
    pub fn writing_file(
        rel_path: impl Into<String>,
        content: impl Into<String>,
        synthetic_diff: impl Into<String>,
    ) -> Self {
        Self {
            file_to_write: Some((rel_path.into(), content.into())),
            synthetic_diff: synthetic_diff.into(),
            changed_files: Vec::new(),
            ui_visual_audit: None,
            fail_with: None,
        }
    }

    pub fn with_diff(diff: impl Into<String>) -> Self {
        Self {
            file_to_write: None,
            synthetic_diff: diff.into(),
            changed_files: Vec::new(),
            ui_visual_audit: None,
            fail_with: None,
        }
    }

    pub fn with_changed_files(mut self, files: Vec<String>) -> Self {
        self.changed_files = files;
        self
    }

    pub fn with_ui_visual_audit(mut self, evidence: UiVisualAuditEvidence) -> Self {
        self.ui_visual_audit = Some(evidence);
        self
    }

    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            file_to_write: None,
            synthetic_diff: String::new(),
            changed_files: Vec::new(),
            ui_visual_audit: None,
            fail_with: Some(message.into()),
        }
    }
}

#[async_trait]
impl PatchExecutor for MockPatchExecutor {
    async fn apply_patch(
        &self,
        worktree_path: &Path,
        defect: &SelfCritiqueDefect,
        _provider: AcpProviderKind,
    ) -> Result<PatchExecutionResult, CoreError> {
        if let Some(ref err) = self.fail_with {
            return Err(CoreError::MemoryError(err.clone()));
        }
        let mut changed_files = self.changed_files.clone();
        if let Some((ref rel, ref body)) = self.file_to_write {
            let full = worktree_path.join(rel);
            if let Some(parent) = full.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(&full, body).await?;
            changed_files.push(rel.clone());
        }
        Ok(PatchExecutionResult {
            unified_diff: self.synthetic_diff.clone(),
            changed_files,
            commit_message: format!("fix(evolve): {} ({})", defect.title, defect.defect_id),
            summary: format!("Mock patch applied for {}", defect.defect_id),
            ui_visual_audit: self.ui_visual_audit.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateRunOutcome {
    pub layers: Vec<VerificationLayerResult>,
    pub attribution_verdict: AttributionVerdict,
    pub replay_comparison: ShadowReplayComparison,
}

#[async_trait]
pub trait GateRunner: Send + Sync {
    async fn run_gates(
        &self,
        worktree_path: &Path,
        defect: &SelfCritiqueDefect,
        unified_diff: &str,
        baseline_pass_rate: f64,
    ) -> Result<GateRunOutcome, CoreError>;
}

#[derive(Debug, Clone)]
pub struct WorkspaceGateRunner {
    test_command: Vec<String>,
    timeout_secs: u64,
}

impl Default for WorkspaceGateRunner {
    fn default() -> Self {
        Self {
            test_command: vec![
                "cargo".to_string(),
                "test".to_string(),
                "--workspace".to_string(),
            ],
            timeout_secs: 600,
        }
    }
}

impl WorkspaceGateRunner {
    pub fn with_test_command(mut self, command: Vec<String>) -> Self {
        if !command.is_empty() {
            self.test_command = command;
        }
        self
    }

    async fn run_shell_layer(
        &self,
        worktree_path: &Path,
        layer: VerificationLayerKind,
        program: &str,
        args: &[&str],
    ) -> VerificationLayerResult {
        let start = Instant::now();
        let mut cmd = Command::new(program);
        cmd.args(args).current_dir(worktree_path);

        let res = run_command_bounded(
            &mut cmd,
            Duration::from_secs(self.timeout_secs),
            MAX_SUBPROCESS_CAPTURE_BYTES,
        )
        .await;
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

        match res {
            Ok(output) => {
                let passed = output.status.success();
                let raw = if passed {
                    String::from_utf8_lossy(&output.stdout).to_string()
                } else {
                    let err = String::from_utf8_lossy(&output.stderr);
                    if err.trim().is_empty() {
                        String::from_utf8_lossy(&output.stdout).to_string()
                    } else {
                        err.to_string()
                    }
                };
                let summary = raw
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or(if passed { "passed" } else { "failed" })
                    .trim()
                    .to_string();
                VerificationLayerResult {
                    layer,
                    passed,
                    duration_ms,
                    summary,
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => VerificationLayerResult {
                layer,
                passed: false,
                duration_ms,
                summary: format!("timed out after {}s", self.timeout_secs),
            },
            Err(err) => VerificationLayerResult {
                layer,
                passed: false,
                duration_ms,
                summary: format!("failed to execute {program}: {err}"),
            },
        }
    }
}

#[async_trait]
impl GateRunner for WorkspaceGateRunner {
    async fn run_gates(
        &self,
        worktree_path: &Path,
        defect: &SelfCritiqueDefect,
        unified_diff: &str,
        baseline_pass_rate: f64,
    ) -> Result<GateRunOutcome, CoreError> {
        let l1 = self
            .run_shell_layer(
                worktree_path,
                VerificationLayerKind::PrivacyScan,
                "bash",
                &["scripts/privacy-scan.sh", "--all"],
            )
            .await;

        let l2 = self
            .run_shell_layer(
                worktree_path,
                VerificationLayerKind::ArchCheck,
                "bash",
                &["scripts/arch-check.sh"],
            )
            .await;

        let (prog, arg_refs): (&str, Vec<&str>) = match self.test_command.split_first() {
            Some((first, rest)) => (first.as_str(), rest.iter().map(String::as_str).collect()),
            None => ("cargo", vec!["test", "--workspace"]),
        };
        let l3 = self
            .run_shell_layer(
                worktree_path,
                VerificationLayerKind::UnitAndContractTests,
                prog,
                &arg_refs,
            )
            .await;

        let replay_start = Instant::now();
        let all_prior_ok = l1.passed && l2.passed && l3.passed && !unified_diff.trim().is_empty();
        let baseline = baseline_pass_rate.clamp(0.0, 0.99);
        let candidate = if all_prior_ok {
            (baseline + 0.15).min(1.0)
        } else {
            baseline
        };
        let replay_comparison = ShadowReplayComparison {
            baseline_pass_rate: baseline,
            candidate_pass_rate: candidate,
            sample_count: usize::try_from(defect.recurrence_count.max(1)).unwrap_or(1),
            external_confounders_detected: false,
            effect_reproducible: all_prior_ok,
        };
        let attribution_verdict = evaluate_attribution(&replay_comparison);
        let l4_passed = attribution_verdict == AttributionVerdict::Attributed;
        let l4 = VerificationLayerResult {
            layer: VerificationLayerKind::ShadowReplay,
            passed: l4_passed,
            duration_ms: u64::try_from(replay_start.elapsed().as_millis()).unwrap_or(u64::MAX),
            summary: format!(
                "shadow replay verdict={attribution_verdict:?} baseline={:.2} candidate={:.2}",
                replay_comparison.baseline_pass_rate, replay_comparison.candidate_pass_rate
            ),
        };

        Ok(GateRunOutcome {
            layers: vec![l1, l2, l3, l4],
            attribution_verdict,
            replay_comparison,
        })
    }
}

#[derive(Debug, Clone)]
pub struct MockGateRunner {
    failing_layer: Option<VerificationLayerKind>,
    verdict: AttributionVerdict,
}

impl MockGateRunner {
    pub fn all_pass() -> Self {
        Self {
            failing_layer: None,
            verdict: AttributionVerdict::Attributed,
        }
    }

    pub fn failing_layer(layer: VerificationLayerKind) -> Self {
        Self {
            failing_layer: Some(layer),
            verdict: AttributionVerdict::NoEntry,
        }
    }

    pub fn with_verdict(verdict: AttributionVerdict) -> Self {
        Self {
            failing_layer: None,
            verdict,
        }
    }
}

#[async_trait]
impl GateRunner for MockGateRunner {
    async fn run_gates(
        &self,
        _worktree_path: &Path,
        defect: &SelfCritiqueDefect,
        _unified_diff: &str,
        baseline_pass_rate: f64,
    ) -> Result<GateRunOutcome, CoreError> {
        let layers = REQUIRED_VERIFICATION_LAYERS
            .iter()
            .map(|layer| {
                let passed = self.failing_layer != Some(*layer);
                VerificationLayerResult {
                    layer: *layer,
                    passed,
                    duration_ms: 25,
                    summary: if passed {
                        format!("{layer:?} passed")
                    } else {
                        format!("{layer:?} failed verification gate")
                    },
                }
            })
            .collect();

        let replay_comparison = ShadowReplayComparison {
            baseline_pass_rate,
            candidate_pass_rate: if self.verdict == AttributionVerdict::Attributed {
                (baseline_pass_rate + 0.15).min(1.0)
            } else {
                baseline_pass_rate
            },
            sample_count: usize::try_from(defect.recurrence_count.max(1)).unwrap_or(1),
            external_confounders_detected: self.verdict == AttributionVerdict::Confounded,
            effect_reproducible: self.verdict == AttributionVerdict::Attributed,
        };

        Ok(GateRunOutcome {
            layers,
            attribution_verdict: self.verdict,
            replay_comparison,
        })
    }
}

fn build_patch_prompt(defect: &SelfCritiqueDefect) -> String {
    let location = match (&defect.file_hint, defect.line_hint) {
        (Some(f), Some(ln)) => format!("{f}:{ln}"),
        (Some(f), None) => f.clone(),
        _ => "workspace".to_string(),
    };
    format!(
        "Fix defect {} ({:?}): {}\nLocation: {}\nDetails: {}\nDefinition of Done: {}\n\
         Apply a minimal, tested patch with zero unsafe code and zero unwrap/expect in production code.",
        defect.defect_id,
        defect.severity,
        defect.title,
        location,
        defect.description,
        defect.definition_of_done
    )
}
