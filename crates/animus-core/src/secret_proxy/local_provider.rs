use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use tokio::io::AsyncReadExt;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::profile::ensure_outside_repo;
use crate::secret_proxy::secret_ref::*;
use crate::secret_proxy::spi::{
    LeaseOutcome, SecretLease, SecretProvider, SecretProviderCaps, MAX_LEASE_TTL_SECS,
};
use crate::secret_proxy::SecretStore;

pub(super) const MAX_SECRET_FILE_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct LocalEnvFileSecretProvider {
    provider_id: String,
    vault_store: SecretStore,
    env_overrides: BTreeMap<String, Zeroizing<String>>,
    repo_root: Option<PathBuf>,
}

impl fmt::Debug for LocalEnvFileSecretProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let override_keys: Vec<&str> = self.env_overrides.keys().map(String::as_str).collect();
        f.debug_struct("LocalEnvFileSecretProvider")
            .field("provider_id", &self.provider_id)
            .field("vault_store", &self.vault_store)
            .field("env_override_keys", &override_keys)
            .field("repo_root", &self.repo_root)
            .finish()
    }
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

    pub fn with_env_overrides(mut self, overrides: BTreeMap<String, String>) -> Self {
        self.env_overrides = overrides
            .into_iter()
            .map(|(k, v)| (k, Zeroizing::new(v)))
            .collect();
        self
    }

    fn resolve_env(&self, var_name: &str) -> Result<Zeroizing<String>, CoreError> {
        if let Some(val) = self.env_overrides.get(var_name) {
            if !val.is_empty() {
                return Ok(val.clone());
            }
        }
        std::env::var(var_name)
            .ok()
            .filter(|v| !v.is_empty())
            .map(Zeroizing::new)
            .ok_or_else(|| CoreError::SecretNotFound(var_name.to_string()))
    }

    async fn resolve_file(
        &self,
        path: &Path,
        fragment: Option<&FileFragment>,
    ) -> Result<Zeroizing<String>, CoreError> {
        ensure_outside_repo(path, self.repo_root.as_deref())?;
        let sym_meta = tokio::fs::symlink_metadata(path).await?;
        if sym_meta.file_type().is_symlink() {
            return Err(CoreError::SecretProviderError(format!(
                "refusing to read symlink secret file '{}'",
                path.display()
            )));
        }

        let mut file = tokio::fs::File::open(path).await?;
        let meta = file.metadata().await?;
        if !meta.is_file() {
            return Err(CoreError::SecretProviderError(format!(
                "secret path '{}' is not a regular file",
                path.display()
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            if sym_meta.dev() != meta.dev() || sym_meta.ino() != meta.ino() {
                return Err(CoreError::SecretProviderError(format!(
                    "secret file '{}' changed during open",
                    path.display()
                )));
            }
            verify_mode_0600(path, meta.permissions().mode() & 0o777)?;
        }

        let mut buf = Zeroizing::new(Vec::new());
        let mut chunk = Zeroizing::new([0u8; 8192]);
        loop {
            let n = file.read(chunk.as_mut_slice()).await?;
            if n == 0 {
                break;
            }
            if buf.len().saturating_add(n) > MAX_SECRET_FILE_BYTES {
                return Err(CoreError::SecretProviderError(format!(
                    "secret file '{}' exceeded {} byte cap",
                    path.display(),
                    MAX_SECRET_FILE_BYTES
                )));
            }
            if let Some(slice) = chunk.get(..n) {
                buf.extend_from_slice(slice);
            }
        }

        let raw = Zeroizing::new(
            std::str::from_utf8(buf.as_slice())
                .map_err(|_| {
                    CoreError::SecretProviderError(format!(
                        "secret file '{}' is not valid UTF-8",
                        path.display()
                    ))
                })?
                .to_string(),
        );

        let extracted = Zeroizing::new(match fragment {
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
        });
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
            SecretRef::Vault { key } => Zeroizing::new(
                self.vault_store
                    .resolve_name(&key)?
                    .expose_for_boundary_signing()
                    .to_string(),
            ),
            other => {
                return Err(CoreError::SecretProviderError(format!(
                    "local-env-file provider does not support scheme '{}'",
                    other.scheme()
                )));
            }
        };
        Ok(LeaseOutcome::Granted(SecretLease::new(
            raw.as_str().to_string(),
            Some(MAX_LEASE_TTL_SECS),
            None,
        )))
    }
}

#[cfg(unix)]
fn verify_mode_0600(path: &Path, mode: u32) -> Result<(), CoreError> {
    if mode & 0o077 != 0 {
        return Err(CoreError::PermissionViolation {
            path: path.display().to_string(),
            actual: mode,
            expected: 0o600,
        });
    }
    Ok(())
}

pub(super) fn parse_dotenv_key(raw: &str, key: &str) -> Option<String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cleaned = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        let Some((k, v)) = cleaned.split_once('=') else {
            continue;
        };
        if k.trim() == key {
            let unquoted = v.trim().trim_matches('"').trim_matches('\'').to_string();
            return Some(unquoted);
        }
    }
    None
}
