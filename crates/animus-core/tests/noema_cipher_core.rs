//! Comprehensive cryptographic, lineage, double-ratchet, attack-rejection,
//! encrypted cognitive checkpoint, and golden contract integration tests for
//! Project NOEMA (`animus_core::noema`).

use std::fs;
use std::path::PathBuf;

use animus_core::fs_util::{read_permissions_mode, set_permissions_mode};
use animus_core::noema::{
    compute_handshake_transcript_hash, delegate_child_locus, derive_field_root_id, open_checkpoint,
    run_cipher_selftest, seal_checkpoint, sign_sovereignty_lease, verify_and_decrypt_with_key,
    verify_lineage_chain, verify_sovereignty_lease, ChildDelegationRequest, FieldRootKeystore,
    HandshakeAcceptConfig, HandshakeInitConfig, LeaseVerificationPolicy, NoemaKeypair,
    NoemaRatchetSession, NoemaSessionInitiator, NoemaSessionResponder, SovereigntyLeaseParams,
    DEFAULT_DH_RATCHET_INTERVAL,
};
use animus_core::self_improve::SelfPrRunStore;
use animus_core::{profile, CoreError, CoreRuntime};
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AcpProviderKind, AttributionVerdict, CausalMemoryEdge, Channel, DefectSeverity, DefectSource,
    LocusCapabilityMask, LocusLineageCert, NoemaHandshakeAck, NoemaHandshakeInit,
    NoemaSealedEnvelope, ProfileConfig, SelfCritiqueDefect, SelfPrRun, SelfPrStage,
    SkillIndexEntry, SovereigntyLease, VerificationLayerKind, VerificationLayerResult,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hkdf::Hkdf;
use sha2::Sha256;
use tempfile::tempdir;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroize;

fn sample_self_pr_run(run_id: &str, updated_at: &str, summary: &str) -> SelfPrRun {
    SelfPrRun {
        run_id: run_id.to_string(),
        created_at: "2026-06-01T12:00:00Z".to_string(),
        updated_at: updated_at.to_string(),
        stage: SelfPrStage::AwaitingApproval,
        dry_run: false,
        provider: AcpProviderKind::Antigravity,
        defect: SelfCritiqueDefect {
            defect_id: format!("def-{run_id}"),
            source: DefectSource::TranscriptFailure,
            severity: DefectSeverity::P1,
            title: "Ensure zero-downtime checkpoint parity".to_string(),
            description: "Shadow locus must preserve causal graph edges losslessly".to_string(),
            file_hint: Some("crates/animus-core/src/noema/checkpoint.rs".to_string()),
            line_hint: Some(120),
            evidence_hash: sha256_hex(run_id.as_bytes()),
            definition_of_done: "Encrypted checkpoint round-trips with zero loss".to_string(),
            recurrence_count: 1,
            score: 0.92,
        },
        worktree_branch: Some(format!("self-improve/{run_id}")),
        diff_sha256: Some(sha256_hex(b"diff-body")),
        attribution_verdict: AttributionVerdict::Attributed,
        verification_layers: vec![VerificationLayerResult {
            layer: VerificationLayerKind::UnitAndContractTests,
            passed: true,
            duration_ms: 210,
            summary: "All cryptographic tests green".to_string(),
        }],
        pr_url: Some("https://git.example.com/animus/animus/pull/99".to_string()),
        pr_number: Some(99),
        kill_date: Some("2026-07-01T00:00:00Z".to_string()),
        revert_rate_before: 0.05,
        revert_rate_after: Some(0.01),
        approval_challenge_id: None,
        summary: summary.to_string(),
    }
}

fn establish_pair(
    prefix_hash: &str,
    pq_slot: Option<&str>,
    fencing_epoch: u64,
) -> (NoemaRatchetSession, NoemaRatchetSession, String) {
    let now = "2026-06-15T12:00:00Z";
    let expires = "2026-07-15T12:00:00Z";

    let root_kp = NoemaKeypair::generate().unwrap();
    let root_pk = root_kp.ed25519_public_key_bytes();
    let field_root_id = root_kp.field_root_id();
    let root_cert = root_kp
        .issue_root_cert("locus-prime-01", fencing_epoch, 1, now, expires)
        .unwrap();

    // Delegate depth-1 -> depth-2 -> depth-3 responder chain to prove deep lineage handshakes.
    let l1_kp = NoemaKeypair::generate().unwrap();
    let l1_cert = delegate_child_locus(
        &root_kp,
        &root_cert,
        &ChildDelegationRequest {
            cert_id: Some("cert-l1"),
            child_locus_id: "locus-l1",
            child_ed25519_public_key_b64: &l1_kp.ed25519_public_key_b64(),
            child_x25519_public_key_b64: &l1_kp.x25519_public_key_b64(),
            requested_capabilities: LocusCapabilityMask {
                can_spawn: true,
                can_promote_prime: true,
                can_read_memory: true,
                can_mutate_code: true,
                can_hot_upgrade: false,
            },
            fencing_epoch,
            revocation_epoch: 1,
            issued_at: now,
            expires_at: expires,
        },
    )
    .unwrap();

    let l2_kp = NoemaKeypair::generate().unwrap();
    let l2_cert = delegate_child_locus(
        &l1_kp,
        &l1_cert,
        &ChildDelegationRequest {
            cert_id: Some("cert-l2"),
            child_locus_id: "locus-l2",
            child_ed25519_public_key_b64: &l2_kp.ed25519_public_key_b64(),
            child_x25519_public_key_b64: &l2_kp.x25519_public_key_b64(),
            requested_capabilities: LocusCapabilityMask {
                can_spawn: true,
                can_promote_prime: true,
                can_read_memory: true,
                can_mutate_code: false,
                can_hot_upgrade: false,
            },
            fencing_epoch,
            revocation_epoch: 1,
            issued_at: now,
            expires_at: expires,
        },
    )
    .unwrap();

    let shadow_kp = NoemaKeypair::generate().unwrap();
    let shadow_cert = delegate_child_locus(
        &l2_kp,
        &l2_cert,
        &ChildDelegationRequest {
            cert_id: Some("cert-shadow-d3"),
            child_locus_id: "locus-shadow-d3",
            child_ed25519_public_key_b64: &shadow_kp.ed25519_public_key_b64(),
            child_x25519_public_key_b64: &shadow_kp.x25519_public_key_b64(),
            requested_capabilities: LocusCapabilityMask::shadow_standby(),
            fencing_epoch,
            revocation_epoch: 1,
            issued_at: now,
            expires_at: expires,
        },
    )
    .unwrap();

    let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
        &root_kp,
        HandshakeInitConfig {
            local_lineage_chain: vec![root_cert.clone()],
            responder_locus_id: "locus-shadow-d3",
            session_id: None,
            fencing_epoch,
            cognitive_prefix_hash: prefix_hash,
            hybrid_pq_kem_slot: pq_slot,
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            now_rfc3339: now,
        },
    )
    .unwrap();

    let (resp_session, ack_msg) = NoemaSessionResponder::accept_handshake(
        &init_msg,
        &shadow_kp,
        HandshakeAcceptConfig {
            local_lineage_chain: vec![root_cert, l1_cert, l2_cert, shadow_cert],
            expected_field_root_id: &field_root_id,
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            min_fencing_epoch: fencing_epoch,
            expected_cognitive_prefix_hash: prefix_hash,
            hybrid_pq_kem_slot: pq_slot,
            now_rfc3339: now,
        },
    )
    .unwrap();

    let init_session = initiator.complete_handshake(&ack_msg, now).unwrap();
    (init_session, resp_session, field_root_id)
}

#[test]
fn field_root_keystore_persists_0600_out_of_repo_and_rejects_bad_modes() {
    let tmp = tempdir().unwrap();
    let profile_dir = tmp.path().join("noema-dev-profile");
    fs::create_dir_all(&profile_dir).unwrap();

    let store1 = FieldRootKeystore::open_or_create(&profile_dir).unwrap();
    let expected_id = derive_field_root_id(&store1.root_ed25519_public_key());
    assert!(expected_id.starts_with("noema-field-"));
    assert_eq!(expected_id.len(), "noema-field-".len() + 16);
    assert_eq!(store1.field_root_id(), expected_id);
    assert_eq!(store1.root_cert().lineage_depth, 0);
    assert!(store1.root_cert().parent_locus_id.is_none());

    // Debug output must never leak private key material.
    let dbg = format!("{:?}", store1.keypair());
    assert!(dbg.contains("[REDACTED]"));

    let key_path = store1.path().unwrap().to_path_buf();
    assert!(key_path.exists());
    #[cfg(unix)]
    {
        assert_eq!(read_permissions_mode(&key_path).unwrap(), Some(0o600));
        assert_eq!(
            read_permissions_mode(key_path.parent().unwrap()).unwrap(),
            Some(0o700)
        );
    }

    // Reopening must recover identical keys and field_root_id.
    let mut store2 = FieldRootKeystore::open_or_create(&profile_dir).unwrap();
    assert_eq!(store2.field_root_id(), store1.field_root_id());
    assert_eq!(
        store2.root_ed25519_public_key(),
        store1.root_ed25519_public_key()
    );
    assert_eq!(
        store2.keypair().x25519_public_key_bytes(),
        store1.keypair().x25519_public_key_bytes()
    );

    // Rotating root cert persists atomically.
    let rotated = store2.rotate_root_cert(5, 2, 90).unwrap();
    assert_eq!(rotated.fencing_epoch, 5);
    assert_eq!(rotated.revocation_epoch, 2);
    let store3 = FieldRootKeystore::open_or_create(&profile_dir).unwrap();
    assert_eq!(store3.root_cert().revocation_epoch, 2);

    // Loose 0644 permissions must fail closed.
    #[cfg(unix)]
    {
        set_permissions_mode(&key_path, 0o644).unwrap();
        let err = FieldRootKeystore::open_or_create(&profile_dir)
            .expect_err("0644 root-identity.json must be rejected");
        assert!(matches!(err, CoreError::PermissionViolation { .. }));
    }

    // Placing keystore inside a git repository must fail closed.
    let fake_repo = tmp.path().join("fake-git-repo");
    fs::create_dir_all(fake_repo.join(".git")).unwrap();
    let in_repo_err = FieldRootKeystore::open_or_create(fake_repo.join("profile"))
        .expect_err("keystore inside git repo must be rejected");
    assert!(matches!(in_repo_err, CoreError::ProfileInRepo { .. }));
}

#[test]
fn depth_5_recursive_lineage_chain_and_negative_security_cases() {
    let issued = "2026-06-01T12:00:00Z";
    let expires = "2026-07-01T12:00:00Z";
    let now = "2026-06-15T12:00:00Z";

    let root_kp = NoemaKeypair::generate().unwrap();
    let root_pk = root_kp.ed25519_public_key_bytes();
    let field_root_id = root_kp.field_root_id();
    let root_cert = root_kp
        .issue_root_cert("locus-root-d0", 10, 2, issued, expires)
        .unwrap();

    // Monotonically attenuated capabilities from depth 0 -> 1 -> 2 -> 3 -> 4 -> 5.
    let caps_by_depth = [
        // Depth 1: drops can_hot_upgrade
        LocusCapabilityMask {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: true,
            can_hot_upgrade: false,
        },
        // Depth 2: drops can_mutate_code
        LocusCapabilityMask {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        },
        // Depth 3: keeps spawn + promote + read
        LocusCapabilityMask {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        },
        // Depth 4: drops can_promote_prime (can still spawn read-only workers)
        LocusCapabilityMask {
            can_spawn: true,
            can_promote_prime: false,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        },
        // Depth 5: leaf worker (read-only, cannot spawn)
        LocusCapabilityMask {
            can_spawn: false,
            can_promote_prime: false,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        },
    ];

    let mut keypairs = vec![root_kp];
    let mut chain = vec![root_cert];

    for (idx, caps) in caps_by_depth.iter().enumerate() {
        let depth = idx + 1;
        let child_kp = NoemaKeypair::generate().unwrap();
        let child_id = format!("locus-level-{depth}");
        let cert_id = format!("cert-level-{depth}");
        let child_ed = child_kp.ed25519_public_key_b64();
        let child_x = child_kp.x25519_public_key_b64();

        let child_cert = delegate_child_locus(
            &keypairs[idx],
            &chain[idx],
            &ChildDelegationRequest {
                cert_id: Some(&cert_id),
                child_locus_id: &child_id,
                child_ed25519_public_key_b64: &child_ed,
                child_x25519_public_key_b64: &child_x,
                requested_capabilities: *caps,
                fencing_epoch: 10,
                revocation_epoch: if depth >= 3 { 3 } else { 2 },
                issued_at: issued,
                expires_at: expires,
            },
        )
        .unwrap();
        assert_eq!(child_cert.lineage_depth, depth as u16);
        keypairs.push(child_kp);
        chain.push(child_cert);
    }

    // 1. Positive: full depth-5 offline verification PASS.
    let verified = verify_lineage_chain(&chain, &field_root_id, &root_pk, 2, now).unwrap();
    assert_eq!(verified.lineage_depth, 5);
    assert_eq!(verified.leaf_locus_id, "locus-level-5");
    assert_eq!(verified.effective_capabilities, caps_by_depth[4]);
    assert_eq!(
        verified.leaf_ed25519_pk,
        keypairs[5].ed25519_public_key_bytes()
    );

    // 2. Negative: privilege escalation rejected by delegate_child_locus (L2 tries to grant can_mutate_code).
    let rogue_kp = NoemaKeypair::generate().unwrap();
    let escalated_err = delegate_child_locus(
        &keypairs[2],
        &chain[2],
        &ChildDelegationRequest {
            cert_id: Some("cert-escalated"),
            child_locus_id: "locus-rogue",
            child_ed25519_public_key_b64: &rogue_kp.ed25519_public_key_b64(),
            child_x25519_public_key_b64: &rogue_kp.x25519_public_key_b64(),
            requested_capabilities: LocusCapabilityMask {
                can_mutate_code: true,
                ..caps_by_depth[1]
            },
            fencing_epoch: 10,
            revocation_epoch: 3,
            issued_at: issued,
            expires_at: expires,
        },
    )
    .expect_err("privilege escalation must be rejected at delegation");
    assert!(matches!(escalated_err, CoreError::NoemaLineage(_)));

    // Also verify forged escalation cert signed directly by L2 is rejected offline by verify_lineage_chain.
    let mut forged_cert = chain[3].clone();
    forged_cert.capabilities.can_mutate_code = true;
    forged_cert.issuer_signature_b64 =
        keypairs[2].sign_b64(forged_cert.canonical_signing_string().as_bytes());
    let mut forged_chain = chain[..3].to_vec();
    forged_chain.push(forged_cert);
    assert!(verify_lineage_chain(&forged_chain, &field_root_id, &root_pk, 2, now).is_err());

    // 3. Negative: non-spawning leaf (depth 5, can_spawn=false) cannot delegate depth 6.
    let no_spawn_err = delegate_child_locus(
        &keypairs[5],
        &chain[5],
        &ChildDelegationRequest {
            cert_id: Some("cert-d6-denied"),
            child_locus_id: "locus-level-6",
            child_ed25519_public_key_b64: &rogue_kp.ed25519_public_key_b64(),
            child_x25519_public_key_b64: &rogue_kp.x25519_public_key_b64(),
            requested_capabilities: caps_by_depth[4],
            fencing_epoch: 10,
            revocation_epoch: 3,
            issued_at: issued,
            expires_at: expires,
        },
    )
    .expect_err("leaf without can_spawn must not delegate");
    assert!(matches!(no_spawn_err, CoreError::NoemaLineage(_)));

    // 4. Negative: revocation_epoch branch pruning (min_revocation_epoch = 3 prunes depth 0/1/2 with epoch 2).
    let revoked_err = verify_lineage_chain(&chain, &field_root_id, &root_pk, 3, now)
        .expect_err("revocation_epoch < min_revocation_epoch must prune branch");
    assert!(matches!(revoked_err, CoreError::NoemaLineage(_)));

    // 5. Negative: expired certificate rejected.
    let expired_err =
        verify_lineage_chain(&chain, &field_root_id, &root_pk, 2, "2026-07-02T00:00:00Z")
            .expect_err("expired chain must be rejected");
    assert!(matches!(expired_err, CoreError::NoemaLineage(_)));

    // 6. Negative: tampered signature rejected.
    let mut tampered = chain.clone();
    tampered[4].issuer_signature_b64 = keypairs[0].sign_b64(b"wrong-issuer-and-wrong-payload");
    let sig_err = verify_lineage_chain(&tampered, &field_root_id, &root_pk, 2, now)
        .expect_err("tampered Ed25519 signature must be rejected");
    assert!(matches!(sig_err, CoreError::NoemaLineage(_)));

    // 7. SovereigntyLease signing & verification (epoch 11 -> epoch 12 monotonic, non-promote rejected).
    let lease_11 = sign_sovereignty_lease(
        &keypairs[0],
        &chain[..1],
        &chain[..4], // depth-3 has can_promote_prime == true
        &root_pk,
        2,
        None,
        &SovereigntyLeaseParams {
            lease_id: "lease-epoch-11",
            previous_prime_id: Some("locus-root-d0"),
            fencing_epoch: 11,
            issued_at: now,
            expires_at: "2026-06-15T13:00:00Z",
            reason: "Handover sovereignty to verified depth-3 locus",
        },
    )
    .unwrap();
    let v11 = verify_sovereignty_lease(
        &lease_11,
        &chain[..1],
        &chain[..4],
        &field_root_id,
        &root_pk,
        &LeaseVerificationPolicy {
            min_revocation_epoch: 2,
            min_fencing_epoch: 11,
            previous_lease: None,
            now_rfc3339: "2026-06-15T12:10:00Z",
        },
    )
    .unwrap();
    assert_eq!(v11.holder_locus_id, "locus-level-3");
    assert_eq!(v11.fencing_epoch, 11);

    // Depth-4 lacks can_promote_prime -> MUST be rejected.
    let denied_holder = sign_sovereignty_lease(
        &keypairs[0],
        &chain[..1],
        &chain[..5],
        &root_pk,
        2,
        Some(&lease_11),
        &SovereigntyLeaseParams {
            lease_id: "lease-denied-d4",
            previous_prime_id: Some("locus-level-3"),
            fencing_epoch: 12,
            issued_at: now,
            expires_at: "2026-06-15T13:00:00Z",
            reason: "Unauthorized depth-4 promotion",
        },
    )
    .expect_err("holder lacking can_promote_prime must be rejected");
    assert!(matches!(denied_holder, CoreError::NoemaLineage(_)));

    // Epoch regression (epoch 11 <= previous epoch 11) -> MUST be rejected.
    let regressed_epoch = sign_sovereignty_lease(
        &keypairs[3],
        &chain[..4],
        &chain[..1],
        &root_pk,
        2,
        Some(&lease_11),
        &SovereigntyLeaseParams {
            lease_id: "lease-regressed",
            previous_prime_id: Some("locus-level-3"),
            fencing_epoch: 11,
            issued_at: now,
            expires_at: "2026-06-15T13:00:00Z",
            reason: "Epoch regression test",
        },
    )
    .expect_err("non-monotonic fencing_epoch must be rejected");
    assert!(matches!(regressed_epoch, CoreError::NoemaLineage(_)));
}

#[test]
fn nsrp_handshake_and_40_messages_across_two_real_dh_ratchets_and_simultaneous_rekey() {
    let prefix_hash = sha256_hex(b"noema-cognitive-prefix-40-msg-test");
    let task_hash = sha256_hex(b"noema-task-lineage-40-msg-test");
    let (mut alice, mut bob, _) = establish_pair(&prefix_hash, Some("ml-kem-768-slot-reserved"), 7);

    assert_eq!(alice.dh_ratchet_interval(), DEFAULT_DH_RATCHET_INTERVAL);
    assert_eq!(
        alice.session_key_fingerprint(),
        bob.session_key_fingerprint()
    );

    let mut dh_pk_seen = Vec::new();
    // 40 consecutive messages from Alice -> Bob crossing 2 real X25519 DH ratchets (steps 17 & 33).
    for i in 1..=40u64 {
        let payload = format!("noema-ratchet-frame-{i:02}-alpha");
        let env = alice
            .seal(payload.as_bytes(), &prefix_hash, &task_hash, 7 + (i / 10))
            .unwrap();
        assert_eq!(env.ratchet_step, i);
        if let Some(ref dh_pk) = env.dh_ratchet_pk_b64 {
            dh_pk_seen.push((i, dh_pk.clone()));
        }
        let opened = bob.open(&env, &prefix_hash, 7 + (i / 10)).unwrap();
        assert_eq!(opened, payload.as_bytes());
    }

    assert_eq!(alice.send_dh_ratchet_count(), 2);
    assert_eq!(bob.recv_dh_ratchet_count(), 2);
    assert_eq!(dh_pk_seen.len(), 2);
    assert_ne!(dh_pk_seen[0].1, dh_pk_seen[1].1);

    // 40 consecutive messages from Bob -> Alice crossing 2 real X25519 DH ratchets in reverse!
    for i in 1..=40u64 {
        let payload = format!("noema-ratchet-reply-{i:02}-beta");
        let env = bob
            .seal(payload.as_bytes(), &prefix_hash, &task_hash, 12)
            .unwrap();
        let opened = alice.open(&env, &prefix_hash, 12).unwrap();
        assert_eq!(opened, payload.as_bytes());
    }
    assert_eq!(bob.send_dh_ratchet_count(), 2);
    assert_eq!(alice.recv_dh_ratchet_count(), 2);

    // Simultaneous in-flight DH ratchet rotation from BOTH Alice and Bob before either receives!
    alice.trigger_dh_ratchet();
    bob.trigger_dh_ratchet();
    let crossing_a = alice
        .seal(b"simultaneous-dh-from-alice", &prefix_hash, &task_hash, 13)
        .unwrap();
    let crossing_b = bob
        .seal(b"simultaneous-dh-from-bob", &prefix_hash, &task_hash, 13)
        .unwrap();
    assert!(crossing_a.dh_ratchet_pk_b64.is_some());
    assert!(crossing_b.dh_ratchet_pk_b64.is_some());

    assert_eq!(
        bob.open(&crossing_a, &prefix_hash, 13).unwrap(),
        b"simultaneous-dh-from-alice"
    );
    assert_eq!(
        alice.open(&crossing_b, &prefix_hash, 13).unwrap(),
        b"simultaneous-dh-from-bob"
    );

    // Next normal follow-up message after simultaneous crossing must also succeed.
    let followup = alice
        .seal(b"post-crossing-sync", &prefix_hash, &task_hash, 13)
        .unwrap();
    assert_eq!(
        bob.open(&followup, &prefix_hash, 13).unwrap(),
        b"post-crossing-sync"
    );
}

#[test]
fn five_adversarial_attacks_rejected_without_corrupting_ratchet_session() {
    let prefix_hash = sha256_hex(b"noema-attack-test-prefix");
    let drifted_prefix = sha256_hex(b"noema-drifted-prefix-evil");
    let task_hash = sha256_hex(b"noema-attack-test-task");
    let (mut alice, mut bob, _) = establish_pair(&prefix_hash, Some("ml-kem-768"), 10);

    // Baseline legitimate message #1.
    let env1 = alice
        .seal(b"legitimate-step-1", &prefix_hash, &task_hash, 10)
        .unwrap();
    assert_eq!(
        bob.open(&env1, &prefix_hash, 10).unwrap(),
        b"legitimate-step-1"
    );

    // Attack 1: Replay previously consumed envelope (same ratchet_step == 1) -> REJECT.
    let replay_err = bob
        .open(&env1, &prefix_hash, 10)
        .expect_err("replayed envelope must be rejected");
    assert!(matches!(replay_err, CoreError::NoemaCipherRejected(_)));

    // Attack 2: Stale fencing_epoch injection -> REJECT.
    let env2_stale = alice
        .seal(b"stale-epoch-msg", &prefix_hash, &task_hash, 9)
        .unwrap();
    let stale_err = bob
        .open(&env2_stale, &prefix_hash, 10)
        .expect_err("stale fencing_epoch must be rejected");
    assert!(matches!(stale_err, CoreError::NoemaCipherRejected(_)));

    // Attack 3: Cognitive prefix drift / mismatch -> ChaCha20-Poly1305 AEAD REJECT.
    let env3_valid = alice
        .seal(b"prefix-bound-payload", &prefix_hash, &task_hash, 11)
        .unwrap();
    let drift_err = bob
        .open(&env3_valid, &drifted_prefix, 11)
        .expect_err("cognitive_prefix_hash mismatch must fail AEAD");
    assert!(matches!(drift_err, CoreError::NoemaCipherRejected(_)));

    // Attack 4: Cross-locus receiver mismatch (crosstalk) -> REJECT.
    let mut misrouted = env3_valid.clone();
    misrouted.receiver_locus_id = "locus-other-fork-99".to_string();
    misrouted.aad_digest_hex = misrouted.compute_aad_digest_hex();
    let crosstalk_err = bob
        .open(&misrouted, &prefix_hash, 11)
        .expect_err("wrong receiver_locus_id must be rejected");
    assert!(matches!(crosstalk_err, CoreError::NoemaCipherRejected(_)));

    // Attack 5a: 1-bit flip inside decoded ciphertext bytes -> AEAD REJECT.
    let mut flipped_ct = env3_valid.clone();
    let mut raw_ct = URL_SAFE_NO_PAD.decode(&flipped_ct.ciphertext_b64).unwrap();
    raw_ct[0] ^= 0x01;
    flipped_ct.ciphertext_b64 = URL_SAFE_NO_PAD.encode(&raw_ct);
    let bitflip_err = bob
        .open(&flipped_ct, &prefix_hash, 11)
        .expect_err("1-bit flipped ciphertext must fail AEAD");
    assert!(matches!(bitflip_err, CoreError::NoemaCipherRejected(_)));

    // Attack 5b: Tampered aad_digest_hex -> REJECT.
    let mut bad_aad_digest = env3_valid.clone();
    bad_aad_digest.aad_digest_hex = sha256_hex(b"tampered-aad-digest");
    let aad_err = bob
        .open(&bad_aad_digest, &prefix_hash, 11)
        .expect_err("tampered aad_digest_hex must be rejected");
    assert!(matches!(aad_err, CoreError::NoemaCipherRejected(_)));

    // Transactional guarantee: genuine env3_valid STILL opens cleanly after all attacks!
    assert_eq!(
        bob.open(&env3_valid, &prefix_hash, 11).unwrap(),
        b"prefix-bound-payload"
    );
}

#[test]
fn encrypted_cognitive_checkpoint_roundtrip_and_higher_utility_merge() {
    let tmp = tempdir().unwrap();
    let prime_home = tmp.path().join("prime-home");
    let shadow_home = tmp.path().join("shadow-home");

    let prime_rt =
        CoreRuntime::bootstrap(Channel::Dev, &prime_home, ProfileConfig::default()).unwrap();
    let shadow_rt =
        CoreRuntime::bootstrap(Channel::Dev, &shadow_home, ProfileConfig::default()).unwrap();

    // Populate Prime runtime with causal edges, progressive skills, and self-PR runs.
    prime_rt
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-shared-upgrade".to_string(),
            symptom: "Stale epoch accepted during failover".to_string(),
            root_cause: "Missing monotonic fencing epoch check".to_string(),
            invariant: "Reject any envelope with fencing_epoch < active_epoch".to_string(),
            verification: "cargo test -p animus-core".to_string(),
            blast_radius: "noema-cipher".to_string(),
            utility_score: 0.91,
            surprise_weight: 0.80,
            prevented_failures: 3,
            hit_count: 5,
            created_at: "2026-06-01T10:00:00Z".to_string(),
            last_used_at: "2026-06-01T12:00:00Z".to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: true,
        })
        .unwrap();
    prime_rt
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-lower-on-prime".to_string(),
            symptom: "UDS socket permission drift".to_string(),
            root_cause: "Missing chmod 0600 after bind".to_string(),
            invariant: "Always enforce 0600 on private sockets".to_string(),
            verification: "verify_private_file_mode".to_string(),
            blast_radius: "security".to_string(),
            utility_score: 0.55,
            surprise_weight: 0.40,
            prevented_failures: 1,
            hit_count: 2,
            created_at: "2026-06-01T10:00:00Z".to_string(),
            last_used_at: "2026-06-01T11:00:00Z".to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();
    prime_rt
        .upsert_skill_index(SkillIndexEntry {
            skill_id: "skill-mitosis-ops".to_string(),
            name: "living-mitosis-ops".to_string(),
            l0_summary: "Zero-downtime shadow handover protocol".to_string(),
            triggers: vec!["mitosis".to_string(), "upgrade".to_string()],
            l1_outline: Some(
                "Spawn shadow -> stream encrypted checkpoint -> flip lease".to_string(),
            ),
            l2_uri: Some("gene://skills/mitosis.md".to_string()),
            tier_loaded: 1,
            usage_count: 4,
        })
        .unwrap();

    let mut prime_runs = SelfPrRunStore::open(profile::evolution_dir_for(&prime_rt.spec)).unwrap();
    prime_runs
        .upsert_run(sample_self_pr_run(
            "selfpr-noema-01",
            "2026-06-01T12:30:00Z",
            "Verified NOEMA checkpoint merge",
        ))
        .unwrap();

    // Seed Shadow runtime with overlapping edges (one lower utility, one higher utility!).
    shadow_rt
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-shared-upgrade".to_string(),
            symptom: "Stale epoch accepted during failover".to_string(),
            root_cause: "Missing monotonic fencing epoch check".to_string(),
            invariant: "Reject any envelope with fencing_epoch < active_epoch".to_string(),
            verification: "cargo test -p animus-core".to_string(),
            blast_radius: "noema-cipher".to_string(),
            utility_score: 0.42, // LOWER than Prime's 0.91 -> Prime must win!
            surprise_weight: 0.30,
            prevented_failures: 1,
            hit_count: 1,
            created_at: "2026-06-01T09:00:00Z".to_string(),
            last_used_at: "2026-06-01T09:30:00Z".to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();
    shadow_rt
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-lower-on-prime".to_string(),
            symptom: "UDS socket permission drift".to_string(),
            root_cause: "Missing chmod 0600 after bind".to_string(),
            invariant: "Always enforce 0600 on private sockets".to_string(),
            verification: "verify_private_file_mode".to_string(),
            blast_radius: "security".to_string(),
            utility_score: 0.88, // HIGHER than Prime's 0.55 -> Shadow must preserve 0.88!
            surprise_weight: 0.70,
            prevented_failures: 2,
            hit_count: 6,
            created_at: "2026-06-01T09:00:00Z".to_string(),
            last_used_at: "2026-06-01T12:15:00Z".to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();

    // Export cognitive checkpoint from Prime.
    let checkpoint = prime_rt
        .export_cognitive_checkpoint(
            "locus-prime-01",
            8,
            vec!["sess-live-01".to_string(), "sess-live-02".to_string()],
        )
        .unwrap();
    assert_eq!(checkpoint.causal_edges.len(), 2);
    assert_eq!(checkpoint.skill_index.len(), 1);
    assert_eq!(checkpoint.self_pr_runs.len(), 1);
    assert_eq!(checkpoint.active_session_ids.len(), 2);

    // Establish NSRP session bound to the checkpoint's cognitive_prefix_hash and field_root_id.
    let root_store = prime_rt.noema_root_keystore().unwrap();
    let root_pk = root_store.root_ed25519_public_key();
    let now = "2026-06-15T12:00:00Z";
    let expires = "2026-07-15T12:00:00Z";
    let root_cert = root_store
        .keypair()
        .issue_root_cert("locus-prime-01", 8, 1, now, expires)
        .unwrap();
    let shadow_kp = NoemaKeypair::generate().unwrap();
    let shadow_cert = delegate_child_locus(
        root_store.keypair(),
        &root_cert,
        &ChildDelegationRequest {
            cert_id: Some("cert-shadow-ckpt"),
            child_locus_id: "locus-shadow-01",
            child_ed25519_public_key_b64: &shadow_kp.ed25519_public_key_b64(),
            child_x25519_public_key_b64: &shadow_kp.x25519_public_key_b64(),
            requested_capabilities: LocusCapabilityMask::shadow_standby(),
            fencing_epoch: 8,
            revocation_epoch: 1,
            issued_at: now,
            expires_at: expires,
        },
    )
    .unwrap();

    let (init_state, init_msg) = NoemaSessionInitiator::initiate_handshake(
        root_store.keypair(),
        HandshakeInitConfig {
            local_lineage_chain: vec![root_cert.clone()],
            responder_locus_id: "locus-shadow-01",
            session_id: None,
            fencing_epoch: 8,
            cognitive_prefix_hash: &checkpoint.cognitive_prefix_hash,
            hybrid_pq_kem_slot: Some("ml-kem-768-slot-reserved"),
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            now_rfc3339: now,
        },
    )
    .unwrap();
    let (mut shadow_sess, ack_msg) = NoemaSessionResponder::accept_handshake(
        &init_msg,
        &shadow_kp,
        HandshakeAcceptConfig {
            local_lineage_chain: vec![root_cert, shadow_cert],
            expected_field_root_id: root_store.field_root_id(),
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            min_fencing_epoch: 8,
            expected_cognitive_prefix_hash: &checkpoint.cognitive_prefix_hash,
            hybrid_pq_kem_slot: Some("ml-kem-768-slot-reserved"),
            now_rfc3339: now,
        },
    )
    .unwrap();
    let mut prime_sess = init_state.complete_handshake(&ack_msg, now).unwrap();

    // Seal -> wire relay-blind check -> open on Shadow.
    let sealed = seal_checkpoint(&mut prime_sess, &checkpoint).unwrap();
    assert!(!sealed.ciphertext_b64.contains("living-mitosis-ops"));
    assert!(!sealed.ciphertext_b64.contains("sess-live-01"));

    // Wrong cognitive prefix must reject checkpoint decryption.
    let wrong_prefix = sha256_hex(b"wrong-shadow-prefix");
    assert!(open_checkpoint(&mut shadow_sess, &sealed, &wrong_prefix, 8).is_err());

    let opened = open_checkpoint(
        &mut shadow_sess,
        &sealed,
        &checkpoint.cognitive_prefix_hash,
        8,
    )
    .unwrap();
    assert_eq!(opened, checkpoint);

    // Import into Shadow runtime and verify lossless deduplicated merge preserving higher utility_score!
    let report = shadow_rt.import_cognitive_checkpoint(&opened).unwrap();
    assert_eq!(report.causal_edges_total, 2);
    assert_eq!(report.skills_merged, 1);
    assert_eq!(report.self_pr_runs_merged, 1);
    assert_eq!(report.active_sessions_restored, 2);

    let shadow_edges = shadow_rt.list_causal_edges().unwrap();
    assert_eq!(shadow_edges.len(), 2);

    let edge_upgrade = shadow_edges
        .iter()
        .find(|e| e.edge_id == "edge-shared-upgrade")
        .unwrap();
    assert!(
        edge_upgrade.utility_score >= 0.91,
        "higher Prime utility_score (0.91) must replace Shadow's 0.42; got {}",
        edge_upgrade.utility_score
    );
    assert!(edge_upgrade.promoted_to_federated);

    let edge_uds = shadow_edges
        .iter()
        .find(|e| e.edge_id == "edge-lower-on-prime")
        .unwrap();
    assert!(
        edge_uds.utility_score >= 0.88,
        "higher Shadow utility_score (0.88) must be preserved over Prime's 0.55; got {}",
        edge_uds.utility_score
    );

    let shadow_skills = shadow_rt.list_skill_index().unwrap();
    assert!(shadow_skills
        .iter()
        .any(|s| s.skill_id == "skill-mitosis-ops"));

    let shadow_runs = shadow_rt.list_self_improve_runs().unwrap();
    assert!(shadow_runs.iter().any(|r| r.run_id == "selfpr-noema-01"));

    let last_ckpt = profile::noema_dir_for(&shadow_rt.spec).join("last-checkpoint.json");
    assert!(last_ckpt.exists());
    #[cfg(unix)]
    assert_eq!(read_permissions_mode(&last_ckpt).unwrap(), Some(0o600));
}

#[test]
fn golden_v03_noema_field_cipher_vectors_pass_end_to_end() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let golden_path = manifest_dir.join("../../contracts/golden/v03-noema-field-cipher.json");
    let raw = fs::read_to_string(&golden_path).expect("read v03-noema-field-cipher.json");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("parse golden JSON");

    // 1. Offline lineage chain verification against golden certs & escalation rejection.
    let certs: Vec<LocusLineageCert> =
        serde_json::from_value(doc["lineageCertChain"].clone()).unwrap();
    assert_eq!(certs.len(), 3);
    let root_pk: [u8; 32] = URL_SAFE_NO_PAD
        .decode(&certs[0].ed25519_public_key_b64)
        .unwrap()
        .try_into()
        .unwrap();
    let field_root_id = &certs[0].field_root_id;
    let now = "2026-06-15T12:00:00Z";

    let verified_shadow = verify_lineage_chain(
        &[certs[0].clone(), certs[1].clone()],
        field_root_id,
        &root_pk,
        1,
        now,
    )
    .expect("golden Prime -> Shadow lineage chain must verify");
    assert_eq!(verified_shadow.leaf_locus_id, "locus-shadow-01");
    assert_eq!(verified_shadow.lineage_depth, 1);
    assert!(verified_shadow.effective_capabilities.can_promote_prime);

    let verified_fork = verify_lineage_chain(
        &[certs[0].clone(), certs[2].clone()],
        field_root_id,
        &root_pk,
        1,
        now,
    )
    .expect("golden Prime -> Fork lineage chain must verify");
    assert_eq!(verified_fork.leaf_locus_id, "locus-fork-01");

    let escalated: LocusLineageCert =
        serde_json::from_value(doc["invalidLineageEscalationCert"].clone()).unwrap();
    assert!(
        verify_lineage_chain(
            &[certs[0].clone(), certs[1].clone(), escalated],
            field_root_id,
            &root_pk,
            1,
            now,
        )
        .is_err(),
        "golden invalidLineageEscalationCert must be rejected"
    );

    // 2. Verify golden SovereigntyLease supersession (epoch 8 -> epoch 9).
    let shadow_lease: SovereigntyLease =
        serde_json::from_value(doc["sovereigntyLeases"]["shadowActing"].clone()).unwrap();
    let reclaimed_lease: SovereigntyLease =
        serde_json::from_value(doc["sovereigntyLeases"]["primaryReclaimed"].clone()).unwrap();

    verify_sovereignty_lease(
        &shadow_lease,
        &[certs[0].clone()],
        &[certs[0].clone(), certs[1].clone()],
        field_root_id,
        &root_pk,
        &LeaseVerificationPolicy {
            min_revocation_epoch: 1,
            min_fencing_epoch: 8,
            previous_lease: None,
            now_rfc3339: "2026-06-01T12:05:00Z",
        },
    )
    .expect("golden shadowActing lease must verify");

    verify_sovereignty_lease(
        &reclaimed_lease,
        &[certs[0].clone(), certs[1].clone()],
        &[certs[0].clone()],
        field_root_id,
        &root_pk,
        &LeaseVerificationPolicy {
            min_revocation_epoch: 1,
            min_fencing_epoch: 9,
            previous_lease: Some(&shadow_lease),
            now_rfc3339: "2026-06-01T12:10:00Z",
        },
    )
    .expect("golden primaryReclaimed lease must supersede shadowActing");

    // 3. Verify golden Handshake Init/Ack transcript parity.
    let init: NoemaHandshakeInit = serde_json::from_value(doc["handshakeInit"].clone()).unwrap();
    let ack: NoemaHandshakeAck = serde_json::from_value(doc["handshakeAck"].clone()).unwrap();
    assert_eq!(
        compute_handshake_transcript_hash(&init, &ack.ephemeral_x25519_pk_b64),
        ack.transcript_hash_hex
    );

    // 4. Decrypt golden NoemaSealedEnvelope using deterministic TEST_VECTOR_ONLY X25519 seeds.
    let init_eph_sk = X25519StaticSecret::from([0x77u8; 32]);
    let resp_eph_pk = X25519PublicKey::from(&X25519StaticSecret::from([0x88u8; 32]));
    let shared = init_eph_sk.diffie_hellman(&resp_eph_pk);
    let hkdf = Hkdf::<Sha256>::new(Some(ack.transcript_hash_hex.as_bytes()), shared.as_bytes());
    let mut aead_key = [0u8; 32];
    hkdf.expand(b"noema-cipher/v1/ratchet-step-1", &mut aead_key)
        .unwrap();

    let golden_env: NoemaSealedEnvelope =
        serde_json::from_value(doc["sealedEnvelope"].clone()).unwrap();
    assert_eq!(
        golden_env.compute_aad_canonical(),
        doc["sealedEnvelopeAadCanonical"].as_str().unwrap()
    );

    let decrypted = verify_and_decrypt_with_key(
        &golden_env,
        &aead_key,
        "locus-shadow-01",
        &golden_env.cognitive_prefix_hash,
        7,
    )
    .expect("golden sealedEnvelope must decrypt cleanly");
    assert_eq!(
        String::from_utf8(decrypted).unwrap(),
        doc["sealedEnvelopeTestPlaintext"].as_str().unwrap()
    );

    // Negative golden assertions: wrong prefix, stale epoch, wrong receiver, invalid envelopes.
    let bad_prefix = sha256_hex(b"golden-wrong-prefix");
    assert!(
        verify_and_decrypt_with_key(&golden_env, &aead_key, "locus-shadow-01", &bad_prefix, 7)
            .is_err()
    );
    assert!(verify_and_decrypt_with_key(
        &golden_env,
        &aead_key,
        "locus-shadow-01",
        &golden_env.cognitive_prefix_hash,
        8
    )
    .is_err());
    assert!(verify_and_decrypt_with_key(
        &golden_env,
        &aead_key,
        "locus-fork-01",
        &golden_env.cognitive_prefix_hash,
        7
    )
    .is_err());

    let invalid_envs: Vec<NoemaSealedEnvelope> =
        serde_json::from_value(doc["invalidSealedEnvelopes"].clone()).unwrap();
    assert!(
        !invalid_envs.is_empty(),
        "invalidSealedEnvelopes fixture must not be empty (vacuous truth guard)"
    );
    for bad in &invalid_envs {
        assert!(
            verify_and_decrypt_with_key(
                bad,
                &aead_key,
                "locus-shadow-01",
                &golden_env.cognitive_prefix_hash,
                7
            )
            .is_err(),
            "golden invalid envelope '{}' must be rejected",
            bad.envelope_id
        );
    }

    aead_key.zeroize();
    assert_eq!(aead_key, [0u8; 32]);

    // 5. Also verify cipher self-test passes completely offline.
    let report = run_cipher_selftest().expect("selftest pass");
    assert!(report.all_passed);
    assert_eq!(report.ratchet_rounds_completed, 20);
    assert!(report.dh_ratchet_rotations >= 2);
}
