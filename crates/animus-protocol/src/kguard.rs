use std::collections::BTreeMap;

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::hook::HookOutput;
use crate::security::{canonicalize_json_jcs, constant_time_eq, sha256_hex};

pub const KGUARD_RECEIPT_DOMAIN: &str = "animus-kguard-receipt-v2\n";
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
        if normalized.is_empty() {
            return false;
        }
        if self
            .allow_unlocked_paths
            .iter()
            .any(|allowed| normalize_repo_path(allowed) == normalized)
        {
            return false;
        }
        if self.locked_patterns.is_empty() {
            return DEFAULT_LOCKED_BUILD_FILES
                .iter()
                .any(|pat| path_matches_lock_pattern(&normalized, pat));
        }
        self.locked_patterns
            .iter()
            .any(|pat| path_matches_lock_pattern(&normalized, pat))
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
        if key.is_empty() {
            return RepoVisibility::LocalOnly;
        }
        self.repo_visibility
            .get(key)
            .copied()
            .unwrap_or(RepoVisibility::LocalOnly)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ReceiptAlgorithm {
    #[default]
    HmacSha256,
    Ed25519,
}

impl ReceiptAlgorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HmacSha256 => "hmac-sha256",
            Self::Ed25519 => "ed25519",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GateReceipt {
    pub algorithm: ReceiptAlgorithm,
    pub task_id: String,
    pub repo: String,
    pub base_commit: String,
    pub passed_presets: Vec<String>,
    pub failed_presets: Vec<String>,
    pub canonical_digest_hex: String,
    pub nonce: String,
    pub signature_hex: String,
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

pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        for (dst, src) in k_block.iter_mut().zip(hashed.iter()) {
            *dst = *src;
        }
    } else {
        for (dst, src) in k_block.iter_mut().zip(key.iter()) {
            *dst = *src;
        }
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for ((ip, op), kb) in ipad.iter_mut().zip(opad.iter_mut()).zip(k_block.iter()) {
        *ip ^= *kb;
        *op ^= *kb;
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let outer_digest = outer.finalize();
    let mut out = [0u8; 32];
    for (dst, src) in out.iter_mut().zip(outer_digest.iter()) {
        *dst = *src;
    }
    out
}

pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mac = hmac_sha256(key, message);
    let mut out = String::with_capacity(64);
    for byte in mac {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

pub fn canonical_receipt_body(receipt: &GateReceipt) -> String {
    let value = serde_json::json!({
        "algorithm": receipt.algorithm.as_str(),
        "baseCommit": receipt.base_commit,
        "failedPresets": receipt.failed_presets,
        "nonce": receipt.nonce,
        "passedPresets": receipt.passed_presets,
        "repo": receipt.repo,
        "taskId": receipt.task_id,
    });
    canonicalize_json_jcs(&value)
}

pub fn compute_receipt_digest_hex(receipt: &GateReceipt) -> String {
    sha256_hex(canonical_receipt_body(receipt).as_bytes())
}

fn receipt_signing_message(digest_hex: &str, canonical_body: &str) -> String {
    format!("{KGUARD_RECEIPT_DOMAIN}{digest_hex}\n{canonical_body}")
}

pub fn sign_gate_receipt_hmac(receipt: &mut GateReceipt, hmac_key: &[u8]) {
    receipt.algorithm = ReceiptAlgorithm::HmacSha256;
    let body = canonical_receipt_body(receipt);
    let digest = sha256_hex(body.as_bytes());
    let msg = receipt_signing_message(&digest, &body);
    receipt.canonical_digest_hex = digest;
    receipt.signature_hex = hmac_sha256_hex(hmac_key, msg.as_bytes());
}

pub fn verify_gate_receipt_hmac(receipt: &GateReceipt, hmac_key: &[u8]) -> GateVerdict {
    if hmac_key.is_empty()
        || receipt.task_id.trim().is_empty()
        || receipt.repo.trim().is_empty()
        || receipt.base_commit.trim().is_empty()
        || receipt.nonce.trim().is_empty()
        || receipt.canonical_digest_hex.trim().is_empty()
        || receipt.signature_hex.trim().is_empty()
    {
        return GateVerdict::deny(
            DENY_RECEIPT_MISSING_FIELDS,
            "gate receipt or HMAC key is missing required fields",
        );
    }
    if receipt.algorithm != ReceiptAlgorithm::HmacSha256 {
        return GateVerdict::deny(
            DENY_RECEIPT_UNSUPPORTED_ALGORITHM,
            format!(
                "unsupported receipt algorithm '{}'",
                receipt.algorithm.as_str()
            ),
        );
    }
    if !receipt.failed_presets.is_empty() {
        return GateVerdict::deny(
            DENY_RECEIPT_FAILED_PRESETS,
            format!(
                "gate receipt contains {} failed preset(s)",
                receipt.failed_presets.len()
            ),
        );
    }
    if receipt.passed_presets.is_empty() {
        return GateVerdict::deny(
            DENY_RECEIPT_NO_PASSED_PRESETS,
            "gate receipt must include at least one passed preset",
        );
    }
    let body = canonical_receipt_body(receipt);
    let expected_digest = sha256_hex(body.as_bytes());
    if !constant_time_eq(
        expected_digest.as_bytes(),
        receipt.canonical_digest_hex.trim().as_bytes(),
    ) {
        return GateVerdict::deny(
            DENY_RECEIPT_DIGEST_MISMATCH,
            "gate receipt canonical digest mismatch",
        );
    }
    let msg = receipt_signing_message(&expected_digest, &body);
    let expected_sig = hmac_sha256_hex(hmac_key, msg.as_bytes());
    if !constant_time_eq(
        expected_sig.as_bytes(),
        receipt.signature_hex.trim().as_bytes(),
    ) {
        return GateVerdict::deny(
            DENY_INVALID_RECEIPT_SIGNATURE,
            "gate receipt HMAC-SHA256 signature verification failed",
        );
    }
    GateVerdict::Allow
}

pub fn contains_inline_bypass_token(text: &str, extra_markers: &[String]) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    for marker in DEFAULT_INLINE_BYPASS_MARKERS {
        if lower.contains(marker) {
            return Some((*marker).to_string());
        }
    }
    for marker in extra_markers {
        let m = marker.trim().to_ascii_lowercase();
        if !m.is_empty() && lower.contains(&m) {
            return Some(m);
        }
    }
    None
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
    if let Some(text) = req.inline_text.as_deref() {
        if let Some(marker) = contains_inline_bypass_token(text, &envelope.blocked_bypass_markers) {
            return GateVerdict::deny(
                DENY_INLINE_BYPASS_TOKEN,
                format!("inline unsigned bypass marker '{marker}' is forbidden"),
            );
        }
    }
    if req.public_egress {
        let visibility = envelope.resolve_repo_visibility(&req.repo);
        let explicitly_allowed = envelope.allowed_public_egress_repos.is_empty()
            || envelope
                .allowed_public_egress_repos
                .iter()
                .any(|r| r.trim() == req.repo.trim());
        if visibility != RepoVisibility::Public || !explicitly_allowed {
            return GateVerdict::deny(
                DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO,
                format!(
                    "public egress denied for repo '{}' (visibility: {:?})",
                    req.repo, visibility
                ),
            );
        }
    }
    for path in &req.modified_paths {
        if envelope.build_file_lock.is_path_locked(path) {
            return GateVerdict::deny(
                DENY_UNAUTHORIZED_BUILD_FILE_DIFF,
                format!("unauthorized modification to locked build file '{path}'"),
            );
        }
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
        let verdict = verify_gate_receipt_hmac(receipt, key);
        if !verdict.is_allow() {
            return verdict;
        }
    }
    GateVerdict::Allow
}

fn normalize_repo_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    while let Some(stripped) = s.strip_prefix('/') {
        s = stripped.to_string();
    }
    s
}

fn path_matches_lock_pattern(normalized_path: &str, raw_pattern: &str) -> bool {
    let pat = normalize_repo_path(raw_pattern);
    if pat.is_empty() {
        return false;
    }
    if pat.ends_with('/') {
        return normalized_path.starts_with(&pat) || normalized_path.contains(&format!("/{pat}"));
    }
    normalized_path == pat || normalized_path.ends_with(&format!("/{pat}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4231_hmac_sha256_test_vector_2_matches() {
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
