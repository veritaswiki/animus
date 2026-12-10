#[cfg(test)]
mod tests {
    use super::super::*;

    const PREFIX_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const PREFIX_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const LINEAGE_1: &str = "lineage-root-01";

    fn test_key(byte: u8) -> Zeroizing<[u8; 32]> {
        Zeroizing::new([byte; 32])
    }

    fn make_session_pair() -> (NoemaRatchetSession, NoemaRatchetSession) {
        let (alice_sk, alice_pk) = generate_ephemeral_x25519().unwrap();
        let (bob_sk, bob_pk) = generate_ephemeral_x25519().unwrap();

        let alice = NoemaRatchetSession::from_bootstrap(SessionBootstrapParts {
            session_id: "sess-noema-test".to_string(),
            field_root_id: "field-root-test".to_string(),
            local_locus_id: "locus-alpha".to_string(),
            peer_locus_id: "locus-beta".to_string(),
            send_root_key: test_key(0x11),
            recv_root_key: test_key(0x22),
            send_chain_key: test_key(0x33),
            recv_chain_key: test_key(0x44),
            local_dh_secret: alice_sk,
            local_dh_public: alice_pk,
            remote_dh_public: bob_pk,
        });

        let bob = NoemaRatchetSession::from_bootstrap(SessionBootstrapParts {
            session_id: "sess-noema-test".to_string(),
            field_root_id: "field-root-test".to_string(),
            local_locus_id: "locus-beta".to_string(),
            peer_locus_id: "locus-alpha".to_string(),
            send_root_key: test_key(0x22),
            recv_root_key: test_key(0x11),
            send_chain_key: test_key(0x44),
            recv_chain_key: test_key(0x33),
            local_dh_secret: bob_sk,
            local_dh_public: bob_pk,
            remote_dh_public: alice_pk,
        });

        (alice, bob)
    }

    #[test]
    fn bidirectional_roundtrip_debug_redaction_and_symmetric_fingerprint() {
        let (mut alice, mut bob) = make_session_pair();

        assert_eq!(alice.session_id(), "sess-noema-test");
        assert_eq!(alice.field_root_id(), "field-root-test");
        assert_eq!(alice.local_locus_id(), "locus-alpha");
        assert_eq!(alice.peer_locus_id(), "locus-beta");
        assert_eq!(alice.dh_ratchet_interval(), DEFAULT_DH_RATCHET_INTERVAL);

        let debug_repr = format!("{alice:?}");
        assert!(debug_repr.contains("[REDACTED]"));
        assert!(debug_repr.contains("NoemaRatchetSession"));

        let fp_a = alice.session_key_fingerprint();
        let fp_b = bob.session_key_fingerprint();
        assert_eq!(fp_a, fp_b);
        assert!(is_hex_64(&fp_a));

        let env1 = alice
            .seal(b"ping-from-alpha", PREFIX_A, LINEAGE_1, 3)
            .unwrap();
        assert_eq!(alice.send_ratchet_step(), 1);
        assert_eq!(bob.open(&env1, PREFIX_A, 3).unwrap(), b"ping-from-alpha");
        assert_eq!(bob.recv_ratchet_step(), 1);

        let env2 = bob.seal(b"pong-from-beta", PREFIX_A, LINEAGE_1, 4).unwrap();
        assert_eq!(bob.send_ratchet_step(), 1);
        assert_eq!(alice.open(&env2, PREFIX_A, 4).unwrap(), b"pong-from-beta");
        assert_eq!(alice.recv_ratchet_step(), 1);
    }

    #[test]
    fn replay_protection_and_max_skip_boundary() {
        let (mut alice, mut bob) = make_session_pair();
        alice.set_dh_ratchet_interval(1000);

        let env1 = alice.seal(b"m1", PREFIX_A, LINEAGE_1, 1).unwrap();
        let env2 = alice.seal(b"m2", PREFIX_A, LINEAGE_1, 1).unwrap();
        assert_eq!(bob.open(&env2, PREFIX_A, 1).unwrap(), b"m2");
        assert_eq!(bob.recv_ratchet_step(), 2);

        assert!(bob
            .open(&env2, PREFIX_A, 1)
            .unwrap_err()
            .to_string()
            .contains("replay detected"));
        assert!(bob
            .open(&env1, PREFIX_A, 1)
            .unwrap_err()
            .to_string()
            .contains("replay detected"));
        assert_eq!(bob.recv_ratchet_step(), 2);

        let (mut alice2, mut bob2) = make_session_pair();
        alice2.set_dh_ratchet_interval(1000);
        let mut env_64 = None;
        for i in 1..=MAX_RATCHET_STEP_SKIP {
            env_64 = Some(
                alice2
                    .seal(format!("step-{i}").as_bytes(), PREFIX_A, LINEAGE_1, 1)
                    .unwrap(),
            );
        }
        let env_64 = env_64.unwrap();
        assert_eq!(bob2.open(&env_64, PREFIX_A, 1).unwrap(), b"step-64");
        assert_eq!(bob2.recv_ratchet_step(), MAX_RATCHET_STEP_SKIP);

        let (mut alice3, mut bob3) = make_session_pair();
        alice3.set_dh_ratchet_interval(1000);
        let mut env_65 = None;
        for i in 1..=(MAX_RATCHET_STEP_SKIP + 1) {
            env_65 = Some(
                alice3
                    .seal(format!("step-{i}").as_bytes(), PREFIX_A, LINEAGE_1, 1)
                    .unwrap(),
            );
        }
        let err = bob3.open(&env_65.unwrap(), PREFIX_A, 1).unwrap_err();
        assert!(err.to_string().contains("exceeds max allowed skip"));
        assert_eq!(bob3.recv_ratchet_step(), 0);
    }

    #[test]
    fn transactional_rollback_and_envelope_validation_guards() {
        let (mut alice, mut bob) = make_session_pair();
        assert!(alice.seal(b"x", "not-hex", LINEAGE_1, 1).is_err());
        assert!(alice.seal(b"x", PREFIX_A, "   ", 1).is_err());
        assert_eq!(alice.send_ratchet_step(), 0);

        let valid = alice.seal(b"secret", PREFIX_A, LINEAGE_1, 5).unwrap();

        let drift_err = bob.open(&valid, PREFIX_B, 5).unwrap_err().to_string();
        assert!(drift_err.contains("cognitive_prefix_hash drift"));
        assert_eq!(bob.recv_ratchet_step(), 0);

        assert!(bob.open(&valid, "bad", 5).is_err());
        assert!(bob.open(&valid, PREFIX_A, 6).is_err());

        let mut wrong_field = valid.clone();
        wrong_field.field_root_id = "other-field".to_string();
        assert!(bob.open(&wrong_field, PREFIX_A, 5).is_err());

        let mut wrong_sess = valid.clone();
        wrong_sess.session_id = "other-sess".to_string();
        assert!(bob.open(&wrong_sess, PREFIX_A, 5).is_err());

        let mut wrong_recv = valid.clone();
        wrong_recv.receiver_locus_id = "other-locus".to_string();
        assert!(bob.open(&wrong_recv, PREFIX_A, 5).is_err());

        let mut wrong_sender = valid.clone();
        wrong_sender.sender_locus_id = "other-sender".to_string();
        assert!(bob.open(&wrong_sender, PREFIX_A, 5).is_err());

        let mut bad_aad = valid.clone();
        bad_aad.aad_digest_hex = "0".repeat(64);
        assert!(bob.open(&bad_aad, PREFIX_A, 5).is_err());

        let mut bad_ct = valid.clone();
        let mut raw_ct = b64_decode("ciphertextB64", &bad_ct.ciphertext_b64).unwrap();
        raw_ct[0] ^= 0xff;
        bad_ct.ciphertext_b64 = b64_encode(&raw_ct);
        assert!(bob.open(&bad_ct, PREFIX_A, 5).is_err());

        assert_eq!(bob.recv_ratchet_step(), 0);
        assert_eq!(bob.open(&valid, PREFIX_A, 5).unwrap(), b"secret");
        assert_eq!(bob.recv_ratchet_step(), 1);
    }

    #[test]
    fn dh_ratchet_interval_clamp_and_crossing_prev_secret_fallback() {
        let (mut alice, mut bob) = make_session_pair();
        alice.set_dh_ratchet_interval(0);
        assert_eq!(alice.dh_ratchet_interval(), 1);

        alice.trigger_dh_ratchet();
        let a_env = alice.seal(b"a-rot", PREFIX_A, LINEAGE_1, 1).unwrap();
        assert!(a_env.dh_ratchet_pk_b64.is_some());
        assert_eq!(alice.send_dh_ratchet_count(), 1);

        bob.trigger_dh_ratchet();
        let b_env = bob.seal(b"b-crossing", PREFIX_A, LINEAGE_1, 1).unwrap();
        assert!(b_env.dh_ratchet_pk_b64.is_some());

        assert_eq!(alice.open(&b_env, PREFIX_A, 1).unwrap(), b"b-crossing");
        assert_eq!(alice.recv_dh_ratchet_count(), 1);
        assert_eq!(bob.open(&a_env, PREFIX_A, 1).unwrap(), b"a-rot");
        assert_eq!(bob.recv_dh_ratchet_count(), 1);

        let a_next = alice.seal(b"a-auto-rot", PREFIX_A, LINEAGE_1, 1).unwrap();
        assert!(a_next.dh_ratchet_pk_b64.is_some());
        assert_eq!(bob.open(&a_next, PREFIX_A, 1).unwrap(), b"a-auto-rot");
    }

    #[test]
    fn x25519_zero_key_and_stateless_verify_guards() {
        let zeros_b64 = b64_encode(&[0u8; 32]);
        assert!(decode_x25519_pk("pk", &zeros_b64).is_err());
        let (sk, _) = generate_ephemeral_x25519().unwrap();
        assert!(x25519_dh(&sk, &[0u8; 32]).is_err());

        let key = [0x5au8; 32];
        let nonce = [0x7bu8; NOEMA_AEAD_NONCE_BYTES];
        let mut env = NoemaSealedEnvelope {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            envelope_id: "env-noema-stateless".to_string(),
            field_root_id: "field-1".to_string(),
            session_id: "sess-1".to_string(),
            sender_locus_id: "locus-a".to_string(),
            receiver_locus_id: "locus-b".to_string(),
            fencing_epoch: 7,
            ratchet_step: 1,
            dh_ratchet_pk_b64: None,
            cognitive_prefix_hash: PREFIX_A.to_string(),
            task_lineage_hash: LINEAGE_1.to_string(),
            nonce_b64: b64_encode(&nonce),
            ciphertext_b64: String::new(),
            aad_digest_hex: String::new(),
            sent_at: Utc::now().to_rfc3339(),
        };
        let aad = env.compute_aad_canonical();
        env.aad_digest_hex = env.compute_aad_digest_hex();
        let ct = aead_encrypt(&key, &nonce, b"stateless-ok", aad.as_bytes()).unwrap();
        env.ciphertext_b64 = b64_encode(&ct);

        assert_eq!(
            verify_and_decrypt_with_key(&env, &key, "locus-b", PREFIX_A, 7).unwrap(),
            b"stateless-ok"
        );
        assert!(verify_and_decrypt_with_key(&env, &[0x11u8; 32], "locus-b", PREFIX_A, 7).is_err());
        assert!(verify_and_decrypt_with_key(&env, &key, "locus-x", PREFIX_A, 7).is_err());
        assert!(verify_and_decrypt_with_key(&env, &key, "locus-b", PREFIX_A, 8).is_err());
        assert!(
            verify_and_decrypt_with_key(&env, &key, "locus-b", PREFIX_B, 7)
                .unwrap_err()
                .to_string()
                .contains("cognitive_prefix_hash drift")
        );
    }
}
