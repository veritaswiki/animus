mod receipt;

#[cfg(test)]
mod kguard_test;

use std::collections::BTreeMap;

use chrono::DateTime;
use serde::{Deserialize, Serialize};

use crate::hook::HookOutput;

pub use receipt::*;

pub const DENY_INVALID_RECEIPT_SIGNATURE: &str = "DENY_INVALID_RECEIPT_SIGNATURE";
pub const DENY_RECEIPT_DIGEST_MISMATCH: &str = "DENY_RECEIPT_DIGEST_MISMATCH";
pub const DENY_RECEIPT_FAILED_PRESETS: &str = "DENY_RECEIPT_FAILED_PRESETS";
pub const DENY_RECEIPT_NO_PASSED_PRESETS: &str = "DENY_RECEIPT_NO_PASSED_PRESETS";
pub const DENY_RECEIPT_MISSING_FIELDS: &str = "DENY_RECEIPT_MISSING_FIELDS";
pub const DENY_RECEIPT_UNSUPPORTED_ALGORITHM: &str = "DENY_RECEIPT_UNSUPPORTED_ALGORITHM";
pub const DENY_RECEIPT_TASK_MISMATCH: &str = "DENY_RECEIPT_TASK_MISMATCH";
pub const DENY_INLINE_BYPASS_TOKEN: &str = "DENY_INLINE_BYPASS_TOKEN";
pub const DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO: &str = "DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO";
pub const DENY_UNAUTHORIZED_BUILD_FILE_DIFF: &str = "DENY_UNAUTHORIZED_BUILD_FILE_DIFF";
pub const DENY_MISSING_RECEIPT: &str = "DENY_MISSING_RECEIPT";
pub const DENY_ENVELOPE_EXPIRED: &str = "DENY_ENVELOPE_EXPIRED";
pub const DENY_MALFORMED_INPUT: &str = "DENY_MALFORMED_INPUT";
pub const DENY_OVERSIZED_INPUT: &str = "DENY_OVERSIZED_INPUT";
pub const DENY_MISSING_TOOL_CALL: &str = "DENY_MISSING_TOOL_CALL";
pub const DENY_SENSITIVE_SECRET_FILE: &str = "DENY_SENSITIVE_SECRET_FILE";
pub const DENY_MALFORMED_STOP_INPUT: &str = "DENY_MALFORMED_STOP_INPUT";

pub const DEFAULT_LOCKED_BUILD_FILES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "go.mod",
    "go.sum",
    "Makefile",
    ".github/",
    ".githooks/",
    ".cargo/",
    "deploy/",
];

pub const DEFAULT_INLINE_BYPASS_MARKERS: &[&str] = &[
    "kguard:bypass",
    "kguard-bypass",
    "kguard_bypass",
    "animus:bypass",
    "skip-kguard",
    "bypass-gate",
    "no-verify-receipt",
    "force-allow-gate",
];

fn default_schema_version() -> u32 {
    2
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepoVisibility {
    #[default]
    LocalOnly,
    Private,
    Public,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BuildFileLockPolicy {
    pub locked_patterns: Vec<String>,
    pub allow_unlocked_paths: Vec<String>,
    #[serde(default = "default_true")]
    pub enforce_fail_closed: bool,
}

impl Default for BuildFileLockPolicy {
    fn default() -> Self {
        Self {
            locked_patterns: DEFAULT_LOCKED_BUILD_FILES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            allow_unlocked_paths: Vec::new(),
            enforce_fail_closed: true,
        }
    }
}

impl BuildFileLockPolicy {
    pub fn is_path_locked(&self, raw_path: &str) -> bool {
        if !self.enforce_fail_closed {
            return false;
        }
        let normalized = normalize_repo_path(raw_path);
        if normalized.is_empty()
            || self
                .allow_unlocked_paths
                .iter()
                .any(|allowed| normalize_repo_path(allowed) == normalized)
        {
            return false;
        }
        let matches = |pat: &str| path_matches_lock_pattern(&normalized, pat);
        if self.locked_patterns.is_empty() {
            DEFAULT_LOCKED_BUILD_FILES.iter().copied().any(matches)
        } else {
            self.locked_patterns.iter().map(String::as_str).any(matches)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PolicyEnvelopeV2 {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub envelope_id: String,
    pub task_id: String,
    pub issued_at_utc: Option<String>,
    pub expires_at_utc: Option<String>,
    pub repo_visibility: BTreeMap<String, RepoVisibility>,
    pub build_file_lock: BuildFileLockPolicy,
    #[serde(default = "default_true")]
    pub require_signed_receipt: bool,
    pub allowed_public_egress_repos: Vec<String>,
    pub blocked_bypass_markers: Vec<String>,
    pub max_stdin_bytes: Option<usize>,
}

impl Default for PolicyEnvelopeV2 {
    fn default() -> Self {
        Self {
            schema_version: 2,
            envelope_id: String::new(),
            task_id: String::new(),
            issued_at_utc: None,
            expires_at_utc: None,
            repo_visibility: BTreeMap::new(),
            build_file_lock: BuildFileLockPolicy::default(),
            require_signed_receipt: true,
            allowed_public_egress_repos: Vec::new(),
            blocked_bypass_markers: Vec::new(),
            max_stdin_bytes: None,
        }
    }
}

impl PolicyEnvelopeV2 {
    pub fn resolve_repo_visibility(&self, repo: &str) -> RepoVisibility {
        let key = repo.trim();
        (!key.is_empty())
            .then(|| self.repo_visibility.get(key).copied())
            .flatten()
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum GateVerdict {
    Allow,
    Deny { code: String, reason: String },
    RequireApproval { code: String, reason: String },
    Halt { code: String, reason: String },
}

impl GateVerdict {
    pub fn deny(code: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Deny {
            code: code.into(),
            reason: reason.into(),
        }
    }

    pub fn require_approval(code: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::RequireApproval {
            code: code.into(),
            reason: reason.into(),
        }
    }

    pub fn halt(code: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Halt {
            code: code.into(),
            reason: reason.into(),
        }
    }

    pub const fn is_allow(&self) -> bool {
        matches!(self, Self::Allow)
    }

    pub fn reason_code(&self) -> Option<&str> {
        match self {
            Self::Allow => None,
            Self::Deny { code, .. }
            | Self::RequireApproval { code, .. }
            | Self::Halt { code, .. } => Some(code.as_str()),
        }
    }

    pub fn to_hook_output(&self) -> HookOutput {
        match self {
            Self::Allow => HookOutput::allow(),
            Self::Deny { code, reason } => HookOutput::deny(format!("{code}: {reason}")),
            Self::RequireApproval { code, reason } => {
                HookOutput::require_approval(format!("{code}: {reason}"))
            }
            Self::Halt { code, reason } => HookOutput::halt(format!("{code}: {reason}")),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PolicyEvaluationRequest {
    pub repo: String,
    pub public_egress: bool,
    pub modified_paths: Vec<String>,
    pub inline_text: Option<String>,
    pub receipt: Option<GateReceipt>,
    pub now_utc: Option<String>,
}

pub fn contains_inline_bypass_token(text: &str, extra_markers: &[String]) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    DEFAULT_INLINE_BYPASS_MARKERS
        .iter()
        .copied()
        .map(str::to_string)
        .chain(extra_markers.iter().map(|m| m.trim().to_ascii_lowercase()))
        .find(|m| !m.is_empty() && lower.contains(m.as_str()))
}

pub fn evaluate_policy_envelope_v2(
    envelope: &PolicyEnvelopeV2,
    req: &PolicyEvaluationRequest,
    hmac_key: Option<&[u8]>,
) -> GateVerdict {
    if let Some(expires_raw) = envelope.expires_at_utc.as_deref() {
        let Ok(expires_at) = DateTime::parse_from_rfc3339(expires_raw) else {
            return GateVerdict::deny(
                DENY_ENVELOPE_EXPIRED,
                "policy envelope expiresAtUtc is malformed",
            );
        };
        if let Some(now_raw) = req.now_utc.as_deref() {
            let Ok(now) = DateTime::parse_from_rfc3339(now_raw) else {
                return GateVerdict::deny(
                    DENY_ENVELOPE_EXPIRED,
                    "evaluation nowUtc timestamp is malformed",
                );
            };
            if now >= expires_at {
                return GateVerdict::deny(DENY_ENVELOPE_EXPIRED, "policy envelope has expired");
            }
        }
    }
    if let Some(marker) = req
        .inline_text
        .as_deref()
        .and_then(|t| contains_inline_bypass_token(t, &envelope.blocked_bypass_markers))
    {
        return GateVerdict::deny(
            DENY_INLINE_BYPASS_TOKEN,
            format!("inline unsigned bypass marker '{marker}' is forbidden"),
        );
    }
    if req.public_egress {
        let visibility = envelope.resolve_repo_visibility(&req.repo);
        let allowed = envelope.allowed_public_egress_repos.is_empty()
            || envelope
                .allowed_public_egress_repos
                .iter()
                .any(|r| r.trim() == req.repo.trim());
        if visibility != RepoVisibility::Public || !allowed {
            return GateVerdict::deny(
                DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO,
                format!(
                    "public egress denied for repo '{}' (visibility: {:?})",
                    req.repo, visibility
                ),
            );
        }
    }
    if let Some(path) = req
        .modified_paths
        .iter()
        .find(|p| envelope.build_file_lock.is_path_locked(p))
    {
        return GateVerdict::deny(
            DENY_UNAUTHORIZED_BUILD_FILE_DIFF,
            format!("unauthorized modification to locked build file '{path}'"),
        );
    }
    if envelope.require_signed_receipt {
        let Some(receipt) = req.receipt.as_ref() else {
            return GateVerdict::deny(DENY_MISSING_RECEIPT, "signed gate receipt is required");
        };
        if !envelope.task_id.trim().is_empty() && receipt.task_id.trim() != envelope.task_id.trim()
        {
            return GateVerdict::deny(
                DENY_RECEIPT_TASK_MISMATCH,
                format!(
                    "receipt task_id '{}' != envelope task_id '{}'",
                    receipt.task_id, envelope.task_id
                ),
            );
        }
        let Some(key) = hmac_key else {
            return GateVerdict::deny(
                DENY_INVALID_RECEIPT_SIGNATURE,
                "missing HMAC verification key",
            );
        };
        return verify_gate_receipt_hmac(receipt, key);
    }
    GateVerdict::Allow
}

fn normalize_repo_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                let _ = parts.pop();
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if replaced.ends_with('/') && !joined.is_empty() {
        format!("{joined}/")
    } else {
        joined
    }
}

fn path_matches_lock_pattern(normalized_path: &str, raw_pattern: &str) -> bool {
    let pat = normalize_repo_path(raw_pattern);
    if pat.is_empty() {
        return false;
    }
    if let Some(dir) = pat.strip_suffix('/') {
        return normalized_path == dir
            || normalized_path.starts_with(&pat)
            || normalized_path.contains(&format!("/{pat}"))
            || normalized_path.ends_with(&format!("/{dir}"));
    }
    let trimmed = normalized_path.trim_end_matches('/');
    trimmed == pat || trimmed.ends_with(&format!("/{pat}"))
}
