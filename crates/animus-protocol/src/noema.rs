mod cipher;
mod lineage;
mod mitosis;
#[cfg(test)]
mod noema_test;

pub use cipher::{NoemaEnvelopeAck, NoemaHandshakeAck, NoemaHandshakeInit, NoemaSealedEnvelope};
pub use lineage::{
    LocusCapabilityMask, LocusLineageCert, LocusRole, NoemaLocusDescriptor, SovereigntyLease,
};
pub use mitosis::{
    LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest, LocusRetireResponse,
    LocusSpawnRequest, LocusSpawnResponse, MitosisStage, MitosisStepRecord, MitosisUpgradeRequest,
    MitosisUpgradeRun, NoemaTopologyResponse,
};

pub const NOEMA_CIPHER_PROTOCOL: &str = "noema-cipher/v1";
pub const ANIMUS_CIPHER_PROTOCOL: &str = NOEMA_CIPHER_PROTOCOL;
pub const ANIMUS_ENTITY_SPECIES: &str = "Animus";
pub const NOEMA_ENTITY_SPECIES: &str = ANIMUS_ENTITY_SPECIES;
pub const NOEMA_LINEAGE_CERT_DOMAIN: &str = "noema-lineage-cert-v1";
pub const NOEMA_HANDSHAKE_INIT_DOMAIN: &str = "noema-handshake-init-v1";
pub const NOEMA_HANDSHAKE_ACK_DOMAIN: &str = "noema-handshake-ack-v1";
pub const NOEMA_SOVEREIGNTY_LEASE_DOMAIN: &str = "noema-sovereignty-lease-v1";
pub const NOEMA_ENVELOPE_AAD_DOMAIN: &str = "noema-envelope-aad-v1";
pub const NOEMA_AEAD_NONCE_BYTES: usize = 12;

pub(crate) fn default_entity_name() -> String {
    ANIMUS_ENTITY_SPECIES.to_string()
}

pub(crate) fn default_cipher_protocol() -> String {
    ANIMUS_CIPHER_PROTOCOL.to_string()
}

pub(crate) const fn default_true() -> bool {
    true
}

pub(crate) const fn default_spawn_count() -> u16 {
    1
}

pub fn is_hex_64(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn ensure_non_empty(field: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("NOEMA field '{field}' must not be empty"));
    }
    Ok(())
}

pub(crate) fn ensure_base64_present(field: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("NOEMA field '{field}' must not be empty"));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'='))
    {
        return Err(format!(
            "NOEMA field '{field}' contains invalid base64 characters"
        ));
    }
    Ok(())
}
