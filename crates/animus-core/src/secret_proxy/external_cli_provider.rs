use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::secret_proxy::secret_ref::*;
use crate::secret_proxy::spi::{
    LeaseOutcome, SecretLease, SecretProvider, SecretProviderCaps, MAX_LEASE_TTL_SECS,
};
use crate::secret_proxy::store::apply_scrubbed_tokio_env;

pub(super) const MAX_CLI_SECRET_BYTES: usize = 64 * 1024;
const MAX_CLI_STDERR_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalCliBackend {
    OnePassword,
    Bitwarden,
}

#[derive(Debug, Clone)]
pub struct ExternalCliSecretProvider {
    provider_id: String,
    backend: ExternalCliBackend,
    executable: PathBuf,
    timeout: Duration,
}

enum BoundedReadError {
    Exceeded(usize),
    Io(std::io::Error),
}

async fn read_bounded<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, BoundedReadError> {
    let mut buf = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0u8; 4096]);
    loop {
        let n = reader
            .read(chunk.as_mut_slice())
            .await
            .map_err(BoundedReadError::Io)?;
        if n == 0 {
            break;
        }
        if buf.len().saturating_add(n) > max_bytes {
            return Err(BoundedReadError::Exceeded(max_bytes));
        }
        if let Some(slice) = chunk.get(..n) {
            buf.extend_from_slice(slice);
        }
    }
    Ok(buf)
}

fn has_control_or_nul(value: &str) -> bool {
    value.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\0')
}

fn validate_one_password_segment(value: &str, label: &str) -> Result<(), CoreError> {
    if value.is_empty() || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(CoreError::SecretProviderError(format!(
            "invalid 1Password {label}: must be non-empty without control characters or whitespace"
        )));
    }
    Ok(())
}

impl ExternalCliSecretProvider {
    pub fn one_password(timeout: Duration) -> Self {
        Self {
            provider_id: "onepassword-cli".to_string(),
            backend: ExternalCliBackend::OnePassword,
            executable: PathBuf::from("op"),
            timeout,
        }
    }

    pub fn bitwarden(timeout: Duration) -> Self {
        Self {
            provider_id: "bitwarden-cli".to_string(),
            backend: ExternalCliBackend::Bitwarden,
            executable: PathBuf::from("bw"),
            timeout,
        }
    }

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

    pub(super) fn build_allowlisted_argv(
        &self,
        parsed: &SecretRef,
    ) -> Result<Vec<String>, CoreError> {
        match (self.backend, parsed) {
            (ExternalCliBackend::OnePassword, SecretRef::OnePassword { vault, item, field }) => {
                validate_one_password_segment(vault, "vault")?;
                validate_one_password_segment(item, "item")?;
                validate_one_password_segment(field, "field")?;
                Ok(vec![
                    "read".to_string(),
                    "--no-newline".to_string(),
                    format!("op://{vault}/{item}/{field}"),
                ])
            }
            (ExternalCliBackend::Bitwarden, SecretRef::Bitwarden { item, field }) => {
                if item.is_empty() || item.starts_with('-') || has_control_or_nul(item) {
                    return Err(CoreError::SecretProviderError(
                        "invalid Bitwarden item: must not be empty, start with '-', or contain control characters"
                            .to_string(),
                    ));
                }
                let sub = match field.as_str() {
                    "password" => "password",
                    "username" => "username",
                    "notes" => "notes",
                    _ => "item",
                };
                Ok(vec![
                    "get".to_string(),
                    sub.to_string(),
                    "--".to_string(),
                    item.clone(),
                ])
            }
            _ => Err(CoreError::SecretProviderError(format!(
                "provider '{}' does not support scheme '{}'",
                self.provider_id,
                parsed.scheme()
            ))),
        }
    }

    async fn run_allowlisted(&self, argv: &[String]) -> Result<Zeroizing<String>, CoreError> {
        let mut cmd = Command::new(&self.executable);
        cmd.args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_scrubbed_tokio_env(&mut cmd, &["OP_SERVICE_ACCOUNT_TOKEN", "BW_SESSION"]);

        let mut child = cmd.spawn().map_err(|e| {
            CoreError::SecretProviderError(format!(
                "failed to spawn allowlisted CLI '{}': {e}",
                self.executable.display()
            ))
        })?;

        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            return Err(CoreError::SecretProviderError(
                "external CLI stdout pipe unavailable".to_string(),
            ));
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill().await;
            return Err(CoreError::SecretProviderError(
                "external CLI stderr pipe unavailable".to_string(),
            ));
        };

        let run_result = tokio::time::timeout(self.timeout, async {
            let stdout_fut = read_bounded(stdout, MAX_CLI_SECRET_BYTES);
            let stderr_fut = read_bounded(stderr, MAX_CLI_STDERR_BYTES);
            let wait_fut = async { child.wait().await.map_err(BoundedReadError::Io) };
            tokio::try_join!(stdout_fut, stderr_fut, wait_fut)
        })
        .await;

        let (stdout_bytes, _stderr_bytes, status) = match run_result {
            Ok(Ok(res)) => res,
            Ok(Err(BoundedReadError::Exceeded(cap))) => {
                let _ = child.kill().await;
                return Err(CoreError::SecretProviderError(format!(
                    "external CLI '{}' output exceeded {cap} byte cap",
                    self.provider_id
                )));
            }
            Ok(Err(BoundedReadError::Io(e))) => {
                let _ = child.kill().await;
                return Err(CoreError::SecretProviderError(format!(
                    "external CLI wait failed: {e}"
                )));
            }
            Err(_) => {
                let _ = child.kill().await;
                return Err(CoreError::SecretProviderError(format!(
                    "external CLI '{}' timed out after {}ms",
                    self.provider_id,
                    self.timeout.as_millis()
                )));
            }
        };

        if !status.success() {
            return Err(CoreError::SecretProviderError(format!(
                "external CLI '{}' exited with status {}",
                self.provider_id, status
            )));
        }

        let raw = Zeroizing::new(
            std::str::from_utf8(stdout_bytes.as_slice())
                .map_err(|_| {
                    CoreError::SecretProviderError(
                        "external CLI returned non-UTF-8 secret".to_string(),
                    )
                })?
                .to_string(),
        );
        let trimmed = Zeroizing::new(raw.trim_end_matches(['\r', '\n']).to_string());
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
        let Ok(mut child) = cmd.spawn() else {
            return Ok(false);
        };
        match tokio::time::timeout(self.timeout, child.wait()).await {
            Ok(Ok(status)) => Ok(status.success()),
            _ => {
                let _ = child.kill().await;
                Ok(false)
            }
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
            raw.as_str().to_string(),
            Some(MAX_LEASE_TTL_SECS),
            None,
        )))
    }
}
