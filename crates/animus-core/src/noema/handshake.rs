mod kdf;
#[cfg(test)]
mod tests;

use std::fmt;

use animus_protocol::{
    is_hex_64, LocusLineageCert, NoemaHandshakeAck, NoemaHandshakeInit, NOEMA_CIPHER_PROTOCOL,
};
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::noema::identity::NoemaKeypair;
use crate::noema::lineage::verify_lineage_chain;
use crate::noema::ratchet::{
    decode_x25519_pk, generate_ephemeral_x25519, x25519_dh, NoemaRatchetSession,
    SessionBootstrapParts,
};
use crate::noema::{b64_encode, fill_os_random, random_hex_id, verify_ed25519_sig};

use kdf::derive_initial_session_keys;
pub use kdf::{compute_handshake_transcript_hash, HybridKemProvider, ReservedSlotKem};

macro_rules! check {
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err(CoreError::NoemaCipherRejected(format!($($arg)+)));
        }
    };
}

fn verify_local_key(
    chain: &[LocusLineageCert],
    trust: (&str, &[u8; 32], u64, &str),
    kp: &NoemaKeypair,
    role: &str,
) -> Result<String, CoreError> {
    let v = verify_lineage_chain(chain, trust.0, trust.1, trust.2, trust.3)?;
    if kp.ed25519_public_key_bytes() != v.leaf_ed25519_pk {
        return Err(CoreError::NoemaLineage(format!(
            "{role} keypair does not match local lineage chain leaf key"
        )));
    }
    Ok(v.leaf_locus_id)
}

fn verify_peer_sig(
    chain: &[LocusLineageCert],
    trust: (&str, &[u8; 32], u64, &str),
    expected_locus: &str,
    signed: (&str, &str, &str, &str),
) -> Result<(), CoreError> {
    let v = verify_lineage_chain(chain, trust.0, trust.1, trust.2, trust.3)?;
    check!(
        v.leaf_locus_id == expected_locus,
        "{} lineage leaf '{}' does not match expected locus '{expected_locus}'",
        signed.2,
        v.leaf_locus_id
    );
    verify_ed25519_sig(&v.leaf_ed25519_pk, signed.0.as_bytes(), signed.1, signed.3)
}

fn bootstrap_ratchet(
    init: &NoemaHandshakeInit,
    ack: &NoemaHandshakeAck,
    local_dh_secret: Zeroizing<[u8; 32]>,
    local_dh_public: [u8; 32],
    remote_dh_public: [u8; 32],
    is_initiator: bool,
) -> Result<NoemaRatchetSession, CoreError> {
    let dh_shared = x25519_dh(&local_dh_secret, &remote_dh_public)?;
    let k = derive_initial_session_keys(&dh_shared, init, ack)?;
    let (local_locus, peer_locus) = if is_initiator {
        (&init.initiator_locus_id, &init.responder_locus_id)
    } else {
        (&ack.responder_locus_id, &init.initiator_locus_id)
    };
    let (send_root_key, recv_root_key, send_chain_key, recv_chain_key) = if is_initiator {
        (k.i2r_root, k.r2i_root, k.i2r_chain, k.r2i_chain)
    } else {
        (k.r2i_root, k.i2r_root, k.r2i_chain, k.i2r_chain)
    };
    Ok(NoemaRatchetSession::from_bootstrap(SessionBootstrapParts {
        session_id: init.session_id.clone(),
        field_root_id: init.field_root_id.clone(),
        local_locus_id: local_locus.clone(),
        peer_locus_id: peer_locus.clone(),
        send_root_key,
        recv_root_key,
        send_chain_key,
        recv_chain_key,
        local_dh_secret,
        local_dh_public,
        remote_dh_public,
    }))
}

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
    pub fn initiate_handshake(
        local_keypair: &NoemaKeypair,
        cfg: HandshakeInitConfig<'_>,
    ) -> Result<(Self, NoemaHandshakeInit), CoreError> {
        let responder_id = cfg.responder_locus_id.trim();
        check!(
            !responder_id.is_empty(),
            "handshake responder_locus_id must not be empty"
        );
        check!(
            is_hex_64(cfg.cognitive_prefix_hash),
            "handshake cognitive_prefix_hash must be a 64-character hex digest"
        );
        let field_root_id = cfg
            .local_lineage_chain
            .first()
            .ok_or_else(|| {
                CoreError::NoemaLineage("initiator lineage chain must not be empty".to_string())
            })?
            .field_root_id
            .clone();
        let trust = (
            &*field_root_id,
            &cfg.root_ed25519_pk,
            cfg.min_revocation_epoch,
            cfg.now_rfc3339,
        );
        let initiator_locus_id =
            verify_local_key(&cfg.local_lineage_chain, trust, local_keypair, "initiator")?;

        let (eph_sk, eph_pk) = generate_ephemeral_x25519()?;
        let mut nonce = [0u8; 16];
        fill_os_random(&mut nonce)?;
        let session_id = match cfg.session_id {
            Some(s) if !s.trim().is_empty() => s.trim().to_string(),
            _ => random_hex_id("nsrp-sess-", 12)?,
        };

        let mut init = NoemaHandshakeInit {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id,
            field_root_id,
            initiator_locus_id,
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

    pub fn complete_handshake(
        self,
        ack: &NoemaHandshakeAck,
        now_rfc3339: &str,
    ) -> Result<NoemaRatchetSession, CoreError> {
        ack.validate_header()
            .map_err(CoreError::NoemaCipherRejected)?;
        check!(
            ack.session_id == self.init.session_id,
            "handshake ack sessionId '{}' does not match '{}'",
            ack.session_id,
            self.init.session_id
        );
        check!(
            ack.field_root_id == self.init.field_root_id,
            "handshake ack fieldRootId '{}' does not match '{}'",
            ack.field_root_id,
            self.init.field_root_id
        );
        check!(
            ack.initiator_locus_id == self.init.initiator_locus_id
                && ack.responder_locus_id == self.init.responder_locus_id,
            "handshake ack locus IDs do not match initiated session peers"
        );
        check!(
            ack.fencing_epoch >= self.init.fencing_epoch,
            "handshake ack fencingEpoch {} regressed below initiator epoch {}",
            ack.fencing_epoch,
            self.init.fencing_epoch
        );
        check!(
            ack.cognitive_prefix_hash == self.init.cognitive_prefix_hash,
            "handshake ack cognitivePrefixHash drift detected"
        );
        check!(
            ack.transcript_hash_hex
                == compute_handshake_transcript_hash(&self.init, &ack.ephemeral_x25519_pk_b64),
            "handshake ack transcriptHashHex mismatch"
        );

        let canonical = ack.canonical_signing_string();
        let trust = (
            &*self.init.field_root_id,
            &self.root_ed25519_pk,
            self.min_revocation_epoch,
            now_rfc3339,
        );
        verify_peer_sig(
            &ack.responder_lineage_chain,
            trust,
            &ack.responder_locus_id,
            (
                &canonical,
                &ack.signature_b64,
                "responder",
                "NoemaHandshakeAck",
            ),
        )?;

        let peer_eph_pk = decode_x25519_pk("ephemeralX25519PkB64", &ack.ephemeral_x25519_pk_b64)?;
        bootstrap_ratchet(
            &self.init,
            ack,
            self.ephemeral_secret,
            self.ephemeral_public,
            peer_eph_pk,
            true,
        )
    }
}

pub struct NoemaSessionResponder;

impl NoemaSessionResponder {
    pub fn accept_handshake(
        init: &NoemaHandshakeInit,
        local_keypair: &NoemaKeypair,
        cfg: HandshakeAcceptConfig<'_>,
    ) -> Result<(NoemaRatchetSession, NoemaHandshakeAck), CoreError> {
        init.validate_header()
            .map_err(CoreError::NoemaCipherRejected)?;
        check!(
            is_hex_64(cfg.expected_cognitive_prefix_hash),
            "expected_cognitive_prefix_hash must be a 64-character hex digest"
        );
        check!(
            init.field_root_id == cfg.expected_field_root_id,
            "handshake init fieldRootId '{}' does not match expected '{}'",
            init.field_root_id,
            cfg.expected_field_root_id
        );
        check!(
            init.fencing_epoch >= cfg.min_fencing_epoch,
            "handshake init fencingEpoch {} is below min_fencing_epoch {}",
            init.fencing_epoch,
            cfg.min_fencing_epoch
        );
        check!(
            init.cognitive_prefix_hash == cfg.expected_cognitive_prefix_hash,
            "handshake init cognitivePrefixHash does not match local cognitive prefix"
        );

        let trust = (
            cfg.expected_field_root_id,
            &cfg.root_ed25519_pk,
            cfg.min_revocation_epoch,
            cfg.now_rfc3339,
        );
        let local_locus_id =
            verify_local_key(&cfg.local_lineage_chain, trust, local_keypair, "responder")?;
        check!(
            local_locus_id == init.responder_locus_id,
            "handshake init targeted responder '{}' but local locus is '{local_locus_id}'",
            init.responder_locus_id
        );
        let canonical = init.canonical_signing_string();
        verify_peer_sig(
            &init.initiator_lineage_chain,
            trust,
            &init.initiator_locus_id,
            (
                &canonical,
                &init.signature_b64,
                "initiator",
                "NoemaHandshakeInit",
            ),
        )?;

        let peer_eph_pk = decode_x25519_pk("ephemeralX25519PkB64", &init.ephemeral_x25519_pk_b64)?;
        let (resp_eph_sk, resp_eph_pk) = generate_ephemeral_x25519()?;
        let resp_eph_pk_b64 = b64_encode(&resp_eph_pk);
        let transcript_hash_hex = compute_handshake_transcript_hash(init, &resp_eph_pk_b64);

        let mut ack = NoemaHandshakeAck {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id: init.session_id.clone(),
            field_root_id: init.field_root_id.clone(),
            responder_locus_id: local_locus_id,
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

        let session = bootstrap_ratchet(init, &ack, resp_eph_sk, resp_eph_pk, peer_eph_pk, false)?;
        Ok((session, ack))
    }
}
