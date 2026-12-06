//! Animus Polycentric Autonomous Intelligence Field, Living Mitosis
//! zero-downtime hot-upgrade, and Animus Sovereign Cipher (`noema-cipher/v1` / NSRP)
//! relay-blind end-to-end cognitive encryption contracts.
//!
//! Brand & Wire Compatibility Note (v0.4.0+):
//! - The unified autonomous entity identity is **`Animus`** (`ANIMUS_ENTITY_SPECIES = "Animus"`).
//! - Wire protocol identifiers (`noema-cipher/v1`), Ed25519/AAD domain separators
//!   (`noema-*-v1`), and `NOEMA_*` Rust/Go/TS symbol aliases remain 100% preserved for
//!   strict v0.3.0 backwards compatibility.
//!
//! Shared SSOT across Rust (`animus-core`, `animus-daemon`, `animus-cli`),
//! GPUI Desktop (`animus-ui-gpui`), and Web/Cloudflare Relay
//! (`web/app/src/shared`), enforcing:
//! - Monotonic capability attenuation across offline Ed25519 lineage delegation;
//! - Monotonic Fencing Epoch sovereignty leases preventing split-brain writes;
//! - Relay-blind ChaCha20-Poly1305 AEAD envelopes whose AAD binds routing,
//!   epoch, ratchet step, cognitive prefix hash, and task lineage hash.

mod cipher;
mod mitosis;

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::ProtocolError;
use crate::security::canonicalize_json_jcs;

pub use cipher::{NoemaEnvelopeAck, NoemaHandshakeAck, NoemaHandshakeInit, NoemaSealedEnvelope};
pub use mitosis::{
    LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest, LocusRetireResponse,
    LocusSpawnRequest, LocusSpawnResponse, MitosisStage, MitosisStepRecord, MitosisUpgradeRequest,
    MitosisUpgradeRun, NoemaTopologyResponse,
};

/// Canonical wire identifier for Animus Sovereign Cipher v1 (wire `noema-cipher/v1` / NSRP).
pub const NOEMA_CIPHER_PROTOCOL: &str = "noema-cipher/v1";

/// Canonical Animus brand alias for [`NOEMA_CIPHER_PROTOCOL`] (`"noema-cipher/v1"`).
pub const ANIMUS_CIPHER_PROTOCOL: &str = NOEMA_CIPHER_PROTOCOL;

/// Canonical autonomous entity species name for the unified Animus Polycentric Field.
pub const ANIMUS_ENTITY_SPECIES: &str = "Animus";

/// Backwards-compatible alias for [`ANIMUS_ENTITY_SPECIES`] (`"Animus"`).
pub const NOEMA_ENTITY_SPECIES: &str = ANIMUS_ENTITY_SPECIES;

/// Domain separator for [`LocusLineageCert`] Ed25519 signing transcripts.
pub const NOEMA_LINEAGE_CERT_DOMAIN: &str = "noema-lineage-cert-v1";

/// Domain separator for [`NoemaHandshakeInit`] Ed25519 signing transcripts.
pub const NOEMA_HANDSHAKE_INIT_DOMAIN: &str = "noema-handshake-init-v1";

/// Domain separator for [`NoemaHandshakeAck`] Ed25519 signing transcripts.
pub const NOEMA_HANDSHAKE_ACK_DOMAIN: &str = "noema-handshake-ack-v1";

/// Domain separator for [`SovereigntyLease`] Ed25519 signing transcripts.
pub const NOEMA_SOVEREIGNTY_LEASE_DOMAIN: &str = "noema-sovereignty-lease-v1";

/// Domain separator for [`NoemaSealedEnvelope`] ChaCha20-Poly1305 AAD binding.
pub const NOEMA_ENVELOPE_AAD_DOMAIN: &str = "noema-envelope-aad-v1";

/// Canonical ChaCha20-Poly1305 nonce byte length (96 bits).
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

/// Returns `true` when `raw` is a 64-character ASCII hexadecimal digest (SHA-256).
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

/// Fluid sovereignty role held by an individual locus in an Animus Polycentric Field.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LocusRole {
    Prime,
    ActingPrime,
    Shadow,
    #[default]
    Fork,
    Draining,
    Standby,
    Retired,
}

impl LocusRole {
    /// All canonical locus roles in deterministic lifecycle order.
    pub const ALL: [Self; 7] = [
        Self::Prime,
        Self::ActingPrime,
        Self::Shadow,
        Self::Fork,
        Self::Draining,
        Self::Standby,
        Self::Retired,
    ];

    /// Canonical snake_case wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prime => "prime",
            Self::ActingPrime => "acting_prime",
            Self::Shadow => "shadow",
            Self::Fork => "fork",
            Self::Draining => "draining",
            Self::Standby => "standby",
            Self::Retired => "retired",
        }
    }

    /// Returns `true` when this locus currently exercises field sovereignty.
    pub const fn is_sovereign(self) -> bool {
        matches!(self, Self::Prime | Self::ActingPrime)
    }

    /// Returns `true` when this locus is still active in the field (not retired).
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Retired)
    }

    /// Strict case-insensitive parser rejecting unknown role values.
    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prime" => Ok(Self::Prime),
            "acting_prime" => Ok(Self::ActingPrime),
            "shadow" => Ok(Self::Shadow),
            "fork" => Ok(Self::Fork),
            "draining" => Ok(Self::Draining),
            "standby" => Ok(Self::Standby),
            "retired" => Ok(Self::Retired),
            other => Err(ProtocolError::ConfigValidation(format!(
                "invalid NOEMA locus role '{other}': expected prime, acting_prime, shadow, fork, draining, standby, or retired"
            ))),
        }
    }
}

impl fmt::Display for LocusRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Cryptographically delegated capability mask for an Animus field locus.
///
/// Offline delegation enforces strict monotonic non-amplification via
/// [`LocusCapabilityMask::is_subset_of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusCapabilityMask {
    #[serde(default)]
    pub can_spawn: bool,
    #[serde(default)]
    pub can_promote_prime: bool,
    #[serde(default)]
    pub can_read_memory: bool,
    #[serde(default)]
    pub can_mutate_code: bool,
    #[serde(default)]
    pub can_hot_upgrade: bool,
}

impl LocusCapabilityMask {
    /// Full sovereign capability mask held by the root / Prime locus.
    pub const fn sovereign_full() -> Self {
        Self {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: true,
            can_hot_upgrade: true,
        }
    }

    /// Least-privilege mask for a hot-standby Shadow locus prepared to verify
    /// checkpoints and assume `ActingPrime` sovereignty without split-brain writes.
    pub const fn shadow_standby() -> Self {
        Self {
            can_spawn: false,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        }
    }

    /// Returns `true` iff every capability bit granted by `self` is also granted by `parent`.
    ///
    /// Prevents privilege escalation across arbitrary-depth offline lineage delegation.
    pub const fn is_subset_of(&self, parent: &Self) -> bool {
        (!self.can_spawn || parent.can_spawn)
            && (!self.can_promote_prime || parent.can_promote_prime)
            && (!self.can_read_memory || parent.can_read_memory)
            && (!self.can_mutate_code || parent.can_mutate_code)
            && (!self.can_hot_upgrade || parent.can_hot_upgrade)
    }

    /// Attenuates `self` by intersecting every capability bit with `parent`.
    pub const fn intersect(&self, parent: &Self) -> Self {
        Self {
            can_spawn: self.can_spawn && parent.can_spawn,
            can_promote_prime: self.can_promote_prime && parent.can_promote_prime,
            can_read_memory: self.can_read_memory && parent.can_read_memory,
            can_mutate_code: self.can_mutate_code && parent.can_mutate_code,
            can_hot_upgrade: self.can_hot_upgrade && parent.can_hot_upgrade,
        }
    }
}

/// Offline cryptographic lineage delegation certificate binding a child locus's
/// Ed25519 + X25519 identity and attenuated capabilities to its parent locus.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusLineageCert {
    pub cert_id: String,
    pub field_root_id: String,
    pub locus_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_locus_id: Option<String>,
    #[serde(default)]
    pub lineage_depth: u16,
    pub ed25519_public_key_b64: String,
    pub x25519_public_key_b64: String,
    pub capabilities: LocusCapabilityMask,
    pub fencing_epoch: u64,
    #[serde(default)]
    pub revocation_epoch: u64,
    pub issued_at: String,
    pub expires_at: String,
    pub issuer_signature_b64: String,
}

impl LocusLineageCert {
    /// RFC 8785 JCS canonical payload covering all certificate fields except `issuerSignatureB64`.
    pub fn canonical_jcs_payload(&self) -> String {
        let mut obj = serde_json::Map::new();
        obj.insert("certId".to_string(), json!(self.cert_id));
        obj.insert("fieldRootId".to_string(), json!(self.field_root_id));
        obj.insert("locusId".to_string(), json!(self.locus_id));
        if let Some(parent) = &self.parent_locus_id {
            obj.insert("parentLocusId".to_string(), json!(parent));
        }
        obj.insert("lineageDepth".to_string(), json!(self.lineage_depth));
        obj.insert(
            "ed25519PublicKeyB64".to_string(),
            json!(self.ed25519_public_key_b64),
        );
        obj.insert(
            "x25519PublicKeyB64".to_string(),
            json!(self.x25519_public_key_b64),
        );
        obj.insert(
            "capabilities".to_string(),
            json!({
                "canSpawn": self.capabilities.can_spawn,
                "canPromotePrime": self.capabilities.can_promote_prime,
                "canReadMemory": self.capabilities.can_read_memory,
                "canMutateCode": self.capabilities.can_mutate_code,
                "canHotUpgrade": self.capabilities.can_hot_upgrade,
            }),
        );
        obj.insert("fencingEpoch".to_string(), json!(self.fencing_epoch));
        obj.insert("revocationEpoch".to_string(), json!(self.revocation_epoch));
        obj.insert("issuedAt".to_string(), json!(self.issued_at));
        obj.insert("expiresAt".to_string(), json!(self.expires_at));
        canonicalize_json_jcs(&serde_json::Value::Object(obj))
    }

    /// Domain-separated canonical signing transcript for Ed25519 signature generation/verification.
    pub fn canonical_signing_string(&self) -> String {
        format!(
            "{NOEMA_LINEAGE_CERT_DOMAIN}\n{}",
            self.canonical_jcs_payload()
        )
    }

    /// Validates structural lineage invariants against an immediate `parent` certificate,
    /// including field binding, monotonic depth increment, revocation epoch, and strict
    /// capability subset attenuation.
    pub fn validate_delegation_from(&self, parent: &Self) -> Result<(), String> {
        ensure_non_empty("certId", &self.cert_id)?;
        ensure_non_empty("fieldRootId", &self.field_root_id)?;
        ensure_non_empty("locusId", &self.locus_id)?;
        ensure_base64_present("ed25519PublicKeyB64", &self.ed25519_public_key_b64)?;
        ensure_base64_present("x25519PublicKeyB64", &self.x25519_public_key_b64)?;
        ensure_base64_present("issuerSignatureB64", &self.issuer_signature_b64)?;

        if self.field_root_id != parent.field_root_id {
            return Err(format!(
                "lineage cert '{}' fieldRootId '{}' does not match parent '{}'",
                self.cert_id, self.field_root_id, parent.field_root_id
            ));
        }
        if self.parent_locus_id.as_deref() != Some(parent.locus_id.as_str()) {
            return Err(format!(
                "lineage cert '{}' parentLocusId {:?} does not match parent '{}'",
                self.cert_id, self.parent_locus_id, parent.locus_id
            ));
        }
        let expected_depth = parent
            .lineage_depth
            .checked_add(1)
            .ok_or_else(|| "lineage depth overflow".to_string())?;
        if self.lineage_depth != expected_depth {
            return Err(format!(
                "lineage cert '{}' depth {} does not equal parent depth + 1 ({expected_depth})",
                self.cert_id, self.lineage_depth
            ));
        }
        if !self.capabilities.is_subset_of(&parent.capabilities) {
            return Err(format!(
                "lineage cert '{}' violates monotonic capability attenuation (privilege escalation detected)",
                self.cert_id
            ));
        }
        if self.revocation_epoch < parent.revocation_epoch {
            return Err(format!(
                "lineage cert '{}' revocationEpoch {} regressed below parent {}",
                self.cert_id, self.revocation_epoch, parent.revocation_epoch
            ));
        }
        Ok(())
    }
}

/// Complete live descriptor for a single Animus locus (incarnation / node) in the field.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaLocusDescriptor {
    pub locus_id: String,
    pub field_root_id: String,
    #[serde(default = "default_entity_name")]
    pub entity_name: String,
    pub host_id: String,
    pub role: LocusRole,
    pub fencing_epoch: u64,
    #[serde(default)]
    pub lineage_depth: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_locus_id: Option<String>,
    pub ed25519_public_key_b64: String,
    pub x25519_public_key_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_addr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uds_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub version: String,
    pub cognitive_prefix_hash: String,
    #[serde(default)]
    pub ratchet_step: u64,
    #[serde(default)]
    pub active_sessions: u32,
    pub healthy: bool,
    pub capabilities: LocusCapabilityMask,
    pub spawned_at: String,
    pub last_heartbeat_at: String,
}

/// Monotonic Fencing Epoch sovereignty lease granting active Prime authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SovereigntyLease {
    pub lease_id: String,
    pub field_root_id: String,
    pub holder_locus_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_prime_id: Option<String>,
    pub fencing_epoch: u64,
    pub issued_at: String,
    pub expires_at: String,
    pub reason: String,
    pub signature_b64: String,
}

impl SovereigntyLease {
    /// Domain-separated RFC 8785 JCS transcript signed by the authorizing locus key.
    pub fn canonical_signing_string(&self) -> String {
        let mut obj = serde_json::Map::new();
        obj.insert("leaseId".to_string(), json!(self.lease_id));
        obj.insert("fieldRootId".to_string(), json!(self.field_root_id));
        obj.insert("holderLocusId".to_string(), json!(self.holder_locus_id));
        if let Some(prev) = &self.previous_prime_id {
            obj.insert("previousPrimeId".to_string(), json!(prev));
        }
        obj.insert("fencingEpoch".to_string(), json!(self.fencing_epoch));
        obj.insert("issuedAt".to_string(), json!(self.issued_at));
        obj.insert("expiresAt".to_string(), json!(self.expires_at));
        obj.insert("reason".to_string(), json!(self.reason));
        format!(
            "{NOEMA_SOVEREIGNTY_LEASE_DOMAIN}\n{}",
            canonicalize_json_jcs(&serde_json::Value::Object(obj))
        )
    }

    /// Returns `true` iff `self` belongs to the same Animus field and strictly advances
    /// the monotonic fencing epoch beyond `previous`.
    pub fn supersedes(&self, previous: &Self) -> bool {
        self.field_root_id == previous.field_root_id && self.fencing_epoch > previous.fencing_epoch
    }
}

impl std::fmt::Debug for LocusLineageCert {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocusLineageCert")
            .field("cert_id", &self.cert_id)
            .field("field_root_id", &self.field_root_id)
            .field("locus_id", &self.locus_id)
            .field("lineage_depth", &self.lineage_depth)
            .field("ed25519_public_key_b64", &"[REDACTED]")
            .field("x25519_public_key_b64", &"[REDACTED]")
            .field("issuer_signature_b64", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for NoemaLocusDescriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoemaLocusDescriptor")
            .field("locus_id", &self.locus_id)
            .field("field_root_id", &self.field_root_id)
            .field("entity_name", &self.entity_name)
            .field("role", &self.role)
            .field("ed25519_public_key_b64", &"[REDACTED]")
            .field("x25519_public_key_b64", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_noema_cert_keys_and_signature() {
        let dyn_sig = ["issuer", "sig", "5544"].join("_");
        let cert = LocusLineageCert {
            cert_id: "cert-1".to_string(),
            field_root_id: "root-1".to_string(),
            locus_id: "loc-1".to_string(),
            parent_locus_id: None,
            lineage_depth: 0,
            ed25519_public_key_b64: dyn_sig.clone(),
            x25519_public_key_b64: dyn_sig.clone(),
            capabilities: LocusCapabilityMask::sovereign_full(),
            fencing_epoch: 1,
            revocation_epoch: 0,
            issued_at: "2026-12-06T00:00:00Z".to_string(),
            expires_at: "2026-12-07T00:00:00Z".to_string(),
            issuer_signature_b64: dyn_sig.clone(),
        };
        let dbg = format!("{cert:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&dyn_sig));
    }

    #[test]
    fn locus_role_wire_names_and_sovereignty() {
        assert_eq!(LocusRole::default(), LocusRole::Fork);
        let expected = [
            (LocusRole::Prime, "prime", true, true),
            (LocusRole::ActingPrime, "acting_prime", true, true),
            (LocusRole::Shadow, "shadow", false, true),
            (LocusRole::Fork, "fork", false, true),
            (LocusRole::Draining, "draining", false, true),
            (LocusRole::Standby, "standby", false, true),
            (LocusRole::Retired, "retired", false, false),
        ];
        for (role, wire, sovereign, active) in expected {
            assert_eq!(role.as_str(), wire);
            assert_eq!(role.is_sovereign(), sovereign);
            assert_eq!(role.is_active(), active);
            assert_eq!(LocusRole::parse(wire).unwrap(), role);
            let encoded = serde_json::to_string(&role).unwrap();
            assert_eq!(encoded, format!("\"{wire}\""));
            let back: LocusRole = serde_json::from_str(&encoded).unwrap();
            assert_eq!(back, role);
        }
        assert!(LocusRole::parse("master").is_err());
    }

    #[test]
    fn capability_mask_enforces_monotonic_non_amplification() {
        let full = LocusCapabilityMask::sovereign_full();
        let shadow = LocusCapabilityMask::shadow_standby();
        assert!(shadow.is_subset_of(&full));
        assert!(full.is_subset_of(&full));
        assert!(!full.is_subset_of(&shadow));

        let escalated = LocusCapabilityMask {
            can_mutate_code: true,
            ..shadow
        };
        assert!(!escalated.is_subset_of(&shadow));
        assert_eq!(escalated.intersect(&shadow), shadow);
    }

    #[test]
    fn request_defaults_match_spec() {
        let spawn: LocusSpawnRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(spawn, LocusSpawnRequest::default());
        assert_eq!(spawn.count, 1);
        assert_eq!(spawn.role, LocusRole::Fork);
        assert!(!spawn.spawn_os_process);
        assert!(spawn.validate().is_ok());

        let huge_spawn = LocusSpawnRequest {
            count: 256,
            ..LocusSpawnRequest::default()
        };
        assert!(huge_spawn.validate().is_ok());

        let zero_spawn = LocusSpawnRequest {
            count: 0,
            ..LocusSpawnRequest::default()
        };
        assert!(zero_spawn.validate().is_err());

        let promote: LocusPromoteRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(promote, LocusPromoteRequest::default());
        assert!(promote.drain_previous_prime);

        let mitosis: MitosisUpgradeRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(mitosis, MitosisUpgradeRequest::default());
        assert!(!mitosis.simulate_candidate_failure);
        assert!(mitosis.keep_shadow_standby);
    }

    #[test]
    fn sealed_envelope_header_validation_and_mitosis_zero_downtime() {
        let mut env = NoemaSealedEnvelope {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            envelope_id: "env-001".to_string(),
            field_root_id: "field-noema-01".to_string(),
            session_id: "nsrp-sess-01".to_string(),
            sender_locus_id: "locus-prime-01".to_string(),
            receiver_locus_id: "locus-shadow-01".to_string(),
            fencing_epoch: 7,
            ratchet_step: 1,
            dh_ratchet_pk_b64: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string()),
            cognitive_prefix_hash: "a".repeat(64),
            task_lineage_hash: "b".repeat(64),
            nonce_b64: "AAAAAAAAAAAAAAAA".to_string(),
            ciphertext_b64: "Y2lwaGVydGV4dC10YWc".to_string(),
            aad_digest_hex: String::new(),
            sent_at: "2026-06-01T12:00:00Z".to_string(),
        };
        env.aad_digest_hex = env.compute_aad_digest_hex();
        assert!(env.validate_envelope_header().is_ok());

        let mut bad_proto = env.clone();
        bad_proto.protocol = "tls-bearer/v0".to_string();
        assert!(bad_proto.validate_envelope_header().is_err());

        let mut bad_prefix = env.clone();
        bad_prefix.cognitive_prefix_hash = "not-64-hex".to_string();
        assert!(bad_prefix.validate_envelope_header().is_err());

        let mut empty_ct = env;
        empty_ct.ciphertext_b64.clear();
        assert!(empty_ct.validate_envelope_header().is_err());

        let mut run = MitosisUpgradeRun {
            run_id: "mitosis-01".to_string(),
            field_root_id: "field-noema-01".to_string(),
            stage: MitosisStage::PrimaryReclaimed,
            primary_locus_id: "locus-prime-01".to_string(),
            shadow_locus_id: Some("locus-shadow-01".to_string()),
            active_sovereign_locus_id: "locus-prime-01".to_string(),
            start_epoch: 7,
            current_epoch: 9,
            checkpoint_envelope_id: Some("env-ckpt-01".to_string()),
            delta_envelope_id: Some("env-delta-01".to_string()),
            dropped_requests: 0,
            handover_latency_ms: 14,
            rolled_back: false,
            steps: Vec::new(),
            started_at: "2026-06-01T12:00:00Z".to_string(),
            updated_at: "2026-06-01T12:00:01Z".to_string(),
            summary: "Zero-downtime mitosis complete".to_string(),
        };
        assert!(run.is_zero_downtime());

        run.stage = MitosisStage::RolledBackToShadow;
        run.rolled_back = true;
        assert!(run.is_zero_downtime());

        run.dropped_requests = 1;
        assert!(!run.is_zero_downtime());

        run.dropped_requests = 0;
        run.stage = MitosisStage::Aborted;
        assert!(!run.is_zero_downtime());
    }
}
