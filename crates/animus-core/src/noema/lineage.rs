//! Offline recursive cryptographic lineage delegation (`LocusLineageCert`)
//! and monotonic Fencing Epoch sovereignty leases (`SovereigntyLease`).
//!
//! Guarantees:
//! - Arbitrary-depth offline delegation (`depth = 0 -> 1 -> ... -> D`) without
//!   contacting a central CA.
//! - Strict monotonic capability non-amplification (`child_caps <= parent_caps`,
//!   rejecting privilege escalation attempts immediately).
//! - Branch-level revocation via `min_revocation_epoch` and strict RFC 3339
//!   validity-window checks at every link in the chain.
//! - Monotonic Fencing Epoch sovereignty lease issuance and verification
//!   requiring `can_promote_prime == true`.

use std::collections::BTreeSet;

use animus_protocol::security::sha256_hex;
use animus_protocol::{LocusCapabilityMask, LocusLineageCert, SovereigntyLease};
use ed25519_dalek::VerifyingKey;

use crate::error::CoreError;
use crate::noema::identity::NoemaKeypair;
use crate::noema::{b64_decode_fixed, is_all_zero, parse_rfc3339_utc, verify_ed25519_sig};

/// Parameters for delegating an attenuated child [`LocusLineageCert`] from an
/// authorized parent locus (`parent.capabilities.can_spawn == true`).
#[derive(Debug, Clone)]
pub struct ChildDelegationRequest<'a> {
    pub cert_id: Option<&'a str>,
    pub child_locus_id: &'a str,
    pub child_ed25519_public_key_b64: &'a str,
    pub child_x25519_public_key_b64: &'a str,
    pub requested_capabilities: LocusCapabilityMask,
    pub fencing_epoch: u64,
    pub revocation_epoch: u64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
}

/// Verified offline summary of an authenticated NOEMA lineage certificate chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedLineage {
    pub field_root_id: String,
    pub root_locus_id: String,
    pub leaf_locus_id: String,
    pub lineage_depth: u16,
    pub effective_capabilities: LocusCapabilityMask,
    pub leaf_ed25519_pk: [u8; 32],
    pub leaf_x25519_pk: [u8; 32],
    pub min_cert_revocation_epoch: u64,
    pub leaf_fencing_epoch: u64,
    pub effective_expires_at: String,
}

/// Parameters for signing a monotonic [`SovereigntyLease`].
#[derive(Debug, Clone)]
pub struct SovereigntyLeaseParams<'a> {
    pub lease_id: &'a str,
    pub previous_prime_id: Option<&'a str>,
    pub fencing_epoch: u64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
    pub reason: &'a str,
}

/// Offline verification policy for [`verify_sovereignty_lease`].
#[derive(Debug, Clone)]
pub struct LeaseVerificationPolicy<'a> {
    pub min_revocation_epoch: u64,
    pub min_fencing_epoch: u64,
    pub previous_lease: Option<&'a SovereigntyLease>,
    pub now_rfc3339: &'a str,
}

/// Verified offline outcome returned by [`verify_sovereignty_lease`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSovereigntyLease {
    pub lease_id: String,
    pub field_root_id: String,
    pub issuer_locus_id: String,
    pub holder_locus_id: String,
    pub fencing_epoch: u64,
}

/// Signs an offline attenuated child [`LocusLineageCert`] at `parent_cert.lineage_depth + 1`.
///
/// Rejects delegation if:
/// - `parent_cert.capabilities.can_spawn` is `false`;
/// - `parent_keypair` does not match `parent_cert.ed25519_public_key_b64`;
/// - `req.requested_capabilities` attempts to amplify any bit beyond `parent_cert.capabilities`;
/// - `req.revocation_epoch < parent_cert.revocation_epoch`;
/// - timestamps or child public keys are malformed.
pub fn delegate_child_locus(
    parent_keypair: &NoemaKeypair,
    parent_cert: &LocusLineageCert,
    req: &ChildDelegationRequest<'_>,
) -> Result<LocusLineageCert, CoreError> {
    if !parent_cert.capabilities.can_spawn {
        return Err(CoreError::NoemaLineage(format!(
            "parent locus '{}' lacks can_spawn capability and cannot delegate children",
            parent_cert.locus_id
        )));
    }
    if parent_keypair.ed25519_public_key_b64() != parent_cert.ed25519_public_key_b64 {
        return Err(CoreError::NoemaLineage(format!(
            "parent keypair Ed25519 public key does not match parent cert '{}'",
            parent_cert.cert_id
        )));
    }

    let child_locus_id = req.child_locus_id.trim();
    if child_locus_id.is_empty() {
        return Err(CoreError::NoemaLineage(
            "child_locus_id must not be empty".to_string(),
        ));
    }
    if child_locus_id == parent_cert.locus_id {
        return Err(CoreError::NoemaLineage(format!(
            "child_locus_id '{child_locus_id}' must differ from parent locus_id"
        )));
    }

    if !req
        .requested_capabilities
        .is_subset_of(&parent_cert.capabilities)
    {
        return Err(CoreError::NoemaLineage(format!(
            "capability escalation rejected for child '{child_locus_id}': requested capabilities exceed parent '{}'",
            parent_cert.locus_id
        )));
    }
    let child_caps = req
        .requested_capabilities
        .intersect(&parent_cert.capabilities);

    let child_ed_pk: [u8; 32] =
        b64_decode_fixed("childEd25519PublicKeyB64", req.child_ed25519_public_key_b64)?;
    VerifyingKey::from_bytes(&child_ed_pk).map_err(|err| {
        CoreError::NoemaCrypto(format!("invalid child Ed25519 public key: {err}"))
    })?;
    let child_x_pk: [u8; 32] =
        b64_decode_fixed("childX25519PublicKeyB64", req.child_x25519_public_key_b64)?;
    if is_all_zero(&child_x_pk) {
        return Err(CoreError::NoemaCrypto(
            "child X25519 public key must not be all-zero".to_string(),
        ));
    }

    if req.revocation_epoch < parent_cert.revocation_epoch {
        return Err(CoreError::NoemaLineage(format!(
            "child revocation_epoch {} cannot regress below parent {}",
            req.revocation_epoch, parent_cert.revocation_epoch
        )));
    }

    let issued_dt = parse_rfc3339_utc("issuedAt", req.issued_at)?;
    let expires_dt = parse_rfc3339_utc("expiresAt", req.expires_at)?;
    if expires_dt <= issued_dt {
        return Err(CoreError::NoemaLineage(
            "child certificate expiresAt must be strictly later than issuedAt".to_string(),
        ));
    }

    let next_depth = parent_cert.lineage_depth.checked_add(1).ok_or_else(|| {
        CoreError::NoemaLineage("lineage depth overflow (max u16 exceeded)".to_string())
    })?;

    let cert_id = match req.cert_id {
        Some(explicit) if !explicit.trim().is_empty() => explicit.trim().to_string(),
        _ => {
            let hash = sha256_hex(
                format!(
                    "{}:{}:{child_locus_id}:{next_depth}:{}",
                    parent_cert.field_root_id, parent_cert.locus_id, req.fencing_epoch
                )
                .as_bytes(),
            );
            format!("cert-d{next_depth}-{}", hash.get(..12).unwrap_or(&hash))
        }
    };

    let mut cert = LocusLineageCert {
        cert_id,
        field_root_id: parent_cert.field_root_id.clone(),
        locus_id: child_locus_id.to_string(),
        parent_locus_id: Some(parent_cert.locus_id.clone()),
        lineage_depth: next_depth,
        ed25519_public_key_b64: req.child_ed25519_public_key_b64.to_string(),
        x25519_public_key_b64: req.child_x25519_public_key_b64.to_string(),
        capabilities: child_caps,
        fencing_epoch: req.fencing_epoch,
        revocation_epoch: req.revocation_epoch,
        issued_at: req.issued_at.to_string(),
        expires_at: req.expires_at.to_string(),
        issuer_signature_b64: String::new(),
    };
    cert.issuer_signature_b64 = parent_keypair.sign_b64(cert.canonical_signing_string().as_bytes());

    cert.validate_delegation_from(parent_cert)
        .map_err(CoreError::NoemaLineage)?;
    Ok(cert)
}

/// Fully offline verification of a recursive NOEMA lineage certificate chain (`0 -> 1 -> ... -> D`).
///
/// Verifies at every link:
/// - Root trust anchor binding (`expected_field_root_id` and `root_ed25519_pk`);
/// - Ed25519 cryptographic signature by the immediate parent (self-signed at depth 0);
/// - Structural delegation continuity (`parent_locus_id`, `depth + 1`, non-cyclic locus IDs);
/// - Parent `can_spawn == true` and strict monotonic capability attenuation;
/// - Branch revocation cutoff (`cert.revocation_epoch >= min_revocation_epoch`);
/// - Strict RFC 3339 validity window (`issued_at <= now < expires_at`).
pub fn verify_lineage_chain(
    chain: &[LocusLineageCert],
    expected_field_root_id: &str,
    root_ed25519_pk: &[u8; 32],
    min_revocation_epoch: u64,
    now_rfc3339: &str,
) -> Result<VerifiedLineage, CoreError> {
    let Some(root) = chain.first() else {
        return Err(CoreError::NoemaLineage(
            "lineage certificate chain must not be empty".to_string(),
        ));
    };
    let expected_root = expected_field_root_id.trim();
    if expected_root.is_empty() {
        return Err(CoreError::NoemaLineage(
            "expected_field_root_id must not be empty".to_string(),
        ));
    }

    let now = parse_rfc3339_utc("now_rfc3339", now_rfc3339)?;
    VerifyingKey::from_bytes(root_ed25519_pk)
        .map_err(|err| CoreError::NoemaCrypto(format!("invalid root Ed25519 public key: {err}")))?;

    // Validate depth-0 root certificate.
    if root.field_root_id != expected_root {
        return Err(CoreError::NoemaLineage(format!(
            "root cert '{}' fieldRootId '{}' does not match expected '{expected_root}'",
            root.cert_id, root.field_root_id
        )));
    }
    if root.lineage_depth != 0 {
        return Err(CoreError::NoemaLineage(format!(
            "root cert '{}' must have lineageDepth == 0 (observed {})",
            root.cert_id, root.lineage_depth
        )));
    }
    if root.parent_locus_id.is_some() {
        return Err(CoreError::NoemaLineage(format!(
            "root cert '{}' must not declare parentLocusId",
            root.cert_id
        )));
    }
    if root.locus_id.trim().is_empty() || root.cert_id.trim().is_empty() {
        return Err(CoreError::NoemaLineage(
            "root cert must have non-empty certId and locusId".to_string(),
        ));
    }

    let root_cert_ed_pk: [u8; 32] =
        b64_decode_fixed("ed25519PublicKeyB64", &root.ed25519_public_key_b64)?;
    if &root_cert_ed_pk != root_ed25519_pk {
        return Err(CoreError::NoemaLineage(format!(
            "root cert '{}' Ed25519 public key does not match trusted field root anchor",
            root.cert_id
        )));
    }
    let mut current_x_pk: [u8; 32] =
        b64_decode_fixed("x25519PublicKeyB64", &root.x25519_public_key_b64)?;
    if is_all_zero(&current_x_pk) {
        return Err(CoreError::NoemaCrypto(format!(
            "root cert '{}' X25519 public key must not be all-zero",
            root.cert_id
        )));
    }

    if root.revocation_epoch < min_revocation_epoch {
        return Err(CoreError::NoemaLineage(format!(
            "root cert '{}' revoked: revocationEpoch {} < min_revocation_epoch {min_revocation_epoch}",
            root.cert_id, root.revocation_epoch
        )));
    }
    let mut min_expires_dt = verify_cert_validity_window(root, now)?;
    verify_ed25519_sig(
        root_ed25519_pk,
        root.canonical_signing_string().as_bytes(),
        &root.issuer_signature_b64,
        &format!("root cert '{}'", root.cert_id),
    )?;

    let mut seen_loci: BTreeSet<&str> = BTreeSet::new();
    seen_loci.insert(root.locus_id.as_str());

    let mut current_ed_pk = root_cert_ed_pk;
    let mut effective_caps = root.capabilities;
    let mut min_cert_revocation = root.revocation_epoch;

    // Validate each delegated child link (1 ..= D).
    for window in chain.windows(2) {
        let parent = &window[0];
        let child = &window[1];

        if !parent.capabilities.can_spawn {
            return Err(CoreError::NoemaLineage(format!(
                "lineage cert '{}' parent '{}' lacks can_spawn capability",
                child.cert_id, parent.locus_id
            )));
        }

        child
            .validate_delegation_from(parent)
            .map_err(CoreError::NoemaLineage)?;

        if !seen_loci.insert(child.locus_id.as_str()) {
            return Err(CoreError::NoemaLineage(format!(
                "cycle detected in lineage chain: duplicate locusId '{}'",
                child.locus_id
            )));
        }

        if child.revocation_epoch < min_revocation_epoch {
            return Err(CoreError::NoemaLineage(format!(
                "lineage branch revoked at cert '{}': revocationEpoch {} < min_revocation_epoch {min_revocation_epoch}",
                child.cert_id, child.revocation_epoch
            )));
        }
        let child_exp = verify_cert_validity_window(child, now)?;
        if child_exp < min_expires_dt {
            min_expires_dt = child_exp;
        }

        verify_ed25519_sig(
            &current_ed_pk,
            child.canonical_signing_string().as_bytes(),
            &child.issuer_signature_b64,
            &format!(
                "child cert '{}' issued by '{}'",
                child.cert_id, parent.locus_id
            ),
        )?;

        let child_ed_pk: [u8; 32] =
            b64_decode_fixed("ed25519PublicKeyB64", &child.ed25519_public_key_b64)?;
        VerifyingKey::from_bytes(&child_ed_pk).map_err(|err| {
            CoreError::NoemaCrypto(format!(
                "invalid Ed25519 public key in cert '{}': {err}",
                child.cert_id
            ))
        })?;
        let child_x_pk: [u8; 32] =
            b64_decode_fixed("x25519PublicKeyB64", &child.x25519_public_key_b64)?;
        if is_all_zero(&child_x_pk) {
            return Err(CoreError::NoemaCrypto(format!(
                "cert '{}' X25519 public key must not be all-zero",
                child.cert_id
            )));
        }

        effective_caps = child.capabilities.intersect(&effective_caps);
        min_cert_revocation = min_cert_revocation.min(child.revocation_epoch);
        current_ed_pk = child_ed_pk;
        current_x_pk = child_x_pk;
    }

    let Some(leaf) = chain.last() else {
        return Err(CoreError::NoemaLineage(
            "lineage certificate chain unexpectedly empty".to_string(),
        ));
    };

    Ok(VerifiedLineage {
        field_root_id: root.field_root_id.clone(),
        root_locus_id: root.locus_id.clone(),
        leaf_locus_id: leaf.locus_id.clone(),
        lineage_depth: leaf.lineage_depth,
        effective_capabilities: effective_caps,
        leaf_ed25519_pk: current_ed_pk,
        leaf_x25519_pk: current_x_pk,
        min_cert_revocation_epoch: min_cert_revocation,
        leaf_fencing_epoch: leaf.fencing_epoch,
        effective_expires_at: min_expires_dt.to_rfc3339(),
    })
}

/// Issues and signs a monotonic Fencing Epoch [`SovereigntyLease`].
///
/// Requires both the authorizing issuer and the target holder to possess verified
/// lineage chains under `root_ed25519_pk` with `can_promote_prime == true`, and
/// strictly advances `fencing_epoch` beyond `previous_lease` when provided.
pub fn sign_sovereignty_lease(
    issuer_keypair: &NoemaKeypair,
    issuer_lineage_chain: &[LocusLineageCert],
    holder_lineage_chain: &[LocusLineageCert],
    root_ed25519_pk: &[u8; 32],
    min_revocation_epoch: u64,
    previous_lease: Option<&SovereigntyLease>,
    params: &SovereigntyLeaseParams<'_>,
) -> Result<SovereigntyLease, CoreError> {
    let lease_id = params.lease_id.trim();
    let reason = params.reason.trim();
    if lease_id.is_empty() || reason.is_empty() {
        return Err(CoreError::NoemaLineage(
            "sovereignty lease requires non-empty lease_id and reason".to_string(),
        ));
    }

    let issued_dt = parse_rfc3339_utc("issuedAt", params.issued_at)?;
    let expires_dt = parse_rfc3339_utc("expiresAt", params.expires_at)?;
    if expires_dt <= issued_dt {
        return Err(CoreError::NoemaLineage(
            "sovereignty lease expiresAt must be strictly later than issuedAt".to_string(),
        ));
    }

    let Some(issuer_root) = issuer_lineage_chain.first() else {
        return Err(CoreError::NoemaLineage(
            "issuer lineage chain must not be empty".to_string(),
        ));
    };
    let field_root_id = issuer_root.field_root_id.as_str();

    let verified_issuer = verify_lineage_chain(
        issuer_lineage_chain,
        field_root_id,
        root_ed25519_pk,
        min_revocation_epoch,
        params.issued_at,
    )?;
    if issuer_keypair.ed25519_public_key_bytes() != verified_issuer.leaf_ed25519_pk {
        return Err(CoreError::NoemaLineage(
            "issuer keypair does not match issuer lineage chain leaf key".to_string(),
        ));
    }
    if !verified_issuer.effective_capabilities.can_promote_prime {
        return Err(CoreError::NoemaLineage(format!(
            "issuer locus '{}' lacks can_promote_prime capability",
            verified_issuer.leaf_locus_id
        )));
    }

    let verified_holder = verify_lineage_chain(
        holder_lineage_chain,
        field_root_id,
        root_ed25519_pk,
        min_revocation_epoch,
        params.issued_at,
    )?;
    if !verified_holder.effective_capabilities.can_promote_prime {
        return Err(CoreError::NoemaLineage(format!(
            "holder locus '{}' lacks can_promote_prime capability and cannot hold SovereigntyLease",
            verified_holder.leaf_locus_id
        )));
    }

    if let Some(prev) = previous_lease {
        if prev.field_root_id != field_root_id {
            return Err(CoreError::NoemaLineage(format!(
                "previous lease fieldRootId '{}' does not match '{field_root_id}'",
                prev.field_root_id
            )));
        }
        if params.fencing_epoch <= prev.fencing_epoch {
            return Err(CoreError::NoemaLineage(format!(
                "fencing_epoch {} must strictly exceed previous lease epoch {}",
                params.fencing_epoch, prev.fencing_epoch
            )));
        }
    }

    let mut lease = SovereigntyLease {
        lease_id: lease_id.to_string(),
        field_root_id: field_root_id.to_string(),
        holder_locus_id: verified_holder.leaf_locus_id,
        previous_prime_id: params.previous_prime_id.map(ToString::to_string),
        fencing_epoch: params.fencing_epoch,
        issued_at: params.issued_at.to_string(),
        expires_at: params.expires_at.to_string(),
        reason: reason.to_string(),
        signature_b64: String::new(),
    };
    lease.signature_b64 = issuer_keypair.sign_b64(lease.canonical_signing_string().as_bytes());
    Ok(lease)
}

/// Offline verification of a [`SovereigntyLease`] against trusted issuer/holder lineage
/// chains, monotonic fencing epoch bounds, validity window, and Ed25519 signature.
pub fn verify_sovereignty_lease(
    lease: &SovereigntyLease,
    issuer_lineage_chain: &[LocusLineageCert],
    holder_lineage_chain: &[LocusLineageCert],
    expected_field_root_id: &str,
    root_ed25519_pk: &[u8; 32],
    policy: &LeaseVerificationPolicy<'_>,
) -> Result<VerifiedSovereigntyLease, CoreError> {
    if lease.lease_id.trim().is_empty() || lease.reason.trim().is_empty() {
        return Err(CoreError::NoemaLineage(
            "sovereignty lease must have non-empty leaseId and reason".to_string(),
        ));
    }
    if lease.field_root_id != expected_field_root_id {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' fieldRootId '{}' does not match expected '{expected_field_root_id}'",
            lease.lease_id, lease.field_root_id
        )));
    }
    if lease.fencing_epoch < policy.min_fencing_epoch {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' fencingEpoch {} is below minimum required epoch {}",
            lease.lease_id, lease.fencing_epoch, policy.min_fencing_epoch
        )));
    }
    if let Some(prev) = policy.previous_lease {
        if !lease.supersedes(prev) {
            return Err(CoreError::NoemaLineage(format!(
                "lease '{}' (epoch {}) does not strictly supersede previous lease '{}' (epoch {})",
                lease.lease_id, lease.fencing_epoch, prev.lease_id, prev.fencing_epoch
            )));
        }
    }

    let now = parse_rfc3339_utc("now_rfc3339", policy.now_rfc3339)?;
    let issued_dt = parse_rfc3339_utc("issuedAt", &lease.issued_at)?;
    let expires_dt = parse_rfc3339_utc("expiresAt", &lease.expires_at)?;
    if expires_dt <= issued_dt {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' expiresAt must be strictly later than issuedAt",
            lease.lease_id
        )));
    }
    if now < issued_dt || now >= expires_dt {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' is outside its validity window [{} .. {}) at {}",
            lease.lease_id, lease.issued_at, lease.expires_at, policy.now_rfc3339
        )));
    }

    let verified_issuer = verify_lineage_chain(
        issuer_lineage_chain,
        expected_field_root_id,
        root_ed25519_pk,
        policy.min_revocation_epoch,
        policy.now_rfc3339,
    )?;
    if !verified_issuer.effective_capabilities.can_promote_prime {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' issuer '{}' lacks can_promote_prime capability",
            lease.lease_id, verified_issuer.leaf_locus_id
        )));
    }

    let verified_holder = verify_lineage_chain(
        holder_lineage_chain,
        expected_field_root_id,
        root_ed25519_pk,
        policy.min_revocation_epoch,
        policy.now_rfc3339,
    )?;
    if !verified_holder.effective_capabilities.can_promote_prime {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' holder '{}' lacks can_promote_prime capability",
            lease.lease_id, verified_holder.leaf_locus_id
        )));
    }
    if lease.holder_locus_id != verified_holder.leaf_locus_id {
        return Err(CoreError::NoemaLineage(format!(
            "lease '{}' holderLocusId '{}' does not match verified holder chain leaf '{}'",
            lease.lease_id, lease.holder_locus_id, verified_holder.leaf_locus_id
        )));
    }

    verify_ed25519_sig(
        &verified_issuer.leaf_ed25519_pk,
        lease.canonical_signing_string().as_bytes(),
        &lease.signature_b64,
        &format!("sovereignty lease '{}'", lease.lease_id),
    )?;

    Ok(VerifiedSovereigntyLease {
        lease_id: lease.lease_id.clone(),
        field_root_id: lease.field_root_id.clone(),
        issuer_locus_id: verified_issuer.leaf_locus_id,
        holder_locus_id: verified_holder.leaf_locus_id,
        fencing_epoch: lease.fencing_epoch,
    })
}

fn verify_cert_validity_window(
    cert: &LocusLineageCert,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<chrono::DateTime<chrono::Utc>, CoreError> {
    let issued_dt = parse_rfc3339_utc("issuedAt", &cert.issued_at)?;
    let expires_dt = parse_rfc3339_utc("expiresAt", &cert.expires_at)?;
    if expires_dt <= issued_dt {
        return Err(CoreError::NoemaLineage(format!(
            "lineage cert '{}' has invalid validity window (expiresAt <= issuedAt)",
            cert.cert_id
        )));
    }
    if now < issued_dt {
        return Err(CoreError::NoemaLineage(format!(
            "lineage cert '{}' is not yet valid (issuedAt={})",
            cert.cert_id, cert.issued_at
        )));
    }
    if now >= expires_dt {
        return Err(CoreError::NoemaLineage(format!(
            "lineage cert '{}' expired at {}",
            cert.cert_id, cert.expires_at
        )));
    }
    Ok(expires_dt)
}
