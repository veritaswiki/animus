//! Animus Sovereign Cipher (`noema-cipher/v1` / NSRP) wire contracts:
//! mutual ephemeral X25519 + Ed25519 handshakes with a reserved post-quantum
//! hybrid KEM slot, and relay-blind ChaCha20-Poly1305 cognitive envelopes.

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    default_cipher_protocol, ensure_base64_present, ensure_non_empty, is_hex_64, LocusLineageCert,
    NOEMA_CIPHER_PROTOCOL, NOEMA_ENVELOPE_AAD_DOMAIN, NOEMA_HANDSHAKE_ACK_DOMAIN,
    NOEMA_HANDSHAKE_INIT_DOMAIN,
};
use crate::security::{canonicalize_json_jcs, sha256_hex};

/// Initiator message for a mutual ephemeral X25519 + Ed25519 NSRP handshake
/// with a reserved post-quantum hybrid KEM slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaHandshakeInit {
    #[serde(default = "default_cipher_protocol")]
    pub protocol: String,
    pub session_id: String,
    pub field_root_id: String,
    pub initiator_locus_id: String,
    pub responder_locus_id: String,
    pub fencing_epoch: u64,
    pub cognitive_prefix_hash: String,
    pub ephemeral_x25519_pk_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid_pq_kem_slot: Option<String>,
    #[serde(default)]
    pub initiator_lineage_chain: Vec<LocusLineageCert>,
    pub nonce_b64: String,
    pub signature_b64: String,
}

impl NoemaHandshakeInit {
    /// Domain-separated RFC 8785 JCS transcript signed by the initiator's Ed25519 key.
    pub fn canonical_signing_string(&self) -> String {
        let cert_ids: Vec<&str> = self
            .initiator_lineage_chain
            .iter()
            .map(|c| c.cert_id.as_str())
            .collect();
        let mut obj = serde_json::Map::new();
        obj.insert("protocol".to_string(), json!(self.protocol));
        obj.insert("sessionId".to_string(), json!(self.session_id));
        obj.insert("fieldRootId".to_string(), json!(self.field_root_id));
        obj.insert(
            "initiatorLocusId".to_string(),
            json!(self.initiator_locus_id),
        );
        obj.insert(
            "responderLocusId".to_string(),
            json!(self.responder_locus_id),
        );
        obj.insert("fencingEpoch".to_string(), json!(self.fencing_epoch));
        obj.insert(
            "cognitivePrefixHash".to_string(),
            json!(self.cognitive_prefix_hash),
        );
        obj.insert(
            "ephemeralX25519PkB64".to_string(),
            json!(self.ephemeral_x25519_pk_b64),
        );
        if let Some(pq) = &self.hybrid_pq_kem_slot {
            obj.insert("hybridPqKemSlot".to_string(), json!(pq));
        }
        obj.insert("initiatorLineageCertIds".to_string(), json!(cert_ids));
        obj.insert("nonceB64".to_string(), json!(self.nonce_b64));
        format!(
            "{NOEMA_HANDSHAKE_INIT_DOMAIN}\n{}",
            canonicalize_json_jcs(&serde_json::Value::Object(obj))
        )
    }

    /// Validates protocol version, required identifiers, base64 fields, and 64-hex prefix hash.
    pub fn validate_header(&self) -> Result<(), String> {
        if self.protocol != NOEMA_CIPHER_PROTOCOL {
            return Err(format!(
                "unsupported NOEMA handshake protocol '{}': expected '{NOEMA_CIPHER_PROTOCOL}'",
                self.protocol
            ));
        }
        ensure_non_empty("sessionId", &self.session_id)?;
        ensure_non_empty("fieldRootId", &self.field_root_id)?;
        ensure_non_empty("initiatorLocusId", &self.initiator_locus_id)?;
        ensure_non_empty("responderLocusId", &self.responder_locus_id)?;
        if !is_hex_64(&self.cognitive_prefix_hash) {
            return Err(
                "NOEMA handshake cognitivePrefixHash must be a 64-character hex digest".to_string(),
            );
        }
        ensure_base64_present("ephemeralX25519PkB64", &self.ephemeral_x25519_pk_b64)?;
        ensure_base64_present("nonceB64", &self.nonce_b64)?;
        ensure_base64_present("signatureB64", &self.signature_b64)?;
        Ok(())
    }
}

/// Responder acknowledgement completing the mutual ephemeral X25519 + Ed25519 NSRP handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaHandshakeAck {
    #[serde(default = "default_cipher_protocol")]
    pub protocol: String,
    pub session_id: String,
    pub field_root_id: String,
    pub responder_locus_id: String,
    pub initiator_locus_id: String,
    pub fencing_epoch: u64,
    pub cognitive_prefix_hash: String,
    pub ephemeral_x25519_pk_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid_pq_kem_slot: Option<String>,
    #[serde(default)]
    pub responder_lineage_chain: Vec<LocusLineageCert>,
    pub transcript_hash_hex: String,
    pub signature_b64: String,
}

impl NoemaHandshakeAck {
    /// Domain-separated RFC 8785 JCS transcript signed by the responder's Ed25519 key.
    pub fn canonical_signing_string(&self) -> String {
        let cert_ids: Vec<&str> = self
            .responder_lineage_chain
            .iter()
            .map(|c| c.cert_id.as_str())
            .collect();
        let mut obj = serde_json::Map::new();
        obj.insert("protocol".to_string(), json!(self.protocol));
        obj.insert("sessionId".to_string(), json!(self.session_id));
        obj.insert("fieldRootId".to_string(), json!(self.field_root_id));
        obj.insert(
            "responderLocusId".to_string(),
            json!(self.responder_locus_id),
        );
        obj.insert(
            "initiatorLocusId".to_string(),
            json!(self.initiator_locus_id),
        );
        obj.insert("fencingEpoch".to_string(), json!(self.fencing_epoch));
        obj.insert(
            "cognitivePrefixHash".to_string(),
            json!(self.cognitive_prefix_hash),
        );
        obj.insert(
            "ephemeralX25519PkB64".to_string(),
            json!(self.ephemeral_x25519_pk_b64),
        );
        if let Some(pq) = &self.hybrid_pq_kem_slot {
            obj.insert("hybridPqKemSlot".to_string(), json!(pq));
        }
        obj.insert("responderLineageCertIds".to_string(), json!(cert_ids));
        obj.insert(
            "transcriptHashHex".to_string(),
            json!(self.transcript_hash_hex),
        );
        format!(
            "{NOEMA_HANDSHAKE_ACK_DOMAIN}\n{}",
            canonicalize_json_jcs(&serde_json::Value::Object(obj))
        )
    }

    /// Validates protocol version, required identifiers, transcript digest, and base64 fields.
    pub fn validate_header(&self) -> Result<(), String> {
        if self.protocol != NOEMA_CIPHER_PROTOCOL {
            return Err(format!(
                "unsupported NOEMA handshake ack protocol '{}': expected '{NOEMA_CIPHER_PROTOCOL}'",
                self.protocol
            ));
        }
        ensure_non_empty("sessionId", &self.session_id)?;
        ensure_non_empty("fieldRootId", &self.field_root_id)?;
        ensure_non_empty("responderLocusId", &self.responder_locus_id)?;
        ensure_non_empty("initiatorLocusId", &self.initiator_locus_id)?;
        if !is_hex_64(&self.cognitive_prefix_hash) {
            return Err(
                "NOEMA handshake ack cognitivePrefixHash must be a 64-character hex digest"
                    .to_string(),
            );
        }
        if !is_hex_64(&self.transcript_hash_hex) {
            return Err(
                "NOEMA handshake ack transcriptHashHex must be a 64-character hex digest"
                    .to_string(),
            );
        }
        ensure_base64_present("ephemeralX25519PkB64", &self.ephemeral_x25519_pk_b64)?;
        ensure_base64_present("signatureB64", &self.signature_b64)?;
        Ok(())
    }
}

/// Relay-blind end-to-end cognitive encrypted envelope (`noema-cipher/v1`).
///
/// Cloudflare Relay forwards ciphertext opaquely without ever possessing
/// decryption keys; ChaCha20-Poly1305 AAD authenticates routing, epoch,
/// ratchet step, cognitive prefix hash, and task lineage hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaSealedEnvelope {
    #[serde(default = "default_cipher_protocol")]
    pub protocol: String,
    pub envelope_id: String,
    pub field_root_id: String,
    pub session_id: String,
    pub sender_locus_id: String,
    pub receiver_locus_id: String,
    pub fencing_epoch: u64,
    pub ratchet_step: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dh_ratchet_pk_b64: Option<String>,
    pub cognitive_prefix_hash: String,
    pub task_lineage_hash: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
    pub aad_digest_hex: String,
    pub sent_at: String,
}

impl NoemaSealedEnvelope {
    /// Deterministic canonical AAD string authenticated by ChaCha20-Poly1305.
    pub fn compute_aad_canonical(&self) -> String {
        let mut obj = serde_json::Map::new();
        obj.insert("protocol".to_string(), json!(self.protocol));
        obj.insert("envelopeId".to_string(), json!(self.envelope_id));
        obj.insert("fieldRootId".to_string(), json!(self.field_root_id));
        obj.insert("sessionId".to_string(), json!(self.session_id));
        obj.insert("senderLocusId".to_string(), json!(self.sender_locus_id));
        obj.insert("receiverLocusId".to_string(), json!(self.receiver_locus_id));
        obj.insert("fencingEpoch".to_string(), json!(self.fencing_epoch));
        obj.insert("ratchetStep".to_string(), json!(self.ratchet_step));
        if let Some(dh_pk) = &self.dh_ratchet_pk_b64 {
            obj.insert("dhRatchetPkB64".to_string(), json!(dh_pk));
        }
        obj.insert(
            "cognitivePrefixHash".to_string(),
            json!(self.cognitive_prefix_hash),
        );
        obj.insert("taskLineageHash".to_string(), json!(self.task_lineage_hash));
        obj.insert("sentAt".to_string(), json!(self.sent_at));
        format!(
            "{NOEMA_ENVELOPE_AAD_DOMAIN}\n{}",
            canonicalize_json_jcs(&serde_json::Value::Object(obj))
        )
    }

    /// SHA-256 hex digest over [`Self::compute_aad_canonical`].
    pub fn compute_aad_digest_hex(&self) -> String {
        sha256_hex(self.compute_aad_canonical().as_bytes())
    }

    /// Validates the wire envelope header before relay forwarding or AEAD decryption:
    /// protocol version, required non-empty identifiers, nonce/ciphertext presence,
    /// and strict 64-hex `cognitive_prefix_hash` + `aad_digest_hex`.
    pub fn validate_envelope_header(&self) -> Result<(), String> {
        if self.protocol != NOEMA_CIPHER_PROTOCOL {
            return Err(format!(
                "unsupported NOEMA envelope protocol '{}': expected '{NOEMA_CIPHER_PROTOCOL}'",
                self.protocol
            ));
        }
        ensure_non_empty("envelopeId", &self.envelope_id)?;
        ensure_non_empty("fieldRootId", &self.field_root_id)?;
        ensure_non_empty("sessionId", &self.session_id)?;
        ensure_non_empty("senderLocusId", &self.sender_locus_id)?;
        ensure_non_empty("receiverLocusId", &self.receiver_locus_id)?;
        ensure_non_empty("taskLineageHash", &self.task_lineage_hash)?;
        ensure_non_empty("sentAt", &self.sent_at)?;
        ensure_base64_present("nonceB64", &self.nonce_b64)?;
        ensure_base64_present("ciphertextB64", &self.ciphertext_b64)?;
        if let Some(dh_pk) = &self.dh_ratchet_pk_b64 {
            ensure_base64_present("dhRatchetPkB64", dh_pk)?;
        }
        if !is_hex_64(&self.cognitive_prefix_hash) {
            return Err(
                "NOEMA envelope cognitivePrefixHash must be a 64-character hex digest".to_string(),
            );
        }
        if !is_hex_64(&self.aad_digest_hex) {
            return Err(
                "NOEMA envelope aadDigestHex must be a 64-character hex digest".to_string(),
            );
        }
        Ok(())
    }
}

/// Response body returned by `POST /api/v1/field/envelopes` (and `/api/v1/noema/envelopes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaEnvelopeAck {
    pub envelope_id: String,
    pub accepted: bool,
    pub receiver_locus_id: String,
    pub fencing_epoch: u64,
    pub ratchet_step: u64,
    pub relay_blind: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decrypted_summary: Option<String>,
}
