//! Animus Polycentric Field cryptographic sovereignty, offline recursive lineage delegation,
//! Animus Sovereign Cipher (`noema-cipher/v1` / NSRP) double-ratchet E2EE,
//! and encrypted cognitive checkpoint transfer for zero-downtime Living Mitosis.
//!
//! All secret key material is zeroized on drop (`zeroize::Zeroizing`) and never
//! formatted into debug logs. Every module enforces `#![forbid(unsafe_code)]`
//! and fail-closed verification with zero `.unwrap()` / `.expect()` in production code.

pub mod checkpoint;
pub mod handshake;
pub mod identity;
pub mod lineage;
pub mod ratchet;
pub mod selftest;

use std::fmt::Write as _;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};

use crate::error::CoreError;

pub use checkpoint::{
    merge_checkpoint_into_runtime, open_checkpoint, seal_checkpoint, CheckpointMergeReport,
    CheckpointPayload, NoemaCognitiveCheckpoint,
};
pub use identity::{
    derive_field_root_id, FieldRootKeystore, NoemaKeypair, RootCertParams, DEFAULT_PRIME_LOCUS_ID,
    DEFAULT_ROOT_CERT_VALIDITY_DAYS, NOEMA_ROOT_IDENTITY_FILENAME,
};
pub use lineage::{
    delegate_child_locus, sign_sovereignty_lease, verify_lineage_chain, verify_sovereignty_lease,
    ChildDelegationRequest, LeaseVerificationPolicy, SovereigntyLeaseParams, VerifiedLineage,
    VerifiedSovereigntyLease,
};
pub use ratchet::{
    compute_handshake_transcript_hash, verify_and_decrypt_with_key, HandshakeAcceptConfig,
    HandshakeInitConfig, NoemaRatchetSession, NoemaSessionInitiator, NoemaSessionResponder,
    DEFAULT_DH_RATCHET_INTERVAL,
};
pub use selftest::{run_cipher_selftest, AttackCheckOutcome, NoemaCipherSelfTestReport};

/// Fills `buf` from the operating system CSPRNG (`OsRng`), failing closed on error.
pub(crate) fn fill_os_random(buf: &mut [u8]) -> Result<(), CoreError> {
    use chacha20poly1305::aead::rand_core::RngCore;
    use chacha20poly1305::aead::OsRng;
    OsRng
        .try_fill_bytes(buf)
        .map_err(|err| CoreError::NoemaCrypto(format!("OS CSPRNG failure: {err}")))
}

/// Encodes raw bytes using canonical RFC 4648 URL-safe base64 without padding.
pub(crate) fn b64_encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes canonical URL-safe no-pad base64 (failing closed on malformed encodings).
pub(crate) fn b64_decode(field: &str, encoded: &str) -> Result<Vec<u8>, CoreError> {
    if encoded.is_empty() {
        return Err(CoreError::NoemaCrypto(format!(
            "NOEMA base64 field '{field}' must not be empty"
        )));
    }
    URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|err| CoreError::NoemaCrypto(format!("invalid base64url in '{field}': {err}")))
}

/// Decodes canonical URL-safe no-pad base64 into an exact fixed-size byte array.
pub(crate) fn b64_decode_fixed<const N: usize>(
    field: &str,
    encoded: &str,
) -> Result<[u8; N], CoreError> {
    let raw = b64_decode(field, encoded)?;
    let len = raw.len();
    raw.try_into().map_err(|_| {
        CoreError::NoemaCrypto(format!(
            "NOEMA field '{field}' decoded to {len} bytes, expected {N} bytes"
        ))
    })
}

/// Parses an RFC 3339 timestamp strictly into UTC.
pub(crate) fn parse_rfc3339_utc(field: &str, raw: &str) -> Result<DateTime<Utc>, CoreError> {
    DateTime::parse_from_rfc3339(raw.trim())
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| {
            CoreError::NoemaLineage(format!(
                "invalid RFC 3339 timestamp in '{field}' ('{raw}'): {err}"
            ))
        })
}

/// Verifies an Ed25519 signature encoded as URL-safe no-pad base64.
pub(crate) fn verify_ed25519_sig(
    pk_bytes: &[u8; 32],
    message: &[u8],
    sig_b64: &str,
    context: &str,
) -> Result<(), CoreError> {
    let verifying_key = VerifyingKey::from_bytes(pk_bytes).map_err(|err| {
        CoreError::NoemaCrypto(format!("invalid Ed25519 public key ({context}): {err}"))
    })?;
    let sig_bytes: [u8; 64] = b64_decode_fixed("signatureB64", sig_b64)?;
    let signature = Signature::from_bytes(&sig_bytes);
    verifying_key.verify(message, &signature).map_err(|err| {
        CoreError::NoemaLineage(format!("Ed25519 verification failed ({context}): {err}"))
    })
}

/// Constant-time check for an all-zero buffer (RFC 7748 contributory X25519 guard).
pub(crate) fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |acc, &b| acc | b) == 0
}

/// Generates a random lowercase hexadecimal identifier with `prefix`.
pub(crate) fn random_hex_id(prefix: &str, byte_len: usize) -> Result<String, CoreError> {
    let mut raw = vec![0u8; byte_len];
    fill_os_random(&mut raw)?;
    let mut out = String::with_capacity(prefix.len() + byte_len * 2);
    out.push_str(prefix);
    for byte in raw {
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}
