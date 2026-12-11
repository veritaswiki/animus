#[cfg(test)]
mod cases {
    use animus_protocol::security::sha256_hex;
    use animus_protocol::{NoemaHandshakeAck, NoemaHandshakeInit, NOEMA_CIPHER_PROTOCOL};
    use zeroize::Zeroizing;

    use super::super::kdf::derive_initial_session_keys;
    use super::super::{
        compute_handshake_transcript_hash, HandshakeAcceptConfig, HandshakeInitConfig,
        HybridKemProvider, NoemaSessionInitiator, NoemaSessionResponder, ReservedSlotKem,
    };
    use crate::error::CoreError;
    use crate::noema::b64_encode;
    use crate::noema::identity::NoemaKeypair;

    fn sample_init_ack(prefix: &str) -> (NoemaHandshakeInit, NoemaHandshakeAck) {
        let init = NoemaHandshakeInit {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id: "nsrp-pq-test-01".to_string(),
            field_root_id: "noema-field-0123456789abcdef".to_string(),
            initiator_locus_id: "locus-prime-01".to_string(),
            responder_locus_id: "locus-shadow-01".to_string(),
            fencing_epoch: 5,
            cognitive_prefix_hash: prefix.to_string(),
            ephemeral_x25519_pk_b64: b64_encode(&[0x11u8; 32]),
            hybrid_pq_kem_slot: Some("ml-kem-768-slot-a".to_string()),
            initiator_lineage_chain: Vec::new(),
            nonce_b64: b64_encode(&[0x22u8; 16]),
            signature_b64: b64_encode(&[0x33u8; 64]),
        };
        let ack = NoemaHandshakeAck {
            protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
            session_id: init.session_id.clone(),
            field_root_id: init.field_root_id.clone(),
            responder_locus_id: init.responder_locus_id.clone(),
            initiator_locus_id: init.initiator_locus_id.clone(),
            fencing_epoch: 5,
            cognitive_prefix_hash: prefix.to_string(),
            ephemeral_x25519_pk_b64: b64_encode(&[0x44u8; 32]),
            hybrid_pq_kem_slot: Some("ml-kem-768-slot-a".to_string()),
            responder_lineage_chain: Vec::new(),
            transcript_hash_hex: sha256_hex(b"transcript"),
            signature_b64: b64_encode(&[0x55u8; 64]),
        };
        (init, ack)
    }

    #[test]
    fn hybrid_pq_kem_slot_mutation_changes_derived_session_keys() {
        let dh_shared = Zeroizing::new([0x5au8; 32]);
        let prefix = sha256_hex(b"pq-slot-prefix");
        let (base_init, base_ack) = sample_init_ack(&prefix);

        let keys_a = derive_initial_session_keys(&dh_shared, &base_init, &base_ack).unwrap();

        let mut alt_init = base_init.clone();
        alt_init.hybrid_pq_kem_slot = Some("ml-kem-1024-slot-b".to_string());
        let keys_b = derive_initial_session_keys(&dh_shared, &alt_init, &base_ack).unwrap();

        let mut none_ack = base_ack.clone();
        none_ack.hybrid_pq_kem_slot = None;
        let keys_c = derive_initial_session_keys(&dh_shared, &base_init, &none_ack).unwrap();

        assert_ne!(*keys_a.i2r_root, *keys_b.i2r_root);
        assert_ne!(*keys_a.r2i_root, *keys_b.r2i_root);
        assert_ne!(*keys_a.i2r_chain, *keys_b.i2r_chain);
        assert_ne!(*keys_a.r2i_chain, *keys_b.r2i_chain);
        assert_ne!(*keys_a.i2r_root, *keys_c.i2r_root);
        assert_ne!(*keys_a.i2r_chain, *keys_c.i2r_chain);
        assert_ne!(*keys_a.i2r_root, *keys_a.r2i_root);
        assert_ne!(*keys_a.i2r_chain, *keys_a.r2i_chain);
    }

    #[test]
    fn reserved_slot_kem_and_transcript_hash_are_deterministic_and_input_sensitive() {
        let kem = ReservedSlotKem;
        assert_eq!(kem.algorithm_id(), "reserved-ml-kem-768-slot/v1");

        let (ct1, ss1) = kem.encapsulate(b"pk-a").unwrap();
        let (ct2, ss2) = kem.encapsulate(b"pk-a").unwrap();
        let (_, ss3) = kem.encapsulate(b"pk-b").unwrap();
        assert!(ct1.is_empty());
        assert_eq!(ct1, ct2);
        assert_eq!(*ss1, *ss2);
        assert_ne!(*ss1, *ss3);

        let dec1 = kem.decapsulate(b"sk", b"ct-a").unwrap();
        let dec2 = kem.decapsulate(b"sk", b"ct-b").unwrap();
        assert_eq!(dec1.len(), 32);
        assert_ne!(*dec1, *dec2);

        let prefix = sha256_hex(b"transcript-test");
        let (init, _) = sample_init_ack(&prefix);
        let h1 = compute_handshake_transcript_hash(&init, "resp-pk-1");
        let h2 = compute_handshake_transcript_hash(&init, "resp-pk-1");
        let h3 = compute_handshake_transcript_hash(&init, "resp-pk-2");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_eq!(h1.len(), 64);
    }

    #[test]
    fn initiate_handshake_rejects_malformed_inputs_fail_closed() {
        let kp = NoemaKeypair::from_seeds([0x11u8; 32], [0x22u8; 32]);
        let root_pk = kp.ed25519_public_key_bytes();
        let valid_prefix = sha256_hex(b"prefix");

        let empty_resp = NoemaSessionInitiator::initiate_handshake(
            &kp,
            HandshakeInitConfig {
                local_lineage_chain: Vec::new(),
                responder_locus_id: "   ",
                session_id: None,
                fencing_epoch: 1,
                cognitive_prefix_hash: &valid_prefix,
                hybrid_pq_kem_slot: None,
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(empty_resp, Err(CoreError::NoemaCipherRejected(_))));

        let bad_prefix = NoemaSessionInitiator::initiate_handshake(
            &kp,
            HandshakeInitConfig {
                local_lineage_chain: Vec::new(),
                responder_locus_id: "locus-resp-01",
                session_id: None,
                fencing_epoch: 1,
                cognitive_prefix_hash: "not-hex-64",
                hybrid_pq_kem_slot: None,
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(bad_prefix, Err(CoreError::NoemaCipherRejected(_))));

        let empty_chain = NoemaSessionInitiator::initiate_handshake(
            &kp,
            HandshakeInitConfig {
                local_lineage_chain: Vec::new(),
                responder_locus_id: "locus-resp-01",
                session_id: None,
                fencing_epoch: 1,
                cognitive_prefix_hash: &valid_prefix,
                hybrid_pq_kem_slot: None,
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(empty_chain, Err(CoreError::NoemaLineage(_))));
    }

    #[test]
    fn accept_handshake_rejects_mismatched_field_epoch_and_prefix() {
        let kp = NoemaKeypair::from_seeds([0x33u8; 32], [0x44u8; 32]);
        let root_pk = kp.ed25519_public_key_bytes();
        let prefix = sha256_hex(b"accept-prefix");
        let other_prefix = sha256_hex(b"other-prefix");
        let (init, _) = sample_init_ack(&prefix);

        let bad_expected_prefix = NoemaSessionResponder::accept_handshake(
            &init,
            &kp,
            HandshakeAcceptConfig {
                local_lineage_chain: Vec::new(),
                expected_field_root_id: &init.field_root_id,
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                min_fencing_epoch: 1,
                expected_cognitive_prefix_hash: "bad",
                hybrid_pq_kem_slot: None,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(
            bad_expected_prefix,
            Err(CoreError::NoemaCipherRejected(_))
        ));

        let wrong_field = NoemaSessionResponder::accept_handshake(
            &init,
            &kp,
            HandshakeAcceptConfig {
                local_lineage_chain: Vec::new(),
                expected_field_root_id: "noema-field-ffffffffffffffff",
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                min_fencing_epoch: 1,
                expected_cognitive_prefix_hash: &prefix,
                hybrid_pq_kem_slot: None,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(
            wrong_field,
            Err(CoreError::NoemaCipherRejected(_))
        ));

        let regressed_epoch = NoemaSessionResponder::accept_handshake(
            &init,
            &kp,
            HandshakeAcceptConfig {
                local_lineage_chain: Vec::new(),
                expected_field_root_id: &init.field_root_id,
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                min_fencing_epoch: 99,
                expected_cognitive_prefix_hash: &prefix,
                hybrid_pq_kem_slot: None,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(
            regressed_epoch,
            Err(CoreError::NoemaCipherRejected(_))
        ));

        let drift_prefix = NoemaSessionResponder::accept_handshake(
            &init,
            &kp,
            HandshakeAcceptConfig {
                local_lineage_chain: Vec::new(),
                expected_field_root_id: &init.field_root_id,
                root_ed25519_pk: root_pk,
                min_revocation_epoch: 0,
                min_fencing_epoch: 1,
                expected_cognitive_prefix_hash: &other_prefix,
                hybrid_pq_kem_slot: None,
                now_rfc3339: "2026-12-10T00:00:00Z",
            },
        );
        assert!(matches!(
            drift_prefix,
            Err(CoreError::NoemaCipherRejected(_))
        ));
    }

    #[test]
    fn initiator_debug_redacts_ephemeral_secret() {
        let prefix = sha256_hex(b"debug-prefix");
        let (init, _) = sample_init_ack(&prefix);
        let initiator = NoemaSessionInitiator {
            init,
            ephemeral_secret: Zeroizing::new([0xabu8; 32]),
            ephemeral_public: [0xcdu8; 32],
            root_ed25519_pk: [0xefu8; 32],
            min_revocation_epoch: 0,
        };
        let rendered = format!("{initiator:?}");
        assert!(rendered.contains("[REDACTED]"));
        assert!(!rendered.contains("171"));
    }
}
