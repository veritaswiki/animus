//! Local zero-network Animus Sovereign Cipher (`noema-cipher/v1` / NSRP) cryptographic
//! self-test runner invoked by `animus field cipher-selftest` (alias `animus noema cipher-selftest`).
//!
//! Exercises live in-memory Field Root identity generation, multi-depth offline
//! lineage delegation, mutual X25519 + Ed25519 NSRP handshake, 20-round double
//! ratchet with real X25519 DH rekey rotations, and active rejection of replay,
//! stale `fencing_epoch`, `cognitive_prefix_hash` drift, cross-locus crosstalk,
//! and ciphertext / AAD tampering attacks.

use std::time::Instant;

use animus_protocol::security::sha256_hex;
use animus_protocol::{LocusCapabilityMask, NOEMA_CIPHER_PROTOCOL};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::noema::identity::{FieldRootKeystore, NoemaKeypair};
use crate::noema::lineage::{delegate_child_locus, verify_lineage_chain, ChildDelegationRequest};
use crate::noema::ratchet::{
    HandshakeAcceptConfig, HandshakeInitConfig, NoemaSessionInitiator, NoemaSessionResponder,
};

/// Result for a single adversarial rejection probe in [`NoemaCipherSelfTestReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttackCheckOutcome {
    pub attack: String,
    pub rejected: bool,
    pub detail: String,
}

/// Structured JSON report emitted by [`run_cipher_selftest`] (`animus field cipher-selftest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaCipherSelfTestReport {
    pub protocol: String,
    pub all_passed: bool,
    pub field_root_id: String,
    pub session_id: String,
    pub lineage_depth_verified: u16,
    pub hybrid_pq_kem_slot: String,
    pub handshake_verified: bool,
    pub ratchet_rounds_completed: u64,
    pub dh_ratchet_rotations: u64,
    pub session_key_fingerprint: String,
    pub attacks_blocked: Vec<AttackCheckOutcome>,
    pub duration_ms: u64,
}

/// Runs a complete, zero-network Animus Sovereign Cipher (`noema-cipher/v1`) cryptographic
/// self-test in memory and returns a structured [`NoemaCipherSelfTestReport`].
pub fn run_cipher_selftest() -> Result<NoemaCipherSelfTestReport, CoreError> {
    let started = Instant::now();

    // 1. In-memory Field Root + 2-hop recursive lineage (Prime depth 0 -> Shadow depth 1 -> Fork depth 2).
    let root_store = FieldRootKeystore::in_memory()?;
    let now = Utc::now();
    let now_str = now.to_rfc3339();
    let expires_str = (now + Duration::hours(1)).to_rfc3339();
    let root_pk = root_store.root_ed25519_public_key();
    let field_root_id = root_store.field_root_id().to_string();
    let root_cert = root_store.root_cert().clone();

    let shadow_kp = NoemaKeypair::generate()?;
    let shadow_ed_b64 = shadow_kp.ed25519_public_key_b64();
    let shadow_x_b64 = shadow_kp.x25519_public_key_b64();
    let shadow_caps = LocusCapabilityMask {
        can_spawn: true,
        can_promote_prime: true,
        can_read_memory: true,
        can_mutate_code: false,
        can_hot_upgrade: false,
    };
    let shadow_cert = delegate_child_locus(
        root_store.keypair(),
        &root_cert,
        &ChildDelegationRequest {
            cert_id: Some("cert-selftest-shadow-d1"),
            child_locus_id: "locus-selftest-shadow",
            child_ed25519_public_key_b64: &shadow_ed_b64,
            child_x25519_public_key_b64: &shadow_x_b64,
            requested_capabilities: shadow_caps,
            fencing_epoch: 10,
            revocation_epoch: 1,
            issued_at: &now_str,
            expires_at: &expires_str,
        },
    )?;

    let fork_kp = NoemaKeypair::generate()?;
    let fork_ed_b64 = fork_kp.ed25519_public_key_b64();
    let fork_x_b64 = fork_kp.x25519_public_key_b64();
    let fork_cert = delegate_child_locus(
        &shadow_kp,
        &shadow_cert,
        &ChildDelegationRequest {
            cert_id: Some("cert-selftest-fork-d2"),
            child_locus_id: "locus-selftest-fork",
            child_ed25519_public_key_b64: &fork_ed_b64,
            child_x25519_public_key_b64: &fork_x_b64,
            requested_capabilities: LocusCapabilityMask {
                can_spawn: false,
                can_promote_prime: false,
                can_read_memory: true,
                can_mutate_code: false,
                can_hot_upgrade: false,
            },
            fencing_epoch: 10,
            revocation_epoch: 1,
            issued_at: &now_str,
            expires_at: &expires_str,
        },
    )?;

    let fork_chain = vec![root_cert.clone(), shadow_cert, fork_cert];
    let verified_fork = verify_lineage_chain(&fork_chain, &field_root_id, &root_pk, 1, &now_str)?;

    // 2. Mutual ephemeral X25519 + Ed25519 NSRP handshake (Prime <-> Depth-2 Fork).
    let cognitive_prefix_hash = sha256_hex(b"noema-selftest-cognitive-prefix-v1");
    let task_lineage_hash = sha256_hex(b"noema-selftest-task-lineage-v1");
    let pq_slot = "ml-kem-768-slot-reserved";

    let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
        root_store.keypair(),
        HandshakeInitConfig {
            local_lineage_chain: vec![root_cert],
            responder_locus_id: "locus-selftest-fork",
            session_id: None,
            fencing_epoch: 10,
            cognitive_prefix_hash: &cognitive_prefix_hash,
            hybrid_pq_kem_slot: Some(pq_slot),
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            now_rfc3339: &now_str,
        },
    )?;

    let (mut responder_session, ack_msg) = NoemaSessionResponder::accept_handshake(
        &init_msg,
        &fork_kp,
        HandshakeAcceptConfig {
            local_lineage_chain: fork_chain,
            expected_field_root_id: &field_root_id,
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            min_fencing_epoch: 10,
            expected_cognitive_prefix_hash: &cognitive_prefix_hash,
            hybrid_pq_kem_slot: Some(pq_slot),
            now_rfc3339: &now_str,
        },
    )?;
    let mut initiator_session = initiator.complete_handshake(&ack_msg, &now_str)?;

    // Configure DH ratchet interval = 6 so 20 rounds trigger multiple real X25519 DH rekeys.
    initiator_session.set_dh_ratchet_interval(6);
    responder_session.set_dh_ratchet_interval(6);

    // 3. Execute 20 bidirectional double-ratchet rounds across real DH rekeys.
    let mut last_inbound_to_resp = None;
    for round in 1..=20u64 {
        let epoch = 10 + (round / 5);
        let msg_a = format!("noema-selftest-p2f-round-{round}");
        let env_a = initiator_session.seal(
            msg_a.as_bytes(),
            &cognitive_prefix_hash,
            &task_lineage_hash,
            epoch,
        )?;
        let opened_a = responder_session.open(&env_a, &cognitive_prefix_hash, epoch)?;
        if opened_a != msg_a.as_bytes() {
            return Err(CoreError::NoemaCipherRejected(format!(
                "plaintext mismatch on forward round {round}"
            )));
        }
        last_inbound_to_resp = Some((env_a, epoch));

        let msg_b = format!("noema-selftest-f2p-round-{round}");
        let env_b = responder_session.seal(
            msg_b.as_bytes(),
            &cognitive_prefix_hash,
            &task_lineage_hash,
            epoch,
        )?;
        let opened_b = initiator_session.open(&env_b, &cognitive_prefix_hash, epoch)?;
        if opened_b != msg_b.as_bytes() {
            return Err(CoreError::NoemaCipherRejected(format!(
                "plaintext mismatch on reverse round {round}"
            )));
        }
    }

    let dh_rotations =
        initiator_session.send_dh_ratchet_count() + responder_session.send_dh_ratchet_count();
    if dh_rotations < 2 {
        return Err(CoreError::NoemaCipherRejected(format!(
            "expected >= 2 real X25519 DH ratchet rotations, observed {dh_rotations}"
        )));
    }

    // 4. Adversarial attack interception checks (must ALL be rejected without breaking session!).
    let mut attacks_blocked = Vec::with_capacity(5);

    // 4a. Replay previously consumed envelope.
    let Some((replayed_env, replay_epoch)) = last_inbound_to_resp else {
        return Err(CoreError::NoemaCipherRejected(
            "missing envelope for replay selftest".to_string(),
        ));
    };
    let replay_res = responder_session.open(&replayed_env, &cognitive_prefix_hash, replay_epoch);
    attacks_blocked.push(record_attack("replay_consumed_ratchet_step", replay_res));

    // 4b. Stale fencing_epoch injection.
    let stale_env = initiator_session.seal(
        b"stale-epoch-probe",
        &cognitive_prefix_hash,
        &task_lineage_hash,
        9,
    )?;
    let stale_res = responder_session.open(&stale_env, &cognitive_prefix_hash, 14);
    attacks_blocked.push(record_attack("stale_fencing_epoch", stale_res));

    // 4c. Cognitive prefix hash drift (AEAD authentication must reject).
    let drifted_prefix = sha256_hex(b"drifted-cognitive-prefix-adversary");
    let drift_env = initiator_session.seal(
        b"cognitive-prefix-probe",
        &cognitive_prefix_hash,
        &task_lineage_hash,
        15,
    )?;
    let drift_res = responder_session.open(&drift_env, &drifted_prefix, 15);
    attacks_blocked.push(record_attack("cognitive_prefix_drift_aead", drift_res));

    // 4d. Cross-locus receiver mismatch.
    let mut misrouted_env = drift_env.clone();
    misrouted_env.receiver_locus_id = "locus-other-standby".to_string();
    misrouted_env.aad_digest_hex = misrouted_env.compute_aad_digest_hex();
    let cross_res = responder_session.open(&misrouted_env, &cognitive_prefix_hash, 15);
    attacks_blocked.push(record_attack("cross_locus_receiver_mismatch", cross_res));

    // 4e. Ciphertext bit-flip tamper (Poly1305 tag rejection).
    let mut tampered_env = drift_env.clone();
    tampered_env.ciphertext_b64 = flip_first_b64_char(&tampered_env.ciphertext_b64);
    let tamper_res = responder_session.open(&tampered_env, &cognitive_prefix_hash, 15);
    attacks_blocked.push(record_attack("ciphertext_bitflip_aead", tamper_res));

    // Confirm transactional resilience: the genuine envelope still opens after all 5 attacks failed.
    let recovered = responder_session.open(&drift_env, &cognitive_prefix_hash, 15)?;
    let post_attack_intact = recovered == b"cognitive-prefix-probe";

    let all_attacks_rejected = attacks_blocked.iter().all(|c| c.rejected);
    let all_passed = all_attacks_rejected && post_attack_intact && dh_rotations >= 2;
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    Ok(NoemaCipherSelfTestReport {
        protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
        all_passed,
        field_root_id,
        session_id: initiator_session.session_id().to_string(),
        lineage_depth_verified: verified_fork.lineage_depth,
        hybrid_pq_kem_slot: pq_slot.to_string(),
        handshake_verified: true,
        ratchet_rounds_completed: 20,
        dh_ratchet_rotations: dh_rotations,
        session_key_fingerprint: initiator_session.session_key_fingerprint(),
        attacks_blocked,
        duration_ms,
    })
}

fn record_attack(name: &str, outcome: Result<Vec<u8>, CoreError>) -> AttackCheckOutcome {
    match outcome {
        Err(err) => AttackCheckOutcome {
            attack: name.to_string(),
            rejected: true,
            detail: err.to_string(),
        },
        Ok(_) => AttackCheckOutcome {
            attack: name.to_string(),
            rejected: false,
            detail: "UNEXPECTEDLY ACCEPTED".to_string(),
        },
    }
}

fn flip_first_b64_char(encoded: &str) -> String {
    let mut chars: Vec<char> = encoded.chars().collect();
    if let Some(first) = chars.first_mut() {
        *first = if *first == 'A' { 'B' } else { 'A' };
    }
    chars.into_iter().collect()
}
