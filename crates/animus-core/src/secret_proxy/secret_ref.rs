//! Frozen `SecretRef` URI parser (`env:`, `file:`, `vault://`, `clavis://`, `op://`, `bw://`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
/// Execution mode for `clavis://<service>/<cred>[?mode=proxy|lease]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClavisMode {
    /// Edge blind-injection proxy (`/api/gateway/invoke`): plaintext never enters caller RAM.
    #[default]
    Proxy,
    /// Short-lived JIT lease (`/api/gateway/lease`): `Zeroizing<String>` with `TTL <= 300s`.
    Lease,
}

/// Optional fragment selector for `file:<ABS_PATH>[#json:<k>|#env:<k>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileFragment {
    JsonKey(String),
    EnvKey(String),
}

/// Parsed unified `SecretRef` URI across Animus & Cardo (`SPI v1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRef {
    Env {
        var_name: String,
    },
    File {
        path: PathBuf,
        fragment: Option<FileFragment>,
    },
    Vault {
        key: String,
    },
    Clavis {
        service: String,
        credential: String,
        mode: ClavisMode,
    },
    OnePassword {
        vault: String,
        item: String,
        field: String,
    },
    Bitwarden {
        item: String,
        field: String,
    },
}

impl SecretRef {
    /// Parses and validates a frozen `SecretRef` URI. Rejects control chars, traversal, and
    /// empty segments fail-closed.
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\0') {
            return Err(CoreError::SecretProviderError(
                "secret ref is empty or contains control characters".to_string(),
            ));
        }

        if let Some(var) = trimmed.strip_prefix("env:") {
            validate_env_ident(var)?;
            return Ok(Self::Env {
                var_name: var.to_string(),
            });
        }

        if let Some(rest) = trimmed.strip_prefix("file:") {
            let (path_str, fragment) = match rest.split_once('#') {
                Some((p, frag)) => (p, Some(parse_file_fragment(frag)?)),
                None => (rest, None),
            };
            let path = PathBuf::from(path_str);
            if !path.is_absolute()
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(CoreError::SecretProviderError(
                    "file: secret ref must be an absolute path without '..'".to_string(),
                ));
            }
            return Ok(Self::File { path, fragment });
        }

        if let Some(key) = trimmed.strip_prefix("vault://") {
            validate_safe_segment(key, "vault key")?;
            return Ok(Self::Vault {
                key: key.to_string(),
            });
        }

        if let Some(rest) = trimmed.strip_prefix("clavis://") {
            let (path_part, query_part) = match rest.split_once('?') {
                Some((p, q)) => (p, Some(q)),
                None => (rest, None),
            };
            let Some((service, credential)) = path_part.split_once('/') else {
                return Err(CoreError::SecretProviderError(
                    "clavis:// URI must be clavis://<service>/<cred>[?mode=proxy|lease]"
                        .to_string(),
                ));
            };
            validate_safe_segment(service, "clavis service")?;
            validate_safe_segment(credential, "clavis credential")?;
            let mode = parse_clavis_mode(query_part)?;
            return Ok(Self::Clavis {
                service: service.to_string(),
                credential: credential.to_string(),
                mode,
            });
        }

        if let Some(rest) = trimmed.strip_prefix("op://") {
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() != 3 {
                return Err(CoreError::SecretProviderError(
                    "op:// URI must be op://<vault>/<item>/<field>".to_string(),
                ));
            }
            validate_safe_segment(parts[0], "op vault")?;
            validate_safe_segment(parts[1], "op item")?;
            validate_safe_segment(parts[2], "op field")?;
            return Ok(Self::OnePassword {
                vault: parts[0].to_string(),
                item: parts[1].to_string(),
                field: parts[2].to_string(),
            });
        }

        if let Some(rest) = trimmed.strip_prefix("bw://") {
            let Some((item, field)) = rest.split_once('/') else {
                return Err(CoreError::SecretProviderError(
                    "bw:// URI must be bw://<item>/<field>".to_string(),
                ));
            };
            validate_safe_segment(item, "bw item")?;
            validate_safe_segment(field, "bw field")?;
            return Ok(Self::Bitwarden {
                item: item.to_string(),
                field: field.to_string(),
            });
        }

        Err(CoreError::SecretProviderError(format!(
            "unsupported SecretRef scheme in '{}'",
            trimmed.split(':').next().unwrap_or("")
        )))
    }

    /// Returns the URI scheme prefix (`"env"`, `"file"`, `"vault"`, `"clavis"`, `"op"`, `"bw"`).
    pub const fn scheme(&self) -> &'static str {
        match self {
            Self::Env { .. } => "env",
            Self::File { .. } => "file",
            Self::Vault { .. } => "vault",
            Self::Clavis { .. } => "clavis",
            Self::OnePassword { .. } => "op",
            Self::Bitwarden { .. } => "bw",
        }
    }
}

fn validate_env_ident(name: &str) -> Result<(), CoreError> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(CoreError::SecretProviderError(
            "env: secret ref must contain only [A-Za-z0-9_]".to_string(),
        ));
    }
    Ok(())
}

fn validate_safe_segment(seg: &str, label: &str) -> Result<(), CoreError> {
    if seg.is_empty()
        || seg.contains("..")
        || seg.contains('/')
        || seg.contains('\\')
        || seg.starts_with('-')
        || seg
            .chars()
            .any(|c| matches!(c, '$' | '`' | ';' | '|' | '&' | '<' | '>'))
    {
        return Err(CoreError::SecretProviderError(format!(
            "invalid {label} segment in SecretRef"
        )));
    }
    Ok(())
}

fn parse_file_fragment(frag: &str) -> Result<FileFragment, CoreError> {
    if let Some(k) = frag.strip_prefix("json:") {
        validate_safe_segment(k, "json key")?;
        return Ok(FileFragment::JsonKey(k.to_string()));
    }
    if let Some(k) = frag.strip_prefix("env:") {
        validate_env_ident(k)?;
        return Ok(FileFragment::EnvKey(k.to_string()));
    }
    Err(CoreError::SecretProviderError(
        "file: fragment must be #json:<key> or #env:<key>".to_string(),
    ))
}

fn parse_clavis_mode(query: Option<&str>) -> Result<ClavisMode, CoreError> {
    let Some(q) = query else {
        return Ok(ClavisMode::Proxy);
    };
    for pair in q.split('&') {
        if let Some(val) = pair.strip_prefix("mode=") {
            return match val {
                "proxy" => Ok(ClavisMode::Proxy),
                "lease" => Ok(ClavisMode::Lease),
                other => Err(CoreError::SecretProviderError(format!(
                    "unsupported clavis mode '{other}' (expected proxy|lease)"
                ))),
            };
        }
    }
    Ok(ClavisMode::Proxy)
}
