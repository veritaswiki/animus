#[cfg(test)]
mod tests {
    use super::super::*;

    fn sample_cert(locus_id: &str, parent_locus_id: Option<&str>, depth: u16) -> LocusLineageCert {
        LocusLineageCert {
            cert_id: format!("cert-{locus_id}"),
            field_root_id: "root-1".to_string(),
            locus_id: locus_id.to_string(),
            parent_locus_id: parent_locus_id.map(str::to_string),
            lineage_depth: depth,
            ed25519_public_key_b64: "QUFBQQ==".to_string(),
            x25519_public_key_b64: "QkJCQg==".to_string(),
            capabilities: LocusCapabilityMask::sovereign_full(),
            fencing_epoch: 1,
            revocation_epoch: 2,
            issued_at: "2026-12-06T00:00:00Z".to_string(),
            expires_at: "2026-12-07T00:00:00Z".to_string(),
            issuer_signature_b64: "Q0NDQw==".to_string(),
        }
    }

    #[test]
    fn debug_redacts_noema_cert_and_descriptor_keys() {
        let dyn_sig = ["issuer", "sig", "5544"].join("_");
        let mut cert = sample_cert("loc-1", None, 0);
        cert.ed25519_public_key_b64 = dyn_sig.clone();
        cert.x25519_public_key_b64 = dyn_sig.clone();
        cert.issuer_signature_b64 = dyn_sig.clone();
        let dbg = format!("{cert:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&dyn_sig));

        let desc = NoemaLocusDescriptor {
            locus_id: "loc-1".to_string(),
            field_root_id: "root-1".to_string(),
            entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
            host_id: "host-1".to_string(),
            role: LocusRole::Prime,
            fencing_epoch: 1,
            lineage_depth: 0,
            parent_locus_id: None,
            ed25519_public_key_b64: dyn_sig.clone(),
            x25519_public_key_b64: dyn_sig.clone(),
            bind_addr: None,
            uds_path: None,
            pid: None,
            version: "0.4.0".to_string(),
            cognitive_prefix_hash: "a".repeat(64),
            ratchet_step: 0,
            active_sessions: 0,
            healthy: true,
            capabilities: LocusCapabilityMask::sovereign_full(),
            spawned_at: "2026-12-06T00:00:00Z".to_string(),
            last_heartbeat_at: "2026-12-06T00:00:00Z".to_string(),
        };
        let desc_dbg = format!("{desc:?}");
        assert!(desc_dbg.contains("[REDACTED]"));
        assert!(!desc_dbg.contains(&dyn_sig));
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
            assert_eq!(LocusRole::parse(wire).expect("parse role"), role);
            let encoded = serde_json::to_string(&role).expect("serialize role");
            assert_eq!(encoded, format!("\"{wire}\""));
            let back: LocusRole = serde_json::from_str(&encoded).expect("deserialize role");
            assert_eq!(back, role);
        }
        assert_eq!(
            LocusRole::parse("  Acting_Prime  ").expect("trim & case"),
            LocusRole::ActingPrime
        );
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

        let empty = LocusCapabilityMask::default();
        for bit in [
            LocusCapabilityMask {
                can_spawn: true,
                ..empty
            },
            LocusCapabilityMask {
                can_promote_prime: true,
                ..empty
            },
            LocusCapabilityMask {
                can_read_memory: true,
                ..empty
            },
            LocusCapabilityMask {
                can_mutate_code: true,
                ..empty
            },
            LocusCapabilityMask {
                can_hot_upgrade: true,
                ..empty
            },
        ] {
            assert!(!bit.is_subset_of(&empty));
            assert_eq!(bit.intersect(&empty), empty);
        }
    }

    #[test]
    fn lineage_delegation_and_sovereignty_lease_invariants() {
        let parent = sample_cert("prime", None, 0);
        let mut child = sample_cert("child", Some("prime"), 1);
        child.capabilities = LocusCapabilityMask::shadow_standby();
        assert!(child.validate_delegation_from(&parent).is_ok());

        let sig = child.canonical_signing_string();
        assert!(sig.starts_with(&format!("{NOEMA_LINEAGE_CERT_DOMAIN}\n")));
        assert_eq!(sig, child.canonical_signing_string());

        let mut bad_root = child.clone();
        bad_root.field_root_id = "other-root".to_string();
        assert!(bad_root.validate_delegation_from(&parent).is_err());

        let mut bad_parent = child.clone();
        bad_parent.parent_locus_id = Some("wrong".to_string());
        assert!(bad_parent.validate_delegation_from(&parent).is_err());

        let mut bad_depth = child.clone();
        bad_depth.lineage_depth = 3;
        assert!(bad_depth.validate_delegation_from(&parent).is_err());

        let mut max_parent = parent.clone();
        max_parent.lineage_depth = u16::MAX;
        assert!(child.validate_delegation_from(&max_parent).is_err());

        let mut bad_rev = child.clone();
        bad_rev.revocation_epoch = 1;
        assert!(bad_rev.validate_delegation_from(&parent).is_err());

        let mut bad_b64 = child.clone();
        bad_b64.issuer_signature_b64 = "not valid@b64!".to_string();
        assert!(bad_b64.validate_delegation_from(&parent).is_err());

        let mut escalated_child = child.clone();
        escalated_child.capabilities = LocusCapabilityMask::sovereign_full();
        let mut weak_parent = parent.clone();
        weak_parent.capabilities = LocusCapabilityMask::shadow_standby();
        assert!(escalated_child
            .validate_delegation_from(&weak_parent)
            .is_err());

        let lease1 = SovereigntyLease {
            lease_id: "l1".to_string(),
            field_root_id: "root-1".to_string(),
            holder_locus_id: "loc-1".to_string(),
            previous_prime_id: None,
            fencing_epoch: 5,
            issued_at: "2026-12-06T00:00:00Z".to_string(),
            expires_at: "2026-12-07T00:00:00Z".to_string(),
            reason: "init".to_string(),
            signature_b64: "QUFB".to_string(),
        };
        let mut lease2 = lease1.clone();
        lease2.fencing_epoch = 6;
        lease2.previous_prime_id = Some("loc-0".to_string());
        assert!(lease2.supersedes(&lease1));
        assert!(!lease1.supersedes(&lease1));
        assert!(!lease1.supersedes(&lease2));

        let mut other_field = lease2.clone();
        other_field.field_root_id = "root-2".to_string();
        assert!(!other_field.supersedes(&lease1));
        assert!(lease2
            .canonical_signing_string()
            .starts_with(&format!("{NOEMA_SOVEREIGNTY_LEASE_DOMAIN}\n")));
    }

    #[test]
    fn is_hex_64_and_request_defaults_match_spec() {
        assert!(is_hex_64(&"aF09".repeat(16)));
        assert!(!is_hex_64(&"a".repeat(63)));
        assert!(!is_hex_64(&"a".repeat(65)));
        assert!(!is_hex_64(&format!("{}g", "a".repeat(63))));
        assert!(!is_hex_64(&"é".repeat(32)));

        let spawn: LocusSpawnRequest = serde_json::from_str("{}").expect("spawn default");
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

        let promote: LocusPromoteRequest = serde_json::from_str("{}").expect("promote default");
        assert_eq!(promote, LocusPromoteRequest::default());
        assert!(promote.drain_previous_prime);

        let mitosis: MitosisUpgradeRequest = serde_json::from_str("{}").expect("mitosis default");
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
