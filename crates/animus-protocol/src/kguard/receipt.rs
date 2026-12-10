use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    GateVerdict, DENY_INVALID_RECEIPT_SIGNATURE, DENY_RECEIPT_DIGEST_MISMATCH,
    DENY_RECEIPT_FAILED_PRESETS, DENY_RECEIPT_MISSING_FIELDS, DENY_RECEIPT_NO_PASSED_PRESETS,
    DENY_RECEIPT_UNSUPPORTED_ALGORITHM,
};
use crate::security::{canonicalize_json_jcs, constant_time_eq, sha256_hex};

pub const KGUARD_RECEIPT_DOMAIN: &str = "animus-kguard-receipt-v2\n";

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

pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let hashed = (key.len() > BLOCK_SIZE).then(|| Sha256::digest(key));
    let key_bytes: &[u8] = hashed.as_ref().map_or(key, |d| d.as_slice());
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for ((ip, op), &kb) in ipad.iter_mut().zip(opad.iter_mut()).zip(key_bytes) {
        *ip ^= kb;
        *op ^= kb;
    }
    let inner = Sha256::new()
        .chain_update(ipad)
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(opad)
        .chain_update(inner)
        .finalize()
        .into()
}

pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    hmac_sha256(key, message)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn canonical_receipt_body(receipt: &GateReceipt) -> String {
    canonicalize_json_jcs(&serde_json::json!({
        "algorithm": receipt.algorithm.as_str(),
        "baseCommit": receipt.base_commit,
        "failedPresets": receipt.failed_presets,
        "nonce": receipt.nonce,
        "passedPresets": receipt.passed_presets,
        "repo": receipt.repo,
        "taskId": receipt.task_id,
    }))
}

pub fn compute_receipt_digest_hex(receipt: &GateReceipt) -> String {
    sha256_hex(canonical_receipt_body(receipt).as_bytes())
}

fn receipt_digest_and_sig(receipt: &GateReceipt, hmac_key: &[u8]) -> (String, String) {
    let body = canonical_receipt_body(receipt);
    let digest = sha256_hex(body.as_bytes());
    let msg = format!("{KGUARD_RECEIPT_DOMAIN}{digest}\n{body}");
    (digest, hmac_sha256_hex(hmac_key, msg.as_bytes()))
}

pub fn sign_gate_receipt_hmac(receipt: &mut GateReceipt, hmac_key: &[u8]) {
    receipt.algorithm = ReceiptAlgorithm::HmacSha256;
    let (digest, sig) = receipt_digest_and_sig(receipt, hmac_key);
    receipt.canonical_digest_hex = digest;
    receipt.signature_hex = sig;
}

pub fn verify_gate_receipt_hmac(receipt: &GateReceipt, hmac_key: &[u8]) -> GateVerdict {
    let required = [
        receipt.task_id.as_str(),
        receipt.repo.as_str(),
        receipt.base_commit.as_str(),
        receipt.nonce.as_str(),
        receipt.canonical_digest_hex.as_str(),
        receipt.signature_hex.as_str(),
    ];
    if hmac_key.is_empty() || required.iter().any(|s| s.trim().is_empty()) {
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
    if receipt.passed_presets.iter().all(|p| p.trim().is_empty()) {
        return GateVerdict::deny(
            DENY_RECEIPT_NO_PASSED_PRESETS,
            "gate receipt must include at least one passed preset",
        );
    }
    let (expected_digest, expected_sig) = receipt_digest_and_sig(receipt, hmac_key);
    let ct_eq = |a: &str, b: &str| constant_time_eq(a.as_bytes(), b.trim().as_bytes());
    if !ct_eq(&expected_digest, &receipt.canonical_digest_hex) {
        return GateVerdict::deny(
            DENY_RECEIPT_DIGEST_MISMATCH,
            "gate receipt canonical digest mismatch",
        );
    }
    if !ct_eq(&expected_sig, &receipt.signature_hex) {
        return GateVerdict::deny(
            DENY_INVALID_RECEIPT_SIGNATURE,
            "gate receipt HMAC-SHA256 signature verification failed",
        );
    }
    GateVerdict::Allow
}
