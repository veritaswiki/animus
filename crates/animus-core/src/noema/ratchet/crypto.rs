use animus_protocol::{is_hex_64, NoemaSealedEnvelope, NOEMA_AEAD_NONCE_BYTES};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::noema::{b64_decode, b64_decode_fixed, fill_os_random, is_all_zero};

const HKDF_INFO_DH_RATCHET: &[u8] = b"noema-dh-ratchet-step";
const HKDF_INFO_CHAIN_STEP: &[u8] = b"noema-ratchet-step";

pub(super) type SecretKey32 = Zeroizing<[u8; 32]>;

pub(super) struct ChainStepKeys {
    pub(super) next_chain: SecretKey32,
    pub(super) msg_key: SecretKey32,
    pub(super) nonce: [u8; NOEMA_AEAD_NONCE_BYTES],
}

pub(super) fn bound_aad_canonical(
    envelope: &NoemaSealedEnvelope,
    expected_cognitive_prefix_hash: &str,
) -> String {
    let mut bound_env = envelope.clone();
    bound_env.cognitive_prefix_hash = expected_cognitive_prefix_hash.to_string();
    bound_env.compute_aad_canonical()
}

pub(super) fn aead_encrypt(
    key: &[u8; 32],
    nonce: &[u8; NOEMA_AEAD_NONCE_BYTES],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CoreError> {
    let cipher = ChaCha20Poly1305::new(key.into());
    cipher
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| {
            CoreError::NoemaCipherRejected("ChaCha20-Poly1305 encryption failed".to_string())
        })
}

pub(super) fn aead_decrypt(
    key: &[u8; 32],
    nonce: &[u8; NOEMA_AEAD_NONCE_BYTES],
    ciphertext: &[u8],
    aad: &[u8],
    err_msg: &str,
) -> Result<Vec<u8>, CoreError> {
    let cipher = ChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CoreError::NoemaCipherRejected(err_msg.to_string()))
}

pub fn verify_and_decrypt_with_key(
    envelope: &NoemaSealedEnvelope,
    aead_key: &[u8; 32],
    expected_receiver_locus_id: &str,
    expected_cognitive_prefix_hash: &str,
    min_fencing_epoch: u64,
) -> Result<Vec<u8>, CoreError> {
    envelope
        .validate_envelope_header()
        .map_err(CoreError::NoemaCipherRejected)?;
    if !is_hex_64(expected_cognitive_prefix_hash) {
        return Err(CoreError::NoemaCipherRejected(
            "expected_cognitive_prefix_hash must be a 64-character hex digest".to_string(),
        ));
    }
    if envelope.receiver_locus_id != expected_receiver_locus_id {
        return Err(CoreError::NoemaCipherRejected(format!(
            "cross-locus envelope rejected: intended for '{}', expected '{expected_receiver_locus_id}'",
            envelope.receiver_locus_id
        )));
    }
    if envelope.fencing_epoch < min_fencing_epoch {
        return Err(CoreError::NoemaCipherRejected(format!(
            "stale fencingEpoch {} rejected (minimum required: {min_fencing_epoch})",
            envelope.fencing_epoch
        )));
    }
    if envelope.aad_digest_hex != envelope.compute_aad_digest_hex() {
        return Err(CoreError::NoemaCipherRejected(format!(
            "tampered aadDigestHex on envelope '{}'",
            envelope.envelope_id
        )));
    }

    let nonce_bytes: [u8; NOEMA_AEAD_NONCE_BYTES] =
        b64_decode_fixed("nonceB64", &envelope.nonce_b64)?;
    let ciphertext = b64_decode("ciphertextB64", &envelope.ciphertext_b64)?;
    let bound_aad = bound_aad_canonical(envelope, expected_cognitive_prefix_hash);

    aead_decrypt(
        aead_key,
        &nonce_bytes,
        &ciphertext,
        bound_aad.as_bytes(),
        "ChaCha20-Poly1305 AEAD authentication failed",
    )
    .map_err(|err| classify_aead_failure(envelope, expected_cognitive_prefix_hash, err))
}

pub(super) fn kdf_root(
    root_key: &SecretKey32,
    dh_out: &SecretKey32,
) -> Result<(SecretKey32, SecretKey32), CoreError> {
    let hk = Hkdf::<Sha256>::new(Some(&**root_key), &**dh_out);
    let mut okm = Zeroizing::new([0u8; 64]);
    hk.expand(HKDF_INFO_DH_RATCHET, &mut *okm)
        .map_err(|err| CoreError::NoemaCrypto(format!("HKDF DH ratchet expand failure: {err}")))?;
    let mut next_root = Zeroizing::new([0u8; 32]);
    let mut next_chain = Zeroizing::new([0u8; 32]);
    let (okm_root, okm_chain) = okm.split_at(32);
    next_root.copy_from_slice(okm_root);
    next_chain.copy_from_slice(okm_chain);
    Ok((next_root, next_chain))
}

pub(super) fn kdf_chain(chain_key: &SecretKey32, step: u64) -> Result<ChainStepKeys, CoreError> {
    let salt = step.to_be_bytes();
    let hk = Hkdf::<Sha256>::new(Some(&salt), &**chain_key);
    let mut okm = Zeroizing::new([0u8; 76]);
    hk.expand(HKDF_INFO_CHAIN_STEP, &mut *okm).map_err(|err| {
        CoreError::NoemaCrypto(format!("HKDF symmetric ratchet expand failure: {err}"))
    })?;
    let mut next_chain = Zeroizing::new([0u8; 32]);
    let mut msg_key = Zeroizing::new([0u8; 32]);
    let mut nonce = [0u8; NOEMA_AEAD_NONCE_BYTES];
    let (okm_chain, okm_rest) = okm.split_at(32);
    let (okm_msg, okm_nonce) = okm_rest.split_at(32);
    next_chain.copy_from_slice(okm_chain);
    msg_key.copy_from_slice(okm_msg);
    nonce.copy_from_slice(okm_nonce);
    Ok(ChainStepKeys {
        next_chain,
        msg_key,
        nonce,
    })
}

pub(crate) fn generate_ephemeral_x25519() -> Result<(Zeroizing<[u8; 32]>, [u8; 32]), CoreError> {
    let mut secret_bytes = Zeroizing::new([0u8; 32]);
    fill_os_random(&mut *secret_bytes)?;
    let static_sk = X25519StaticSecret::from(*secret_bytes);
    let public_pk = *X25519PublicKey::from(&static_sk).as_bytes();
    Ok((secret_bytes, public_pk))
}

pub(crate) fn decode_x25519_pk(field: &str, encoded: &str) -> Result<[u8; 32], CoreError> {
    let pk: [u8; 32] = b64_decode_fixed(field, encoded)?;
    if is_all_zero(&pk) {
        return Err(CoreError::NoemaCrypto(format!(
            "X25519 public key in '{field}' must not be all-zero"
        )));
    }
    Ok(pk)
}

pub(crate) fn x25519_dh(
    local_secret: &Zeroizing<[u8; 32]>,
    peer_public: &[u8; 32],
) -> Result<Zeroizing<[u8; 32]>, CoreError> {
    let sk = X25519StaticSecret::from(**local_secret);
    let pk = X25519PublicKey::from(*peer_public);
    let shared = sk.diffie_hellman(&pk);
    let out = Zeroizing::new(*shared.as_bytes());
    if is_all_zero(&*out) {
        return Err(CoreError::NoemaCrypto(
            "non-contributory all-zero X25519 shared secret rejected".to_string(),
        ));
    }
    Ok(out)
}

pub(super) fn classify_aead_failure(
    envelope: &NoemaSealedEnvelope,
    expected_cognitive_prefix_hash: &str,
    fallback: CoreError,
) -> CoreError {
    if envelope.cognitive_prefix_hash != expected_cognitive_prefix_hash {
        CoreError::NoemaCipherRejected(format!(
            "cognitive_prefix_hash drift rejected by ChaCha20-Poly1305 AEAD (expected '{expected_cognitive_prefix_hash}', envelope '{}')",
            envelope.cognitive_prefix_hash
        ))
    } else {
        fallback
    }
}
