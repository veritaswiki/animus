//! Zero-dependency local baseline [`LocalEnvFileSecretProvider`] supporting `env:`,
//! `file:` (strict `0600` + out-of-repo enforcement), and `vault://` with `Zeroizing<String>`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use async_trait::async_trait;

use crate::error::CoreError;
use crate::profile::ensure_outside_repo;
use crate::secret_proxy::secret_ref::*;
use crate::secret_proxy::spi::{
    LeaseOutcome, SecretLease, SecretProvider, SecretProviderCaps, MAX_LEASE_TTL_SECS,
};
use crate::secret_proxy::SecretStore;

/// Out-of-the-box zero-dependency [`SecretProvider`] reading `env:`, `file:` (`0600`), and `vault://`.
#[derive(Debug, Clone)]
pub struct LocalEnvFileSecretProvider {
    provider_id: String,
    vault_store: SecretStore,
    env_overrides: BTreeMap<String, String>,
    repo_root: Option<PathBuf>,
}

impl Default for LocalEnvFileSecretProvider {
    fn default() -> Self {
        Self::new(SecretStore::default(), None)
    }
}

impl LocalEnvFileSecretProvider {
    pub fn new(vault_store: SecretStore, repo_root: Option<PathBuf>) -> Self {
        Self {
            provider_id: "local-env-file".to_string(),
            vault_store,
            env_overrides: BTreeMap::new(),
            repo_root,
        }
    }

    /// Injects deterministic in-memory env entries (useful for isolated tests without mutating
    /// process-global `std::env`).
    pub fn with_env_overrides(mut self, overrides: BTreeMap<String, String>) -> Self {
        self.env_overrides = overrides;
        self
    }

    fn resolve_env(&self, var_name: &str) -> Result<String, CoreError> {
        if let Some(val) = self.env_overrides.get(var_name) {
            if !val.is_empty() {
                return Ok(val.clone());
            }
        }
        std::env::var(var_name)
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| CoreError::SecretNotFound(var_name.to_string()))
    }

    async fn resolve_file(
        &self,
        path: &Path,
        fragment: Option<&FileFragment>,
    ) -> Result<String, CoreError> {
        ensure_outside_repo(path, self.repo_root.as_deref())?;
        verify_file_mode_0600(path).await?;
        let raw = tokio::fs::read_to_string(path).await?;
        let extracted = match fragment {
            None => raw.trim().to_string(),
            Some(FileFragment::JsonKey(key)) => {
                let doc: serde_json::Value = serde_json::from_str(&raw)?;
                doc.get(key)
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .ok_or_else(|| CoreError::SecretNotFound(format!("json:{key}")))?
            }
            Some(FileFragment::EnvKey(key)) => parse_dotenv_key(&raw, key)
                .ok_or_else(|| CoreError::SecretNotFound(format!("env:{key}")))?,
        };
        if extracted.is_empty() {
            return Err(CoreError::SecretProviderError(
                "file: secret resolved to empty value".to_string(),
            ));
        }
        Ok(extracted)
    }
}

#[async_trait]
impl SecretProvider for LocalEnvFileSecretProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn supported_schemes(&self) -> &'static [&'static str] {
        &["env", "file", "vault"]
    }

    fn capabilities(&self) -> SecretProviderCaps {
        SecretProviderCaps {
            supports_blind_proxy: false,
            supports_jit_lease: true,
            supports_hitl: false,
        }
    }

    async fn health(&self) -> Result<bool, CoreError> {
        Ok(true)
    }

    async fn resolve_lease(
        &self,
        secret_ref: &str,
        _purpose: &str,
    ) -> Result<LeaseOutcome, CoreError> {
        let parsed = SecretRef::parse(secret_ref)?;
        let raw = match parsed {
            SecretRef::Env { var_name } => self.resolve_env(&var_name)?,
            SecretRef::File { path, fragment } => {
                self.resolve_file(&path, fragment.as_ref()).await?
            }
            SecretRef::Vault { key } => self
                .vault_store
                .resolve_name(&key)?
                .expose_for_boundary_signing()
                .to_string(),
            other => {
                return Err(CoreError::SecretProviderError(format!(
                    "local-env-file provider does not support scheme '{}'",
                    other.scheme()
                )));
            }
        };
        Ok(LeaseOutcome::Granted(SecretLease::new(
            raw,
            Some(MAX_LEASE_TTL_SECS),
            None,
        )))
    }
}

async fn verify_file_mode_0600(path: &Path) -> Result<(), CoreError> {
    let meta = tokio::fs::metadata(path).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(CoreError::PermissionViolation {
                path: path.display().to_string(),
                actual: mode,
                expected: 0o600,
            });
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    Ok(())
}

fn parse_dotenv_key(raw: &str, key: &str) -> Option<String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cleaned = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        let (k, v) = cleaned.split_once('=')?;
        if k.trim() == key {
            let unquoted = v.trim().trim_matches('"').trim_matches('\'').to_string();
            return Some(unquoted);
        }
    }
    None
}
