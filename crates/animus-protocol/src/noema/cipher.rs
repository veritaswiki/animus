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
    /// Writes the deterministic RFC 8785 JCS AAD string directly into `out` in
    /// compile-time UTF-16 key order with zero `serde_json::Value` / `BTreeMap` allocations.
    pub fn write_aad_canonical_into(&self, out: &mut String) {
        use std::fmt::Write as _;
        use crate::security::write_json_escaped_str;

        out.clear();
        let cap = NOEMA_ENVELOPE_AAD_DOMAIN.len()
            + 240
            + self.cognitive_prefix_hash.len()
            + self.dh_ratchet_pk_b64.as_ref().map_or(0, String::len)
            + self.envelope_id.len()
            + self.field_root_id.len()
            + self.protocol.len()
            + self.receiver_locus_id.len()
            + self.sender_locus_id.len()
            + self.sent_at.len()
            + self.session_id.len()
            + self.task_lineage_hash.len();
        out.reserve(cap);

        // Compile-time sorted ASCII/UTF-16 key order:
        // cognitivePrefixHash, [dhRatchetPkB64], envelopeId, fencingEpoch,
        // fieldRootId, protocol, ratchetStep, receiverLocusId,
        // senderLocusId, sentAt, sessionId, taskLineageHash
        out.push_str(NOEMA_ENVELOPE_AAD_DOMAIN);
        out.push_str("\n{\"cognitivePrefixHash\":");
        write_json_escaped_str(&self.cognitive_prefix_hash, out);
        if let Some(dh_pk) = &self.dh_ratchet_pk_b64 {
            out.push_str(",\"dhRatchetPkB64\":");
            write_json_escaped_str(dh_pk, out);
        }
        out.push_str(",\"envelopeId\":");
        write_json_escaped_str(&self.envelope_id, out);
        let _ = write!(out, ",\"fencingEpoch\":{}", self.fencing_epoch);
        out.push_str(",\"fieldRootId\":");
        write_json_escaped_str(&self.field_root_id, out);
        out.push_str(",\"protocol\":");
        write_json_escaped_str(&self.protocol, out);
        let _ = write!(out, ",\"ratchetStep\":{}", self.ratchet_step);
        out.push_str(",\"receiverLocusId\":");
        write_json_escaped_str(&self.receiver_locus_id, out);
        out.push_str(",\"senderLocusId\":");
        write_json_escaped_str(&self.sender_locus_id, out);
        out.push_str(",\"sentAt\":");
        write_json_escaped_str(&self.sent_at, out);
        out.push_str(",\"sessionId\":");
        write_json_escaped_str(&self.session_id, out);
        out.push_str(",\"taskLineageHash\":");
        write_json_escaped_str(&self.task_lineage_hash, out);
        out.push('}');
    }

    /// Deterministic canonical AAD string authenticated by ChaCha20-Poly1305.
    pub fn compute_aad_canonical(&self) -> String {
        let mut out = String::new();
        self.write_aad_canonical_into(&mut out);
        out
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
