use std::fmt;

use animus_protocol::{
    is_hex_64, NoemaSealedEnvelope, NOEMA_AEAD_NONCE_BYTES, NOEMA_CIPHER_PROTOCOL,
};
use chrono::Utc;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::noema::{b64_decode, b64_decode_fixed, b64_encode, random_hex_id};

mod crypto;
#[cfg(test)]
mod ratchet_test;

pub use crate::noema::handshake::{
    compute_handshake_transcript_hash, HandshakeAcceptConfig, HandshakeInitConfig,
    NoemaSessionInitiator, NoemaSessionResponder,
};
pub use crypto::verify_and_decrypt_with_key;
pub(crate) use crypto::{decode_x25519_pk, generate_ephemeral_x25519, x25519_dh};

use crypto::{
    aead_decrypt, aead_encrypt, bound_aad_canonical, classify_aead_failure, kdf_chain, kdf_root,
    SecretKey32,
};

pub const DEFAULT_DH_RATCHET_INTERVAL: u64 = 16;

const MAX_RATCHET_STEP_SKIP: u64 = 64;

struct DhOpenOutcome {
    plaintext: Vec<u8>,
    next_root: SecretKey32,
    next_chain: SecretKey32,
}

pub(crate) struct SessionBootstrapParts {
    pub session_id: String,
    pub field_root_id: String,
    pub local_locus_id: String,
    pub peer_locus_id: String,
    pub send_root_key: Zeroizing<[u8; 32]>,
    pub recv_root_key: Zeroizing<[u8; 32]>,
    pub send_chain_key: Zeroizing<[u8; 32]>,
    pub recv_chain_key: Zeroizing<[u8; 32]>,
    pub local_dh_secret: Zeroizing<[u8; 32]>,
    pub local_dh_public: [u8; 32],
    pub remote_dh_public: [u8; 32],
}

pub struct NoemaRatchetSession {
    session_id: String,
    field_root_id: String,
    local_locus_id: String,
    peer_locus_id: String,
    send_root_key: Zeroizing<[u8; 32]>,
    recv_root_key: Zeroizing<[u8; 32]>,
    send_chain_key: Zeroizing<[u8; 32]>,
    recv_chain_key: Zeroizing<[u8; 32]>,
    local_dh_secret: Zeroizing<[u8; 32]>,
    prev_local_dh_secret: Option<Zeroizing<[u8; 32]>>,
    local_dh_public: [u8; 32],
    remote_dh_public: [u8; 32],
    send_ratchet_step: u64,
    last_recv_ratchet_step: u64,
    msgs_since_dh_ratchet: u64,
    dh_ratchet_interval: u64,
    force_next_dh_ratchet: bool,
    send_dh_ratchet_count: u64,
    recv_dh_ratchet_count: u64,
}

impl fmt::Debug for NoemaRatchetSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoemaRatchetSession")
            .field("session_id", &self.session_id)
            .field("field_root_id", &self.field_root_id)
            .field("local_locus_id", &self.local_locus_id)
            .field("peer_locus_id", &self.peer_locus_id)
            .field("send_ratchet_step", &self.send_ratchet_step)
            .field("last_recv_ratchet_step", &self.last_recv_ratchet_step)
            .field("send_dh_ratchet_count", &self.send_dh_ratchet_count)
            .field("recv_dh_ratchet_count", &self.recv_dh_ratchet_count)
            .field("keys", &"[REDACTED]")
            .finish()
    }
}

impl NoemaRatchetSession {
    pub(crate) fn from_bootstrap(parts: SessionBootstrapParts) -> Self {
        Self {
            session_id: parts.session_id,
            field_root_id: parts.field_root_id,
            local_locus_id: parts.local_locus_id,
            peer_locus_id: parts.peer_locus_id,
            send_root_key: parts.send_root_key,
            recv_root_key: parts.recv_root_key,
            send_chain_key: parts.send_chain_key,
            recv_chain_key: parts.recv_chain_key,
            local_dh_secret: parts.local_dh_secret,
            prev_local_dh_secret: None,
            local_dh_public: parts.local_dh_public,
            remote_dh_public: parts.remote_dh_public,
            send_ratchet_step: 0,
            last_recv_ratchet_step: 0,
            msgs_since_dh_ratchet: 0,
            dh_ratchet_interval: DEFAULT_DH_RATCHET_INTERVAL,
            force_next_dh_ratchet: false,
            send_dh_ratchet_count: 0,
            recv_dh_ratchet_count: 0,
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn field_root_id(&self) -> &str {
        &self.field_root_id
    }

    pub fn local_locus_id(&self) -> &str {
        &self.local_locus_id
    }

    pub fn peer_locus_id(&self) -> &str {
        &self.peer_locus_id
    }

    pub fn send_ratchet_step(&self) -> u64 {
        self.send_ratchet_step
    }

    pub fn recv_ratchet_step(&self) -> u64 {
        self.last_recv_ratchet_step
    }

    pub fn send_dh_ratchet_count(&self) -> u64 {
        self.send_dh_ratchet_count
    }

    pub fn recv_dh_ratchet_count(&self) -> u64 {
        self.recv_dh_ratchet_count
    }

    pub fn dh_ratchet_interval(&self) -> u64 {
        self.dh_ratchet_interval
    }

    pub fn set_dh_ratchet_interval(&mut self, interval: u64) {
        self.dh_ratchet_interval = interval.max(1);
    }

    pub fn trigger_dh_ratchet(&mut self) {
        self.force_next_dh_ratchet = true;
    }

    pub fn session_key_fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"noema-session-fp-v1\n");
        let (first, second) = if self.local_locus_id <= self.peer_locus_id {
            (&*self.send_root_key, &*self.recv_root_key)
        } else {
            (&*self.recv_root_key, &*self.send_root_key)
        };
        hasher.update(first);
        hasher.update(second);
        let digest = hasher.finalize();
        let mut out = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }

    pub fn seal(
        &mut self,
        plaintext: &[u8],
        cognitive_prefix_hash: &str,
        task_lineage_hash: &str,
        fencing_epoch: u64,
    ) -> Result<NoemaSealedEnvelope, CoreError> {
        if !is_hex_64(cognitive_prefix_hash) {
            return Err(CoreError::NoemaCipherRejected(
                "seal requires a 64-character hex cognitive_prefix_hash".to_string(),
            ));
        }
        if task_lineage_hash.trim().is_empty() {
            return Err(CoreError::NoemaCipherRejected(
                "seal requires a non-empty task_lineage_hash".to_string(),
            ));
        }

        let next_step = self.send_ratchet_step.checked_add(1).ok_or_else(|| {
            CoreError::NoemaCipherRejected("send ratchet_step overflow".to_string())
        })?;

        let should_dh_ratchet = self.force_next_dh_ratchet
            || (self.dh_ratchet_interval > 0
                && self.msgs_since_dh_ratchet >= self.dh_ratchet_interval);

        let mut cand_send_root = self.send_root_key.clone();
        let mut cand_send_chain = self.send_chain_key.clone();
        let mut new_dh_pair: Option<(Zeroizing<[u8; 32]>, [u8; 32])> = None;
        let mut dh_ratchet_pk_b64: Option<String> = None;

        if should_dh_ratchet {
            let (fresh_sk, fresh_pk) = generate_ephemeral_x25519()?;
            let dh_out = x25519_dh(&fresh_sk, &self.remote_dh_public)?;
            let (next_root, next_chain) = kdf_root(&cand_send_root, &dh_out)?;
            cand_send_root = next_root;
            cand_send_chain = next_chain;
            dh_ratchet_pk_b64 = Some(b64_encode(&fresh_pk));
            new_dh_pair = Some((fresh_sk, fresh_pk));
        }

        let step_keys = kdf_chain(&cand_send_chain, next_step)?;
        let envelope_id = random_hex_id("env-noema-", 10)?;

        let mut envelope = NoemaSealedEnvelope {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            envelope_id,
            field_root_id: self.field_root_id.clone(),
            session_id: self.session_id.clone(),
            sender_locus_id: self.local_locus_id.clone(),
            receiver_locus_id: self.peer_locus_id.clone(),
            fencing_epoch,
            ratchet_step: next_step,
            dh_ratchet_pk_b64,
            cognitive_prefix_hash: cognitive_prefix_hash.to_string(),
            task_lineage_hash: task_lineage_hash.to_string(),
            nonce_b64: b64_encode(&step_keys.nonce),
            ciphertext_b64: String::new(),
            aad_digest_hex: String::new(),
            sent_at: Utc::now().to_rfc3339(),
        };
        let aad_canonical = envelope.compute_aad_canonical();
        envelope.aad_digest_hex = envelope.compute_aad_digest_hex();

        let ciphertext = aead_encrypt(
            &step_keys.msg_key,
            &step_keys.nonce,
            plaintext,
            aad_canonical.as_bytes(),
        )?;
        envelope.ciphertext_b64 = b64_encode(&ciphertext);

        if let Some((fresh_sk, fresh_pk)) = new_dh_pair {
            let old_sk = std::mem::replace(&mut self.local_dh_secret, fresh_sk);
            self.prev_local_dh_secret = Some(old_sk);
            self.local_dh_public = fresh_pk;
            self.send_root_key = cand_send_root;
            self.msgs_since_dh_ratchet = 1;
            self.force_next_dh_ratchet = false;
            self.send_dh_ratchet_count = self.send_dh_ratchet_count.saturating_add(1);
        } else {
            self.msgs_since_dh_ratchet = self.msgs_since_dh_ratchet.saturating_add(1);
        }
        self.send_chain_key = step_keys.next_chain;
        self.send_ratchet_step = next_step;

        Ok(envelope)
    }

    pub fn open(
        &mut self,
        envelope: &NoemaSealedEnvelope,
        expected_cognitive_prefix_hash: &str,
        min_fencing_epoch: u64,
    ) -> Result<Vec<u8>, CoreError> {
        self.validate_open_envelope(envelope, expected_cognitive_prefix_hash, min_fencing_epoch)?;

        let nonce_bytes: [u8; NOEMA_AEAD_NONCE_BYTES] =
            b64_decode_fixed("nonceB64", &envelope.nonce_b64)?;
        let ciphertext = b64_decode("ciphertextB64", &envelope.ciphertext_b64)?;
        let bound_aad = bound_aad_canonical(envelope, expected_cognitive_prefix_hash);

        if let Some(ref peer_dh_b64) = envelope.dh_ratchet_pk_b64 {
            let peer_new_pk = decode_x25519_pk("dhRatchetPkB64", peer_dh_b64)?;
            let attempt = self.try_open_with_dh_secret(
                &self.local_dh_secret,
                &peer_new_pk,
                envelope.ratchet_step,
                &nonce_bytes,
                &ciphertext,
                bound_aad.as_bytes(),
            );
            let (outcome, used_current_secret) = match attempt {
                Ok(out) => (out, true),
                Err(primary_err) => match self.prev_local_dh_secret {
                    Some(ref prev_sk) => {
                        let out = self
                            .try_open_with_dh_secret(
                                prev_sk,
                                &peer_new_pk,
                                envelope.ratchet_step,
                                &nonce_bytes,
                                &ciphertext,
                                bound_aad.as_bytes(),
                            )
                            .map_err(|_| {
                                classify_aead_failure(
                                    envelope,
                                    expected_cognitive_prefix_hash,
                                    primary_err,
                                )
                            })?;
                        (out, false)
                    }
                    None => {
                        return Err(classify_aead_failure(
                            envelope,
                            expected_cognitive_prefix_hash,
                            primary_err,
                        ));
                    }
                },
            };

            self.recv_root_key = outcome.next_root;
            self.recv_chain_key = outcome.next_chain;
            self.remote_dh_public = peer_new_pk;
            self.last_recv_ratchet_step = envelope.ratchet_step;
            self.recv_dh_ratchet_count = self.recv_dh_ratchet_count.saturating_add(1);
            if used_current_secret {
                self.prev_local_dh_secret = None;
            }
            return Ok(outcome.plaintext);
        }

        let mut cand_chain = self.recv_chain_key.clone();
        let mut final_msg_key = Zeroizing::new([0u8; 32]);
        let mut expected_nonce = [0u8; NOEMA_AEAD_NONCE_BYTES];
        for step in (self.last_recv_ratchet_step + 1)..=envelope.ratchet_step {
            let step_keys = kdf_chain(&cand_chain, step)?;
            cand_chain = step_keys.next_chain;
            final_msg_key = step_keys.msg_key;
            expected_nonce = step_keys.nonce;
        }
        if nonce_bytes != expected_nonce {
            return Err(CoreError::NoemaCipherRejected(
                "envelope nonce does not match derived ratchet nonce".to_string(),
            ));
        }

        let plaintext = aead_decrypt(
            &final_msg_key,
            &nonce_bytes,
            &ciphertext,
            bound_aad.as_bytes(),
            "ChaCha20-Poly1305 AEAD authentication failed",
        )
        .map_err(|err| classify_aead_failure(envelope, expected_cognitive_prefix_hash, err))?;

        self.recv_chain_key = cand_chain;
        self.last_recv_ratchet_step = envelope.ratchet_step;
        Ok(plaintext)
    }

    fn validate_open_envelope(
        &self,
        envelope: &NoemaSealedEnvelope,
        expected_cognitive_prefix_hash: &str,
        min_fencing_epoch: u64,
    ) -> Result<(), CoreError> {
        envelope
            .validate_envelope_header()
            .map_err(CoreError::NoemaCipherRejected)?;
        if !is_hex_64(expected_cognitive_prefix_hash) {
            return Err(CoreError::NoemaCipherRejected(
                "expected_cognitive_prefix_hash must be a 64-character hex digest".to_string(),
            ));
        }
        if envelope.field_root_id != self.field_root_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "envelope '{}' fieldRootId '{}' does not match session '{}'",
                envelope.envelope_id, envelope.field_root_id, self.field_root_id
            )));
        }
        if envelope.session_id != self.session_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "envelope '{}' sessionId '{}' does not match session '{}'",
                envelope.envelope_id, envelope.session_id, self.session_id
            )));
        }
        if envelope.receiver_locus_id != self.local_locus_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "cross-locus envelope rejected: intended for '{}', received by '{}'",
                envelope.receiver_locus_id, self.local_locus_id
            )));
        }
        if envelope.sender_locus_id != self.peer_locus_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "unexpected sender '{}' (expected peer '{}')",
                envelope.sender_locus_id, self.peer_locus_id
            )));
        }
        if envelope.fencing_epoch < min_fencing_epoch {
            return Err(CoreError::NoemaCipherRejected(format!(
                "stale fencingEpoch {} rejected (minimum required: {min_fencing_epoch})",
                envelope.fencing_epoch
            )));
        }
        if envelope.ratchet_step <= self.last_recv_ratchet_step {
            return Err(CoreError::NoemaCipherRejected(format!(
                "replay detected: ratchet_step {} <= last consumed step {}",
                envelope.ratchet_step, self.last_recv_ratchet_step
            )));
        }
        let step_delta = envelope.ratchet_step - self.last_recv_ratchet_step;
        if step_delta > MAX_RATCHET_STEP_SKIP {
            return Err(CoreError::NoemaCipherRejected(format!(
                "ratchet_step jump {step_delta} exceeds max allowed skip {MAX_RATCHET_STEP_SKIP}"
            )));
        }
        if envelope.aad_digest_hex != envelope.compute_aad_digest_hex() {
            return Err(CoreError::NoemaCipherRejected(format!(
                "tampered aadDigestHex on envelope '{}'",
                envelope.envelope_id
            )));
        }
        Ok(())
    }

    fn try_open_with_dh_secret(
        &self,
        local_sk: &SecretKey32,
        peer_new_pk: &[u8; 32],
        ratchet_step: u64,
        nonce_bytes: &[u8; NOEMA_AEAD_NONCE_BYTES],
        ciphertext: &[u8],
        aad: &[u8],
    ) -> Result<DhOpenOutcome, CoreError> {
        let dh_out = x25519_dh(local_sk, peer_new_pk)?;
        let (cand_root, cand_chain) = kdf_root(&self.recv_root_key, &dh_out)?;
        let step_keys = kdf_chain(&cand_chain, ratchet_step)?;
        if nonce_bytes != &step_keys.nonce {
            return Err(CoreError::NoemaCipherRejected(
                "DH ratchet envelope nonce mismatch".to_string(),
            ));
        }
        let plaintext = aead_decrypt(
            &step_keys.msg_key,
            nonce_bytes,
            ciphertext,
            aad,
            "ChaCha20-Poly1305 AEAD authentication failed on DH ratchet envelope",
        )?;
        Ok(DhOpenOutcome {
            plaintext,
            next_root: cand_root,
            next_chain: step_keys.next_chain,
        })
    }
}
