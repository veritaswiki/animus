//! Mutual ephemeral X25519 + Ed25519 NSRP handshake with offline lineage
//! verification and reserved post-quantum hybrid KEM mixing (`hybrid_pq_kem_slot`).

use std::fmt;

use animus_protocol::security::sha256_hex;
use animus_protocol::{
    is_hex_64, LocusLineageCert, NoemaHandshakeAck, NoemaHandshakeInit, NOEMA_CIPHER_PROTOCOL,
};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::noema::identity::NoemaKeypair;
use crate::noema::lineage::verify_lineage_chain;
use crate::noema::ratchet::{
    decode_x25519_pk, generate_ephemeral_x25519, x25519_dh, NoemaRatchetSession,
    SessionBootstrapParts,
};
use crate::noema::{b64_encode, fill_os_random, random_hex_id, verify_ed25519_sig};

const HKDF_INFO_ROOT_I2R: &[u8] = b"noema-cipher/v1/root-init-to-resp";
const HKDF_INFO_ROOT_R2I: &[u8] = b"noema-cipher/v1/root-resp-to-init";
const HKDF_INFO_CHAIN_I2R: &[u8] = b"noema-cipher/v1/chain-init-to-resp";
const HKDF_INFO_CHAIN_R2I: &[u8] = b"noema-cipher/v1/chain-resp-to-init";

/// Post-quantum hybrid KEM provider abstraction (CNSA 2.0 transition slot).
///
/// Allows plugging ML-KEM-768 / ML-KEM-1024 alongside ephemeral X25519 without
/// breaking the wire protocol or handshake state machine.
pub trait HybridKemProvider: Send + Sync {
    /// Canonical algorithm identifier placed in `hybrid_pq_kem_slot`.
    fn algorithm_id(&self) -> &'static str;

    /// Encapsulates a shared secret to the peer's PQ public payload, returning `(ciphertext, shared_secret)`.
    fn encapsulate(&self, peer_pk: &[u8]) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CoreError>;

    /// Decapsulates a peer PQ ciphertext using the local secret key, returning `shared_secret`.
    fn decapsulate(
        &self,
        secret_key: &[u8],
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CoreError>;
}

/// Default v1 reserved-slot provider maintaining full backwards compatibility with `noema-cipher/v1`.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReservedSlotKem;

impl HybridKemProvider for ReservedSlotKem {
    fn algorithm_id(&self) -> &'static str {
        "reserved-ml-kem-768-slot/v1"
    }

    fn encapsulate(&self, peer_pk: &[u8]) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CoreError> {
        let digest = Sha256::digest(peer_pk);
        Ok((Vec::new(), Zeroizing::new(digest.to_vec())))
    }

    fn decapsulate(
        &self,
        _secret_key: &[u8],
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        let digest = Sha256::digest(ciphertext);
        Ok(Zeroizing::new(digest.to_vec()))
    }
}

/// Computes the canonical NSRP handshake transcript digest shared between
/// initiator and responder (`SHA-256(init.canonical_signing_string() || "\n" || resp_eph_pk_b64)`).
pub fn compute_handshake_transcript_hash(
    init: &NoemaHandshakeInit,
    responder_ephemeral_pk_b64: &str,
) -> String {
    let transcript = format!(
        "{}\n{}",
        init.canonical_signing_string(),
        responder_ephemeral_pk_b64
    );
    sha256_hex(transcript.as_bytes())
}

/// Configuration for initiating a mutual NSRP handshake (`initiate_handshake`).
#[derive(Debug, Clone)]
pub struct HandshakeInitConfig<'a> {
    pub local_lineage_chain: Vec<LocusLineageCert>,
    pub responder_locus_id: &'a str,
    pub session_id: Option<&'a str>,
    pub fencing_epoch: u64,
    pub cognitive_prefix_hash: &'a str,
    pub hybrid_pq_kem_slot: Option<&'a str>,
    pub root_ed25519_pk: [u8; 32],
    pub min_revocation_epoch: u64,
    pub now_rfc3339: &'a str,
}

/// Configuration for accepting an incoming NSRP handshake (`accept_handshake`).
#[derive(Debug, Clone)]
pub struct HandshakeAcceptConfig<'a> {
    pub local_lineage_chain: Vec<LocusLineageCert>,
    pub expected_field_root_id: &'a str,
    pub root_ed25519_pk: [u8; 32],
    pub min_revocation_epoch: u64,
    pub min_fencing_epoch: u64,
    pub expected_cognitive_prefix_hash: &'a str,
    pub hybrid_pq_kem_slot: Option<&'a str>,
    pub now_rfc3339: &'a str,
}

/// Stateful NSRP handshake initiator holding the ephemeral X25519 secret until
/// [`Self::complete_handshake`] consumes it and produces a [`NoemaRatchetSession`].
pub struct NoemaSessionInitiator {
    init: NoemaHandshakeInit,
    ephemeral_secret: Zeroizing<[u8; 32]>,
    ephemeral_public: [u8; 32],
    root_ed25519_pk: [u8; 32],
    min_revocation_epoch: u64,
}

impl fmt::Debug for NoemaSessionInitiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoemaSessionInitiator")
            .field("session_id", &self.init.session_id)
            .field("initiator_locus_id", &self.init.initiator_locus_id)
            .field("responder_locus_id", &self.init.responder_locus_id)
            .field("ephemeral_secret", &"[REDACTED]")
            .finish()
    }
}

impl NoemaSessionInitiator {
    /// Initiates a mutual ephemeral X25519 + Ed25519 NSRP handshake after verifying
    /// the local lineage chain offline.
    pub fn initiate_handshake(
        local_keypair: &NoemaKeypair,
        cfg: HandshakeInitConfig<'_>,
    ) -> Result<(Self, NoemaHandshakeInit), CoreError> {
        let responder_id = cfg.responder_locus_id.trim();
        if responder_id.is_empty() {
            return Err(CoreError::NoemaCipherRejected(
                "handshake responder_locus_id must not be empty".to_string(),
            ));
        }
        if !is_hex_64(cfg.cognitive_prefix_hash) {
            return Err(CoreError::NoemaCipherRejected(
                "handshake cognitive_prefix_hash must be a 64-character hex digest".to_string(),
            ));
        }
        let Some(root_cert) = cfg.local_lineage_chain.first() else {
            return Err(CoreError::NoemaLineage(
                "initiator lineage chain must not be empty".to_string(),
            ));
        };
        let field_root_id = root_cert.field_root_id.clone();

        let verified_local = verify_lineage_chain(
            &cfg.local_lineage_chain,
            &field_root_id,
            &cfg.root_ed25519_pk,
            cfg.min_revocation_epoch,
            cfg.now_rfc3339,
        )?;
        if local_keypair.ed25519_public_key_bytes() != verified_local.leaf_ed25519_pk {
            return Err(CoreError::NoemaLineage(
                "initiator keypair does not match local lineage chain leaf key".to_string(),
            ));
        }

        let (eph_sk, eph_pk) = generate_ephemeral_x25519()?;
        let mut nonce = [0u8; 16];
        fill_os_random(&mut nonce)?;

        let session_id = match cfg.session_id {
            Some(explicit) if !explicit.trim().is_empty() => explicit.trim().to_string(),
            _ => random_hex_id("nsrp-sess-", 12)?,
        };

        let mut init = NoemaHandshakeInit {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id,
            field_root_id,
            initiator_locus_id: verified_local.leaf_locus_id,
            responder_locus_id: responder_id.to_string(),
            fencing_epoch: cfg.fencing_epoch,
            cognitive_prefix_hash: cfg.cognitive_prefix_hash.to_string(),
            ephemeral_x25519_pk_b64: b64_encode(&eph_pk),
            hybrid_pq_kem_slot: cfg.hybrid_pq_kem_slot.map(ToString::to_string),
            initiator_lineage_chain: cfg.local_lineage_chain,
            nonce_b64: b64_encode(&nonce),
            signature_b64: String::new(),
        };
        init.signature_b64 = local_keypair.sign_b64(init.canonical_signing_string().as_bytes());
        init.validate_header()
            .map_err(CoreError::NoemaCipherRejected)?;

        let state = Self {
            init: init.clone(),
            ephemeral_secret: eph_sk,
            ephemeral_public: eph_pk,
            root_ed25519_pk: cfg.root_ed25519_pk,
            min_revocation_epoch: cfg.min_revocation_epoch,
        };
        Ok((state, init))
    }

    /// Completes the NSRP handshake upon receiving the responder's signed [`NoemaHandshakeAck`].
    pub fn complete_handshake(
        self,
        ack: &NoemaHandshakeAck,
        now_rfc3339: &str,
    ) -> Result<NoemaRatchetSession, CoreError> {
        ack.validate_header()
            .map_err(CoreError::NoemaCipherRejected)?;
        if ack.session_id != self.init.session_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "handshake ack sessionId '{}' does not match '{}'",
                ack.session_id, self.init.session_id
            )));
        }
        if ack.field_root_id != self.init.field_root_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "handshake ack fieldRootId '{}' does not match '{}'",
                ack.field_root_id, self.init.field_root_id
            )));
        }
        if ack.initiator_locus_id != self.init.initiator_locus_id
            || ack.responder_locus_id != self.init.responder_locus_id
        {
            return Err(CoreError::NoemaCipherRejected(
                "handshake ack locus IDs do not match initiated session peers".to_string(),
            ));
        }
        if ack.fencing_epoch < self.init.fencing_epoch {
            return Err(CoreError::NoemaCipherRejected(format!(
                "handshake ack fencingEpoch {} regressed below initiator epoch {}",
                ack.fencing_epoch, self.init.fencing_epoch
            )));
        }
        if ack.cognitive_prefix_hash != self.init.cognitive_prefix_hash {
            return Err(CoreError::NoemaCipherRejected(
                "handshake ack cognitivePrefixHash drift detected".to_string(),
            ));
        }

        let expected_transcript =
            compute_handshake_transcript_hash(&self.init, &ack.ephemeral_x25519_pk_b64);
        if ack.transcript_hash_hex != expected_transcript {
            return Err(CoreError::NoemaCipherRejected(
                "handshake ack transcriptHashHex mismatch".to_string(),
            ));
        }

        let verified_peer = verify_lineage_chain(
            &ack.responder_lineage_chain,
            &self.init.field_root_id,
            &self.root_ed25519_pk,
            self.min_revocation_epoch,
            now_rfc3339,
        )?;
        if verified_peer.leaf_locus_id != ack.responder_locus_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "responder lineage leaf '{}' does not match ack responderLocusId '{}'",
                verified_peer.leaf_locus_id, ack.responder_locus_id
            )));
        }
        verify_ed25519_sig(
            &verified_peer.leaf_ed25519_pk,
            ack.canonical_signing_string().as_bytes(),
            &ack.signature_b64,
            "NoemaHandshakeAck",
        )?;

        let peer_eph_pk = decode_x25519_pk("ephemeralX25519PkB64", &ack.ephemeral_x25519_pk_b64)?;
        let dh_shared = x25519_dh(&self.ephemeral_secret, &peer_eph_pk)?;
        let keys = derive_initial_session_keys(&dh_shared, &self.init, ack)?;

        Ok(NoemaRatchetSession::from_bootstrap(SessionBootstrapParts {
            session_id: self.init.session_id,
            field_root_id: self.init.field_root_id,
            local_locus_id: self.init.initiator_locus_id,
            peer_locus_id: self.init.responder_locus_id,
            send_root_key: keys.i2r_root,
            recv_root_key: keys.r2i_root,
            send_chain_key: keys.i2r_chain,
            recv_chain_key: keys.r2i_chain,
            local_dh_secret: self.ephemeral_secret,
            local_dh_public: self.ephemeral_public,
            remote_dh_public: peer_eph_pk,
        }))
    }
}

/// Stateless NSRP handshake responder entrypoint.
pub struct NoemaSessionResponder;

impl NoemaSessionResponder {
    /// Verifies an incoming [`NoemaHandshakeInit`] offline, produces a signed
    /// [`NoemaHandshakeAck`], and establishes the responder [`NoemaRatchetSession`].
    pub fn accept_handshake(
        init: &NoemaHandshakeInit,
        local_keypair: &NoemaKeypair,
        cfg: HandshakeAcceptConfig<'_>,
    ) -> Result<(NoemaRatchetSession, NoemaHandshakeAck), CoreError> {
        init.validate_header()
            .map_err(CoreError::NoemaCipherRejected)?;
        if !is_hex_64(cfg.expected_cognitive_prefix_hash) {
            return Err(CoreError::NoemaCipherRejected(
                "expected_cognitive_prefix_hash must be a 64-character hex digest".to_string(),
            ));
        }
        if init.field_root_id != cfg.expected_field_root_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "handshake init fieldRootId '{}' does not match expected '{}'",
                init.field_root_id, cfg.expected_field_root_id
            )));
        }
        if init.fencing_epoch < cfg.min_fencing_epoch {
            return Err(CoreError::NoemaCipherRejected(format!(
                "handshake init fencingEpoch {} is below min_fencing_epoch {}",
                init.fencing_epoch, cfg.min_fencing_epoch
            )));
        }
        if init.cognitive_prefix_hash != cfg.expected_cognitive_prefix_hash {
            return Err(CoreError::NoemaCipherRejected(
                "handshake init cognitivePrefixHash does not match local cognitive prefix"
                    .to_string(),
            ));
        }

        let verified_local = verify_lineage_chain(
            &cfg.local_lineage_chain,
            cfg.expected_field_root_id,
            &cfg.root_ed25519_pk,
            cfg.min_revocation_epoch,
            cfg.now_rfc3339,
        )?;
        if local_keypair.ed25519_public_key_bytes() != verified_local.leaf_ed25519_pk {
            return Err(CoreError::NoemaLineage(
                "responder keypair does not match local lineage chain leaf key".to_string(),
            ));
        }
        if verified_local.leaf_locus_id != init.responder_locus_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "handshake init targeted responder '{}' but local locus is '{}'",
                init.responder_locus_id, verified_local.leaf_locus_id
            )));
        }

        let verified_peer = verify_lineage_chain(
            &init.initiator_lineage_chain,
            cfg.expected_field_root_id,
            &cfg.root_ed25519_pk,
            cfg.min_revocation_epoch,
            cfg.now_rfc3339,
        )?;
        if verified_peer.leaf_locus_id != init.initiator_locus_id {
            return Err(CoreError::NoemaCipherRejected(format!(
                "initiator lineage leaf '{}' does not match init initiatorLocusId '{}'",
                verified_peer.leaf_locus_id, init.initiator_locus_id
            )));
        }
        verify_ed25519_sig(
            &verified_peer.leaf_ed25519_pk,
            init.canonical_signing_string().as_bytes(),
            &init.signature_b64,
            "NoemaHandshakeInit",
        )?;

        let peer_eph_pk = decode_x25519_pk("ephemeralX25519PkB64", &init.ephemeral_x25519_pk_b64)?;
        let (resp_eph_sk, resp_eph_pk) = generate_ephemeral_x25519()?;
        let resp_eph_pk_b64 = b64_encode(&resp_eph_pk);
        let transcript_hash_hex = compute_handshake_transcript_hash(init, &resp_eph_pk_b64);

        let mut ack = NoemaHandshakeAck {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id: init.session_id.clone(),
            field_root_id: init.field_root_id.clone(),
            responder_locus_id: verified_local.leaf_locus_id,
            initiator_locus_id: init.initiator_locus_id.clone(),
            fencing_epoch: init.fencing_epoch,
            cognitive_prefix_hash: init.cognitive_prefix_hash.clone(),
            ephemeral_x25519_pk_b64: resp_eph_pk_b64,
            hybrid_pq_kem_slot: cfg.hybrid_pq_kem_slot.map(ToString::to_string),
            responder_lineage_chain: cfg.local_lineage_chain,
            transcript_hash_hex,
            signature_b64: String::new(),
        };
        ack.signature_b64 = local_keypair.sign_b64(ack.canonical_signing_string().as_bytes());
        ack.validate_header()
            .map_err(CoreError::NoemaCipherRejected)?;

        let dh_shared = x25519_dh(&resp_eph_sk, &peer_eph_pk)?;
        let keys = derive_initial_session_keys(&dh_shared, init, &ack)?;

        let session = NoemaRatchetSession::from_bootstrap(SessionBootstrapParts {
            session_id: init.session_id.clone(),
            field_root_id: init.field_root_id.clone(),
            local_locus_id: ack.responder_locus_id.clone(),
            peer_locus_id: init.initiator_locus_id.clone(),
            send_root_key: keys.r2i_root,
            recv_root_key: keys.i2r_root,
            send_chain_key: keys.r2i_chain,
            recv_chain_key: keys.i2r_chain,
            local_dh_secret: resp_eph_sk,
            local_dh_public: resp_eph_pk,
            remote_dh_public: peer_eph_pk,
        });
        Ok((session, ack))
    }
}

struct InitialSessionKeys {
    i2r_root: Zeroizing<[u8; 32]>,
    r2i_root: Zeroizing<[u8; 32]>,
    i2r_chain: Zeroizing<[u8; 32]>,
    r2i_chain: Zeroizing<[u8; 32]>,
}

fn derive_initial_session_keys(
    dh_shared: &Zeroizing<[u8; 32]>,
    init: &NoemaHandshakeInit,
    ack: &NoemaHandshakeAck,
) -> Result<InitialSessionKeys, CoreError> {
    let full_transcript = format!(
        "{}\n{}",
        init.canonical_signing_string(),
        ack.canonical_signing_string()
    );
    let salt_hex = sha256_hex(full_transcript.as_bytes());

    let mut pq_hasher = Sha256::new();
    pq_hasher.update(b"noema-pq-kem-slot-v1\n");
    pq_hasher.update(init.hybrid_pq_kem_slot.as_deref().unwrap_or("").as_bytes());
    pq_hasher.update(b"\n");
    pq_hasher.update(ack.hybrid_pq_kem_slot.as_deref().unwrap_or("").as_bytes());
    let pq_digest = pq_hasher.finalize();

    let mut ikm = Zeroizing::new([0u8; 64]);
    let (ikm_dh, ikm_pq) = ikm.split_at_mut(32);
    ikm_dh.copy_from_slice(&**dh_shared);
    ikm_pq.copy_from_slice(&pq_digest);

    let hk = Hkdf::<Sha256>::new(Some(salt_hex.as_bytes()), &*ikm);
    let i2r_root = hkdf_expand_32(&hk, HKDF_INFO_ROOT_I2R)?;
    let r2i_root = hkdf_expand_32(&hk, HKDF_INFO_ROOT_R2I)?;
    let i2r_chain = hkdf_expand_32(&hk, HKDF_INFO_CHAIN_I2R)?;
    let r2i_chain = hkdf_expand_32(&hk, HKDF_INFO_CHAIN_R2I)?;
    Ok(InitialSessionKeys {
        i2r_root,
        r2i_root,
        i2r_chain,
        r2i_chain,
    })
}

fn hkdf_expand_32(hk: &Hkdf<Sha256>, info: &[u8]) -> Result<Zeroizing<[u8; 32]>, CoreError> {
    let mut out = Zeroizing::new([0u8; 32]);
    hk.expand(info, &mut *out)
        .map_err(|err| CoreError::NoemaCrypto(format!("HKDF-SHA256 expand failure: {err}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_pq_kem_slot_mutation_changes_derived_session_keys() {
        let dh_shared = Zeroizing::new([0x5au8; 32]);
        let prefix = sha256_hex(b"pq-slot-prefix");
        let base_init = NoemaHandshakeInit {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id: "nsrp-pq-test-01".to_string(),
            field_root_id: "noema-field-0123456789abcdef".to_string(),
            initiator_locus_id: "locus-prime-01".to_string(),
            responder_locus_id: "locus-shadow-01".to_string(),
            fencing_epoch: 5,
            cognitive_prefix_hash: prefix.clone(),
            ephemeral_x25519_pk_b64: b64_encode(&[0x11u8; 32]),
            hybrid_pq_kem_slot: Some("ml-kem-768-slot-a".to_string()),
            initiator_lineage_chain: Vec::new(),
            nonce_b64: b64_encode(&[0x22u8; 16]),
            signature_b64: b64_encode(&[0x33u8; 64]),
        };
        let base_ack = NoemaHandshakeAck {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id: base_init.session_id.clone(),
            field_root_id: base_init.field_root_id.clone(),
            responder_locus_id: base_init.responder_locus_id.clone(),
            initiator_locus_id: base_init.initiator_locus_id.clone(),
            fencing_epoch: 5,
            cognitive_prefix_hash: prefix,
            ephemeral_x25519_pk_b64: b64_encode(&[0x44u8; 32]),
            hybrid_pq_kem_slot: Some("ml-kem-768-slot-a".to_string()),
            responder_lineage_chain: Vec::new(),
            transcript_hash_hex: sha256_hex(b"transcript"),
            signature_b64: b64_encode(&[0x55u8; 64]),
        };

        let keys_a = derive_initial_session_keys(&dh_shared, &base_init, &base_ack).unwrap();

        let mut alt_init = base_init.clone();
        alt_init.hybrid_pq_kem_slot = Some("ml-kem-1024-slot-b".to_string());
        let keys_b = derive_initial_session_keys(&dh_shared, &alt_init, &base_ack).unwrap();

        let mut none_ack = base_ack.clone();
        none_ack.hybrid_pq_kem_slot = None;
        let keys_c = derive_initial_session_keys(&dh_shared, &base_init, &none_ack).unwrap();

        assert_ne!(*keys_a.i2r_root, *keys_b.i2r_root);
        assert_ne!(*keys_a.r2i_root, *keys_b.r2i_root);
        assert_ne!(*keys_a.i2r_chain, *keys_b.i2r_chain);
        assert_ne!(*keys_a.r2i_chain, *keys_b.r2i_chain);
        assert_ne!(*keys_a.i2r_root, *keys_c.i2r_root);
        assert_ne!(*keys_a.i2r_chain, *keys_c.i2r_chain);
    }
}
