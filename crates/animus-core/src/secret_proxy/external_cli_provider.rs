//! Hot-swappable third-party CLI [`ExternalCliSecretProvider`] for `op://` (1Password CLI)
//! and `bw://` (Bitwarden CLI) with strict argv allowlist, scrubbed env, and hard timeout.
//!
//! Never invokes a shell (`sh -c`); never persists returned secrets to disk.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use tokio::process::Command;

use crate::error::CoreError;
use crate::secret_proxy::secret_ref::*;
use crate::secret_proxy::spi::{
    LeaseOutcome, SecretLease, SecretProvider, SecretProviderCaps, MAX_LEASE_TTL_SECS,
};
use crate::secret_proxy::store::apply_scrubbed_tokio_env;

/// Supported external CLI secret backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalCliBackend {
    OnePassword,
    Bitwarden,
}

/// Hot-swappable [`SecretProvider`] delegating `op://` / `bw://` to allowlisted CLI binaries.
#[derive(Debug, Clone)]
pub struct ExternalCliSecretProvider {
    provider_id: String,
    backend: ExternalCliBackend,
    executable: PathBuf,
    timeout: Duration,
}

impl ExternalCliSecretProvider {
    /// Creates an allowlisted 1Password (`op://`) CLI provider (`op read --no-newline <uri>`).
    pub fn one_password(timeout: Duration) -> Self {
        Self {
            provider_id: "onepassword-cli".to_string(),
            backend: ExternalCliBackend::OnePassword,
            executable: PathBuf::from("op"),
            timeout,
        }
    }

    /// Creates an allowlisted Bitwarden (`bw://`) CLI provider (`bw get password|username|item <item>`).
    pub fn bitwarden(timeout: Duration) -> Self {
        Self {
            provider_id: "bitwarden-cli".to_string(),
            backend: ExternalCliBackend::Bitwarden,
            executable: PathBuf::from("bw"),
            timeout,
        }
    }

    /// Overrides the executable path (e.g. absolute path to `/usr/local/bin/op` or test stub).
    /// Rejects shell interpreters (`sh`, `bash`, `zsh`, `cmd`, `powershell`) fail-closed.
    pub fn with_executable(mut self, path: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let p = path.into();
        let file_name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(
            file_name.as_str(),
            "" | "sh"
                | "bash"
                | "zsh"
                | "dash"
                | "fish"
                | "cmd"
                | "cmd.exe"
                | "powershell"
                | "pwsh"
        ) {
            return Err(CoreError::SecretProviderError(
                "external CLI secret provider forbids shell executables".to_string(),
            ));
        }
        self.executable = p;
        Ok(self)
    }

    fn build_allowlisted_argv(&self, parsed: &SecretRef) -> Result<Vec<String>, CoreError> {
        match (self.backend, parsed) {
            (ExternalCliBackend::OnePassword, SecretRef::OnePassword { vault, item, field }) => {
                Ok(vec![
                    "read".to_string(),
                    "--no-newline".to_string(),
                    format!("op://{vault}/{item}/{field}"),
                ])
            }
            (ExternalCliBackend::Bitwarden, SecretRef::Bitwarden { item, field }) => {
                let sub = match field.as_str() {
                    "password" => "password",
                    "username" => "username",
                    "notes" => "notes",
                    _ => "item",
                };
                Ok(vec!["get".to_string(), sub.to_string(), item.clone()])
            }
            _ => Err(CoreError::SecretProviderError(format!(
                "provider '{}' does not support scheme '{}'",
                self.provider_id,
                parsed.scheme()
            ))),
        }
    }

    async fn run_allowlisted(&self, argv: &[String]) -> Result<String, CoreError> {
        let mut cmd = Command::new(&self.executable);
        cmd.args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_scrubbed_tokio_env(&mut cmd, &["OP_SERVICE_ACCOUNT_TOKEN", "BW_SESSION"]);

        let child = cmd.spawn().map_err(|e| {
            CoreError::SecretProviderError(format!(
                "failed to spawn allowlisted CLI '{}': {e}",
                self.executable.display()
            ))
        })?;

        let output = tokio::time::timeout(self.timeout, child.wait_with_output())
            .await
            .map_err(|_| {
                CoreError::SecretProviderError(format!(
                    "external CLI '{}' timed out after {}ms",
                    self.provider_id,
                    self.timeout.as_millis()
                ))
            })?
            .map_err(|e| {
                CoreError::SecretProviderError(format!("external CLI wait failed: {e}"))
            })?;

        if !output.status.success() {
            return Err(CoreError::SecretProviderError(format!(
                "external CLI '{}' exited with status {}",
                self.provider_id, output.status
            )));
        }

        let raw = String::from_utf8(output.stdout).map_err(|_| {
            CoreError::SecretProviderError("external CLI returned non-UTF-8 secret".to_string())
        })?;
        let trimmed = raw.trim_end_matches(&['\r', '\n'][..]).to_string();
        if trimmed.is_empty() {
            return Err(CoreError::SecretProviderError(
                "external CLI returned empty secret".to_string(),
            ));
        }
        Ok(trimmed)
    }
}

#[async_trait]
impl SecretProvider for ExternalCliSecretProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn supported_schemes(&self) -> &'static [&'static str] {
        match self.backend {
            ExternalCliBackend::OnePassword => &["op"],
            ExternalCliBackend::Bitwarden => &["bw"],
        }
    }

    fn capabilities(&self) -> SecretProviderCaps {
        SecretProviderCaps {
            supports_blind_proxy: false,
            supports_jit_lease: true,
            supports_hitl: false,
        }
    }

    async fn health(&self) -> Result<bool, CoreError> {
        let mut cmd = Command::new(&self.executable);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        apply_scrubbed_tokio_env(&mut cmd, &[]);
        let Ok(child) = cmd.spawn() else {
            return Ok(false);
        };
        match tokio::time::timeout(self.timeout, child.wait_with_output()).await {
            Ok(Ok(out)) => Ok(out.status.success()),
            _ => Ok(false),
        }
    }

    async fn resolve_lease(
        &self,
        secret_ref: &str,
        _purpose: &str,
    ) -> Result<LeaseOutcome, CoreError> {
        let parsed = SecretRef::parse(secret_ref)?;
        let argv = self.build_allowlisted_argv(&parsed)?;
        let raw = self.run_allowlisted(&argv).await?;
        Ok(LeaseOutcome::Granted(SecretLease::new(
            raw,
            Some(MAX_LEASE_TTL_SECS),
            None,
        )))
    }
}
