use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;

use animus_protocol::security::{scrub_env, ENV_SECRET_PREFIX};
use animus_protocol::VarlockProxyConfig;
use tokio::process::Command as TokioCommand;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::fs_util::FILE_MODE_PRIVATE;
use crate::profile::ensure_outside_repo;

pub(super) const MAX_VAULT_FILE_BYTES: usize = 512 * 1024;

#[derive(Clone, PartialEq, Eq, zeroize::ZeroizeOnDrop)]
pub struct SecretValue {
    name: String,
    raw: String,
}

impl SecretValue {
    pub fn new(name: impl Into<String>, raw: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            raw: raw.into(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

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

#[derive(Clone, Default)]
pub struct SecretStore {
    vault_path: Option<PathBuf>,
    entries: BTreeMap<String, Zeroizing<String>>,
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

fn verify_vault_metadata_mode(path: &Path, meta: &fs::Metadata) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(CoreError::PermissionViolation {
                path: path.display().to_string(),
                actual: mode,
                expected: FILE_MODE_PRIVATE,
            });
        }
    }
    #[cfg(not(unix))]
    let _ = (path, meta);
    Ok(())
}

impl SecretStore {
    pub fn from_vault_file(
        vault_path: impl AsRef<Path>,
        allow_env_fallback: bool,
    ) -> Result<Self, CoreError> {
        let path = vault_path.as_ref();
        ensure_outside_repo(path, None)?;

        let mut entries = BTreeMap::new();
        match fs::symlink_metadata(path) {
            Ok(sym_meta) => {
                if sym_meta.file_type().is_symlink() {
                    return Err(CoreError::SecretProviderError(format!(
                        "refusing to read symlink vault file '{}'",
                        path.display()
                    )));
                }
                let mut file = fs::File::open(path)?;
                let meta = file.metadata()?;
                if !meta.is_file() {
                    return Err(CoreError::SecretProviderError(format!(
                        "vault path '{}' is not a regular file",
                        path.display()
                    )));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if sym_meta.dev() != meta.dev() || sym_meta.ino() != meta.ino() {
                        return Err(CoreError::SecretProviderError(format!(
                            "vault file '{}' changed during open",
                            path.display()
                        )));
                    }
                }
                verify_vault_metadata_mode(path, &meta)?;

                let mut buf = Zeroizing::new(Vec::new());
                let mut chunk = Zeroizing::new([0u8; 8192]);
                loop {
                    let n = file.read(chunk.as_mut_slice())?;
                    if n == 0 {
                        break;
                    }
                    if buf.len().saturating_add(n) > MAX_VAULT_FILE_BYTES {
                        return Err(CoreError::SecretProviderError(format!(
                            "vault file '{}' exceeded {} byte cap",
                            path.display(),
                            MAX_VAULT_FILE_BYTES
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
                                "vault file '{}' is not valid UTF-8",
                                path.display()
                            ))
                        })?
                        .to_string(),
                );
                if !raw.trim().is_empty() {
                    let table: BTreeMap<String, toml::Value> = toml::from_str(&raw)?;
                    for (k, v) in table {
                        if let Some(s) = v.as_str() {
                            entries.insert(k, Zeroizing::new(s.to_string()));
                        }
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(CoreError::Io(e)),
        }

        Ok(Self {
            vault_path: Some(path.to_path_buf()),
            entries,
            allow_env_fallback,
        })
    }

    pub fn from_map(entries: BTreeMap<String, String>, allow_env_fallback: bool) -> Self {
        Self {
            vault_path: None,
            entries: entries
                .into_iter()
                .map(|(k, v)| (k, Zeroizing::new(v)))
                .collect(),
            allow_env_fallback,
        }
    }

    pub fn vault_path(&self) -> Option<&Path> {
        self.vault_path.as_deref()
    }

    pub fn resolve_name(&self, secret_name: &str) -> Result<SecretValue, CoreError> {
        if let Some(val) = self.entries.get(secret_name) {
            return Ok(SecretValue::new(secret_name, val.as_str()));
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

pub fn build_scrubbed_env<I>(source_env: I, extra_allowlist: &[&str]) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (String, String)>,
{
    scrub_env(source_env, extra_allowlist, &BTreeMap::new())
}

pub fn apply_scrubbed_env(cmd: &mut StdCommand, extra_allowlist: &[&str]) {
    let clean = build_scrubbed_env(std::env::vars(), extra_allowlist);
    cmd.env_clear();
    cmd.envs(clean);
}

pub fn apply_scrubbed_tokio_env(cmd: &mut TokioCommand, extra_allowlist: &[&str]) {
    let clean = build_scrubbed_env(std::env::vars(), extra_allowlist);
    cmd.env_clear();
    cmd.envs(clean);
}
