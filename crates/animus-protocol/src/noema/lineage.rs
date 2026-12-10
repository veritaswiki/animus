use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    default_entity_name, ensure_base64_present, ensure_non_empty, NOEMA_LINEAGE_CERT_DOMAIN,
    NOEMA_SOVEREIGNTY_LEASE_DOMAIN,
};
use crate::error::ProtocolError;
use crate::security::canonicalize_json_jcs;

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
    pub const ALL: [Self; 7] = [
        Self::Prime,
        Self::ActingPrime,
        Self::Shadow,
        Self::Fork,
        Self::Draining,
        Self::Standby,
        Self::Retired,
    ];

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

    pub const fn is_sovereign(self) -> bool {
        matches!(self, Self::Prime | Self::ActingPrime)
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Retired)
    }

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
    pub const fn sovereign_full() -> Self {
        Self {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: true,
            can_hot_upgrade: true,
        }
    }

    pub const fn shadow_standby() -> Self {
        Self {
            can_spawn: false,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        }
    }

    pub const fn is_subset_of(&self, parent: &Self) -> bool {
        (!self.can_spawn || parent.can_spawn)
            && (!self.can_promote_prime || parent.can_promote_prime)
            && (!self.can_read_memory || parent.can_read_memory)
            && (!self.can_mutate_code || parent.can_mutate_code)
            && (!self.can_hot_upgrade || parent.can_hot_upgrade)
    }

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

    pub fn canonical_signing_string(&self) -> String {
        format!(
            "{NOEMA_LINEAGE_CERT_DOMAIN}\n{}",
            self.canonical_jcs_payload()
        )
    }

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
