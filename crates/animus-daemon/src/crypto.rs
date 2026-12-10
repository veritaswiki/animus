#[cfg(test)]
#[path = "crypto/crypto_test.rs"]
mod crypto_test;
mod identity;
mod jwt;

pub use animus_protocol::security::{
    canonicalize_json_jcs, constant_time_eq, format_relay_auth_transcript, sha256_hex,
    ANIMUS_APPROVAL_ATTESTATION_DOMAIN as HUB_APPROVAL_ATTESTATION_DOMAIN,
};
pub use animus_protocol::{
    AgentCard, AgentCardSignature, Channel, HubApprovalAttestation, HubApprovalAttestationPayload,
};
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::DaemonError;

pub use identity::DeviceIdentity;
pub use jwt::{
    verify_a2a_bearer_jwt, verify_a2a_bearer_jwt_at, BoundedJtiReplayCache, VerifiedA2aJwtClaims,
};

pub(crate) const MAX_KEY_FILE_BYTES: usize = 4096;
pub const MAX_JWT_REPLAY_JTI_ENTRIES: usize = 4096;
pub const JWT_CLOCK_SKEW_SECS: i64 = 30;
pub(crate) const MAX_JWT_JTI_BYTES: usize = 128;

pub fn sha256_b64url(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

pub fn random_b64url(len: usize) -> Result<String, DaemonError> {
    let mut buf = Zeroizing::new(vec![0u8; len]);
    getrandom::getrandom(buf.as_mut_slice())
        .map_err(|e| DaemonError::Crypto(format!("CSPRNG failure: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf.as_slice()))
}

pub fn decode_verifying_key_b64url(pubkey_b64: &str) -> Result<VerifyingKey, DaemonError> {
    let trimmed = pubkey_b64.trim();
    let bytes = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| STANDARD.decode(trimmed))
        .or_else(|_| STANDARD_NO_PAD.decode(trimmed))
        .map_err(|_| DaemonError::Crypto("invalid base64url public key".to_string()))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| DaemonError::Crypto("Ed25519 public key must be 32 bytes".to_string()))?;
    VerifyingKey::from_bytes(&arr)
        .map_err(|_| DaemonError::Crypto("invalid Ed25519 public key".to_string()))
}

pub fn verify_ed25519_b64url(
    verifying_key: &VerifyingKey,
    message: &[u8],
    sig_b64: &str,
) -> Result<bool, DaemonError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(sig_b64.trim())
        .map_err(|_| DaemonError::Crypto("invalid base64url signature".to_string()))?;
    let arr: [u8; 64] = bytes
        .try_into()
        .map_err(|_| DaemonError::Crypto("Ed25519 signature must be 64 bytes".to_string()))?;
    let sig = Signature::from_bytes(&arr);
    Ok(verifying_key.verify(message, &sig).is_ok())
}

pub fn verify_relay_challenge_signature(
    verifying_key: &VerifyingKey,
    hub_origin: &str,
    harness_id: &str,
    channel: Channel,
    nonce: &str,
    ts: i64,
    sig_b64: &str,
) -> Result<bool, DaemonError> {
    let payload = format_relay_auth_transcript(hub_origin, harness_id, channel, nonce, ts);
    verify_ed25519_b64url(verifying_key, payload.as_bytes(), sig_b64)
}

pub fn verify_agent_card_signature(
    card: &AgentCard,
    verifying_key: &VerifyingKey,
) -> Result<bool, DaemonError> {
    let Some(sig_entry) = card.signatures.first() else {
        return Ok(false);
    };
    let mut unsigned = card.clone();
    unsigned.signatures.clear();

    let value = serde_json::to_value(&unsigned)?;
    let jcs_payload = canonicalize_json_jcs(&value);
    let payload_b64 = URL_SAFE_NO_PAD.encode(jcs_payload.as_bytes());
    let signing_input = format!("{}.{payload_b64}", sig_entry.protected);

    verify_ed25519_b64url(
        verifying_key,
        signing_input.as_bytes(),
        &sig_entry.signature,
    )
}

pub fn verify_hub_approval_attestation(
    att: &HubApprovalAttestation,
    hub_key: &VerifyingKey,
) -> Result<bool, DaemonError> {
    if att.alg != "EdDSA" {
        return Ok(false);
    }
    let _issued = chrono::DateTime::parse_from_rfc3339(&att.payload.issued_at)
        .map_err(|_| DaemonError::Crypto("invalid attestation issuedAt RFC3339".to_string()))?;
    let expires = chrono::DateTime::parse_from_rfc3339(&att.payload.expires_at)
        .map_err(|_| DaemonError::Crypto("invalid attestation expiresAt RFC3339".to_string()))?;
    if chrono::Utc::now() > expires.with_timezone(&chrono::Utc) {
        return Ok(false);
    }
    verify_ed25519_b64url(hub_key, &att.canonical_signing_bytes(), &att.signature)
}
