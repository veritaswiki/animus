use animus_protocol::security::sha256_hex;
use animus_protocol::{NoemaHandshakeAck, NoemaHandshakeInit};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::CoreError;

pub trait HybridKemProvider: Send + Sync {
    fn algorithm_id(&self) -> &'static str;
    fn encapsulate(&self, peer_pk: &[u8]) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CoreError>;
    fn decapsulate(
        &self,
        secret_key: &[u8],
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CoreError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ReservedSlotKem;

impl HybridKemProvider for ReservedSlotKem {
    fn algorithm_id(&self) -> &'static str {
        "reserved-ml-kem-768-slot/v1"
    }

    fn encapsulate(&self, peer_pk: &[u8]) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CoreError> {
        Ok((Vec::new(), Zeroizing::new(Sha256::digest(peer_pk).to_vec())))
    }

    fn decapsulate(
        &self,
        _secret_key: &[u8],
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(Sha256::digest(ciphertext).to_vec()))
    }
}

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

pub(super) struct InitialSessionKeys {
    pub(super) i2r_root: Zeroizing<[u8; 32]>,
    pub(super) r2i_root: Zeroizing<[u8; 32]>,
    pub(super) i2r_chain: Zeroizing<[u8; 32]>,
    pub(super) r2i_chain: Zeroizing<[u8; 32]>,
}

pub(super) fn derive_initial_session_keys(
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

    let mut ikm = Zeroizing::new([0u8; 64]);
    let (ikm_dh, ikm_pq) = ikm.split_at_mut(32);
    ikm_dh.copy_from_slice(&**dh_shared);
    ikm_pq.copy_from_slice(&pq_hasher.finalize());

    let hk = Hkdf::<Sha256>::new(Some(salt_hex.as_bytes()), &*ikm);
    let expand = |info: &[u8]| -> Result<Zeroizing<[u8; 32]>, CoreError> {
        let mut out = Zeroizing::new([0u8; 32]);
        hk.expand(info, &mut *out)
            .map_err(|err| CoreError::NoemaCrypto(format!("HKDF-SHA256 expand failure: {err}")))?;
        Ok(out)
    };
    Ok(InitialSessionKeys {
        i2r_root: expand(b"noema-cipher/v1/root-init-to-resp")?,
        r2i_root: expand(b"noema-cipher/v1/root-resp-to-init")?,
        i2r_chain: expand(b"noema-cipher/v1/chain-init-to-resp")?,
        r2i_chain: expand(b"noema-cipher/v1/chain-resp-to-init")?,
    })
}
