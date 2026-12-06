use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;

use animus_protocol::security::{scrub_env, ENV_SECRET_PREFIX};
use animus_protocol::VarlockProxyConfig;
use tokio::process::Command as TokioCommand;

use crate::error::CoreError;
use crate::fs_util::verify_private_file_mode;
use crate::profile::ensure_outside_repo;

/// Wrapper around resolved secret material whose [`Debug`] and [`Display`] always redact
/// and whose raw bytes are zeroized on drop.
#[derive(Clone, PartialEq, Eq, zeroize::ZeroizeOnDrop)]
pub struct SecretValue {
    name: String,
    raw: String,
}

impl SecretValue {
    /// Creates a new redacted-on-format secret wrapper.
    pub fn new(name: impl Into<String>, raw: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            raw: raw.into(),
        }
    }

    /// Logical secret name (e.g. `animus_relay_token`).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Explicit accessor for boundary signing only; never log this value.
    pub fn expose_for_boundary_signing(&self) -> &str {
        &self.raw
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretValue({}:[REDACTED])", self.name)
    }
}

impl fmt::Display for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED:@secret:{}]", self.name)
    }
}

/// Out-of-repo credential store resolving `@secret:<name>` from a `0600` vault TOML file and/or
/// `ANIMUS_SECRET_<UPPER_NAME>` environment variables. NEVER reads in-repo `.env` files.
#[derive(Clone, Default)]
pub struct SecretStore {
    vault_path: Option<PathBuf>,
    entries: BTreeMap<String, String>,
    allow_env_fallback: bool,
}

impl fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.entries.keys().map(String::as_str).collect();
        f.debug_struct("SecretStore")
            .field("vault_path", &self.vault_path)
            .field("entry_keys", &keys)
            .field("allow_env_fallback", &self.allow_env_fallback)
            .finish()
    }
}

impl SecretStore {
    /// Loads secrets from an out-of-repo `0600` TOML vault (`key = "value"`).
    ///
    /// Refuses vault files located inside a git repository or readable by group/others on Unix.
    pub fn from_vault_file(
        vault_path: impl AsRef<Path>,
        allow_env_fallback: bool,
    ) -> Result<Self, CoreError> {
        let path = vault_path.as_ref();
        ensure_outside_repo(path, None)?;

        let mut entries = BTreeMap::new();
        if path.exists() {
            verify_private_file_mode(path)?;
            let raw = fs::read_to_string(path)?;
            if !raw.trim().is_empty() {
                let table: BTreeMap<String, toml::Value> = toml::from_str(&raw)?;
                for (k, v) in table {
                    if let Some(s) = v.as_str() {
                        entries.insert(k, s.to_string());
                    }
                }
            }
        }

        Ok(Self {
            vault_path: Some(path.to_path_buf()),
            entries,
            allow_env_fallback,
        })
    }

    /// Creates an in-memory secret store (primarily for isolated tests and injected runtimes).
    pub fn from_map(entries: BTreeMap<String, String>, allow_env_fallback: bool) -> Self {
        Self {
            vault_path: None,
            entries,
            allow_env_fallback,
        }
    }

    /// Vault file path if backed by disk.
    pub fn vault_path(&self) -> Option<&Path> {
        self.vault_path.as_deref()
    }

    /// Resolves a secret by logical name (without `@secret:` prefix).
    pub fn resolve_name(&self, secret_name: &str) -> Result<SecretValue, CoreError> {
        if let Some(val) = self.entries.get(secret_name) {
            return Ok(SecretValue::new(secret_name, val.clone()));
        }
        if self.allow_env_fallback {
            let env_key = format!(
                "{ENV_SECRET_PREFIX}{}",
                secret_name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_uppercase()
                        } else {
                            '_'
                        }
                    })
                    .collect::<String>()
            );
            if let Ok(val) = std::env::var(&env_key) {
                if !val.is_empty() {
                    return Ok(SecretValue::new(secret_name, val));
                }
            }
        }
        Err(CoreError::SecretNotFound(secret_name.to_string()))
    }

    /// Resolves a Varlock placeholder string (`@secret:<name>`) or returns `Ok(None)` if not a placeholder.
    pub fn resolve_placeholder(
        &self,
        cfg: &VarlockProxyConfig,
        value: &str,
    ) -> Result<Option<SecretValue>, CoreError> {
        match cfg.extract_secret_name(value) {
            Some(name) => Ok(Some(self.resolve_name(name)?)),
            None => Ok(None),
        }
    }
}

/// Builds a minimal sanitized environment map (`SCRUB_ENV`) for ACP/tool child processes.
///
/// Delegates to canonical [`animus_protocol::security::scrub_env`].
pub fn build_scrubbed_env<I>(source_env: I, extra_allowlist: &[&str]) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (String, String)>,
{
    scrub_env(source_env, extra_allowlist, &BTreeMap::new())
}

/// Applies `SCRUB_ENV` to a standard blocking [`std::process::Command`].
pub fn apply_scrubbed_env(cmd: &mut StdCommand, extra_allowlist: &[&str]) {
    let clean = build_scrubbed_env(std::env::vars(), extra_allowlist);
    cmd.env_clear();
    cmd.envs(clean);
}

/// Applies `SCRUB_ENV` to an async [`tokio::process::Command`].
pub fn apply_scrubbed_tokio_env(cmd: &mut TokioCommand, extra_allowlist: &[&str]) {
    let clean = build_scrubbed_env(std::env::vars(), extra_allowlist);
    cmd.env_clear();
    cmd.envs(clean);
}
