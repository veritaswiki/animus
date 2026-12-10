#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
    use animus_protocol::a2a::{
        AgentCapabilities, AgentCard, AgentInterface, AgentSkill, A2A_WIRE_VERSION,
    };
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    use base64::Engine;
    use zeroize::Zeroize;

    use super::super::*;

    fn forge_custom_jwt(
        signer: &DeviceIdentity,
        header: serde_json::Value,
        claims: serde_json::Value,
    ) -> String {
        let header_b64 = URL_SAFE_NO_PAD.encode(canonicalize_json_jcs(&header));
        let claims_b64 = URL_SAFE_NO_PAD.encode(canonicalize_json_jcs(&claims));
        let signing_input = format!("{header_b64}.{claims_b64}");
        let sig_b64 = signer.sign_b64url(signing_input.as_bytes());
        format!("{signing_input}.{sig_b64}")
    }

    #[test]
    fn verify_a2a_bearer_jwt_accepts_valid_and_blocks_replay_tamper_expiry_and_forgery() {
        let peer_id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let attacker_id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let mut trusted = HashMap::new();
        trusted.insert("peer-alpha".to_string(), peer_id.verifying_key());

        let mut cache = BoundedJtiReplayCache::new(4096);
        let audience = "http://192.168.1.20:17421";
        let body = br#"{"jsonrpc":"2.0","method":"message/send"}"#;

        let jwt = peer_id
            .sign_a2a_bearer_jwt("peer-alpha", audience, body, 60)
            .unwrap();
        let verified = verify_a2a_bearer_jwt(&jwt, &trusted, audience, body, &mut cache).unwrap();
        assert_eq!(verified.peer_id, "peer-alpha");
        assert_eq!(verified.issuer, "harness:peer-alpha");
        assert_eq!(verified.audience, audience);

        let replay_err =
            verify_a2a_bearer_jwt(&jwt, &trusted, audience, body, &mut cache).unwrap_err();
        assert!(replay_err.to_string().contains("replay"));

        let jwt_tamper = peer_id
            .sign_a2a_bearer_jwt("peer-alpha", audience, body, 60)
            .unwrap();
        let tamper_err = verify_a2a_bearer_jwt(
            &jwt_tamper,
            &trusted,
            audience,
            br#"{"jsonrpc":"2.0","method":"tampered"}"#,
            &mut cache,
        )
        .unwrap_err();
        assert!(tamper_err.to_string().contains("b256"));

        let forged = attacker_id
            .sign_a2a_bearer_jwt("peer-alpha", audience, body, 60)
            .unwrap();
        let forged_err =
            verify_a2a_bearer_jwt(&forged, &trusted, audience, body, &mut cache).unwrap_err();
        assert!(forged_err.to_string().contains("signature"));

        let now = chrono::Utc::now().timestamp();
        let expired = forge_custom_jwt(
            &peer_id,
            serde_json::json!({"alg": "EdDSA", "typ": "JWT"}),
            serde_json::json!({
                "iss": "harness:peer-alpha",
                "aud": audience,
                "iat": now - 300,
                "exp": now - 120,
                "jti": "jti-expired-1",
                "b256": sha256_b64url(body),
            }),
        );
        let expired_err =
            verify_a2a_bearer_jwt_at(&expired, &trusted, audience, body, &mut cache, now)
                .unwrap_err();
        assert!(expired_err.to_string().contains("expired"));

        let bad_alg = forge_custom_jwt(
            &peer_id,
            serde_json::json!({"alg": "HS256", "typ": "JWT"}),
            serde_json::json!({
                "iss": "harness:peer-alpha",
                "aud": audience,
                "iat": now,
                "exp": now + 60,
                "jti": "jti-bad-alg-1",
                "b256": sha256_b64url(body),
            }),
        );
        assert!(
            verify_a2a_bearer_jwt_at(&bad_alg, &trusted, audience, body, &mut cache, now).is_err()
        );

        let wrong_aud = peer_id
            .sign_a2a_bearer_jwt("peer-alpha", "http://192.168.1.99:17421", body, 60)
            .unwrap();
        assert!(verify_a2a_bearer_jwt(&wrong_aud, &trusted, audience, body, &mut cache).is_err());
    }

    #[test]
    fn crypto_errors_and_debug_redact_sensitive_key_and_jwt_canary_material() {
        let dir = tempfile::tempdir().unwrap();
        let keys_dir = dir.path().join("keys");
        ensure_private_dir(&keys_dir).unwrap();
        let key_path = keys_dir.join("relay-ed25519.key");
        let bad_key_canary = "CANARY_RAW_KEY_!@#$";
        write_private_bytes(&key_path, bad_key_canary.as_bytes()).unwrap();
        let key_err = DeviceIdentity::load_or_generate(dir.path(), Channel::Dev)
            .unwrap_err()
            .to_string();
        assert!(!key_err.contains("CANARY"));
        assert!(!key_err.contains("33"));

        let peer_id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let debug_str = format!("{peer_id:?}");
        assert!(debug_str.contains(peer_id.key_id()));
        assert!(!debug_str.contains("signing_key"));

        let mut trusted = HashMap::new();
        trusted.insert("peer-alpha".to_string(), peer_id.verifying_key());
        let mut cache = BoundedJtiReplayCache::new(64);
        let now = chrono::Utc::now().timestamp();
        let body = b"{}";

        let canary_alg = forge_custom_jwt(
            &peer_id,
            serde_json::json!({"alg": "CANARY_ALG_SECRET", "typ": "JWT"}),
            serde_json::json!({
                "iss": "harness:peer-alpha",
                "aud": "http://192.168.1.20:17421",
                "iat": now,
                "exp": now + 60,
                "jti": "j-alg",
                "b256": sha256_b64url(body),
            }),
        );
        let alg_err = verify_a2a_bearer_jwt_at(
            &canary_alg,
            &trusted,
            "http://192.168.1.20:17421",
            body,
            &mut cache,
            now,
        )
        .unwrap_err()
        .to_string();
        assert!(!alg_err.contains("CANARY_ALG_SECRET"));

        let canary_typ = forge_custom_jwt(
            &peer_id,
            serde_json::json!({"alg": "EdDSA", "typ": "CANARY_TYP_SECRET"}),
            serde_json::json!({
                "iss": "harness:peer-alpha",
                "aud": "http://192.168.1.20:17421",
                "iat": now,
                "exp": now + 60,
                "jti": "j-typ",
                "b256": sha256_b64url(body),
            }),
        );
        let typ_err = verify_a2a_bearer_jwt_at(
            &canary_typ,
            &trusted,
            "http://192.168.1.20:17421",
            body,
            &mut cache,
            now,
        )
        .unwrap_err()
        .to_string();
        assert!(!typ_err.contains("CANARY_TYP_SECRET"));

        let canary_iss = forge_custom_jwt(
            &peer_id,
            serde_json::json!({"alg": "EdDSA", "typ": "JWT"}),
            serde_json::json!({
                "iss": "harness:CANARY_ISS_SECRET",
                "aud": "http://192.168.1.20:17421",
                "iat": now,
                "exp": now + 60,
                "jti": "j-iss",
                "b256": sha256_b64url(body),
            }),
        );
        let iss_err = verify_a2a_bearer_jwt_at(
            &canary_iss,
            &trusted,
            "http://192.168.1.20:17421",
            body,
            &mut cache,
            now,
        )
        .unwrap_err()
        .to_string();
        assert!(!iss_err.contains("CANARY_ISS_SECRET"));

        let canary_aud = peer_id
            .sign_a2a_bearer_jwt("peer-alpha", "http://CANARY_AUD_GOT:17421", body, 60)
            .unwrap();
        let aud_err = verify_a2a_bearer_jwt_at(
            &canary_aud,
            &trusted,
            "http://CANARY_AUD_EXPECTED:17421",
            body,
            &mut cache,
            now,
        )
        .unwrap_err()
        .to_string();
        assert!(!aud_err.contains("CANARY_AUD_GOT"));
        assert!(!aud_err.contains("CANARY_AUD_EXPECTED"));

        let r1 = random_b64url(32).unwrap();
        let r2 = random_b64url(32).unwrap();
        assert!(!r1.is_empty());
        assert_ne!(r1, r2);
    }

    #[test]
    fn bounded_jti_replay_cache_enforces_fifo_capacity_and_expiration() {
        let mut cache = BoundedJtiReplayCache::new(3);
        let now = 1_700_000_000;
        assert!(cache.check_and_insert("j1".to_string(), now + 10, now));
        assert!(cache.check_and_insert("j2".to_string(), now + 100, now));
        assert!(cache.check_and_insert("j3".to_string(), now + 100, now));
        assert_eq!(cache.len(), 3);
        assert!(!cache.check_and_insert("j2".to_string(), now + 100, now));

        assert!(cache.check_and_insert("j4".to_string(), now + 100, now));
        assert_eq!(cache.len(), 3);
        assert!(cache.check_and_insert("j1".to_string(), now + 100, now));

        assert!(cache.check_and_insert(
            "j4".to_string(),
            now + 500,
            now + 100 + JWT_CLOCK_SKEW_SECS + 1
        ));
    }

    #[test]
    fn load_or_generate_rejects_oversized_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let keys_dir = dir.path().join("keys");
        ensure_private_dir(&keys_dir).unwrap();
        let key_path = keys_dir.join("relay-ed25519.key");
        let oversized = vec![b'A'; MAX_KEY_FILE_BYTES + 1];
        write_private_bytes(&key_path, &oversized).unwrap();

        let err = DeviceIdentity::load_or_generate(dir.path(), Channel::Dev).unwrap_err();
        assert!(
            matches!(err, DaemonError::SecurityViolation(ref msg) if msg.contains("exceeds maximum size")),
            "expected SecurityViolation for oversized key file, got: {err:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn load_or_generate_rejects_symlink_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let keys_dir = dir.path().join("keys");
        ensure_private_dir(&keys_dir).unwrap();
        let target_path = dir.path().join("target-ed25519.key");
        let encoded_seed = URL_SAFE_NO_PAD.encode([7u8; 32]);
        write_private_bytes(&target_path, encoded_seed.as_bytes()).unwrap();
        let key_path = keys_dir.join("relay-ed25519.key");
        std::os::unix::fs::symlink(&target_path, &key_path).unwrap();

        let err = DeviceIdentity::load_or_generate(dir.path(), Channel::Dev).unwrap_err();
        assert!(
            matches!(err, DaemonError::SecurityViolation(ref msg) if msg.contains("symlink")),
            "expected SecurityViolation for symlink key file, got: {err:?}"
        );
    }

    #[test]
    fn agent_card_jws_signature_detects_tampering() {
        let id = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
        let mut card = AgentCard {
            name: "Animus".to_string(),
            description: "Test".to_string(),
            supported_interfaces: vec![AgentInterface {
                url: "https://app.animus.wiki/a2a/dev".to_string(),
                protocol_binding: "JSONRPC".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some("dev".to_string()),
            }],
            provider: None,
            version: animus_protocol::ANIMUS_VERSION.to_string(),
            documentation_url: None,
            icon_url: None,
            capabilities: AgentCapabilities::default(),
            security_schemes: Default::default(),
            security_requirements: Vec::new(),
            default_input_modes: vec!["text/plain".to_string()],
            default_output_modes: vec!["text/plain".to_string()],
            skills: vec![AgentSkill {
                id: "s1".to_string(),
                name: "S1".to_string(),
                description: "D".to_string(),
                tags: vec!["t".to_string()],
                examples: Vec::new(),
                input_modes: Vec::new(),
                output_modes: Vec::new(),
                security_requirements: Vec::new(),
            }],
            signatures: Vec::new(),
        };

        id.sign_agent_card(&mut card).unwrap();
        assert!(verify_agent_card_signature(&card, &id.verifying_key()).unwrap());

        card.name = "Tampered".to_string();
        assert!(!verify_agent_card_signature(&card, &id.verifying_key()).unwrap());
    }

    #[test]
    fn ed25519_a2a_bearer_jwt_and_relay_challenge_verify() {
        let id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let body = br#"{"hello":"world"}"#;
        let jwt = id
            .sign_a2a_bearer_jwt(
                "harness-a",
                "https://app.animus.wiki/a2a/harness-b",
                body,
                60,
            )
            .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);

        let signing_input = format!("{}.{}", parts[0], parts[1]);
        assert!(
            verify_ed25519_b64url(&id.verifying_key(), signing_input.as_bytes(), parts[2]).unwrap()
        );

        let claims_raw = URL_SAFE_NO_PAD.decode(parts[1]).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&claims_raw).unwrap();
        assert_eq!(claims["iss"], "harness:harness-a");
        assert_eq!(claims["b256"], sha256_b64url(body));

        let sig = id.sign_relay_challenge(
            "https://app.animus.wiki",
            "harness-a",
            Channel::Stable,
            "nonce-xyz",
            1_796_290_000_000,
        );
        assert!(verify_relay_challenge_signature(
            &id.verifying_key(),
            "https://app.animus.wiki",
            "harness-a",
            Channel::Stable,
            "nonce-xyz",
            1_796_290_000_000,
            &sig
        )
        .unwrap());
        assert!(!verify_relay_challenge_signature(
            &id.verifying_key(),
            "https://app.animus.wiki",
            "harness-a",
            Channel::Dev,
            "nonce-xyz",
            1_796_290_000_000,
            &sig
        )
        .unwrap());
    }

    #[test]
    fn hub_approval_attestation_preserves_js_millisecond_rfc3339_jcs_bytes() {
        let hub_id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let issued = (chrono::Utc::now() - chrono::Duration::seconds(5))
            .format("%Y-%m-%dT%H:%M:%S.000Z")
            .to_string();
        let expires = (chrono::Utc::now() + chrono::Duration::seconds(300))
            .format("%Y-%m-%dT%H:%M:%S.000Z")
            .to_string();

        let payload = HubApprovalAttestationPayload {
            approval_id: "apr-cross-1".to_string(),
            task_id: "task-cross-1".to_string(),
            diff_sha256: sha256_hex(b"+allow = true"),
            decision: "approve".to_string(),
            approver_sub: "owner@animus.wiki".to_string(),
            nonce: "nonce-000z-test".to_string(),
            issued_at: issued.clone(),
            expires_at: expires.clone(),
        };

        let js_payload_json = format!(
            r#"{{"approvalId":"{}","approverSub":"{}","decision":"{}","diffSha256":"{}","expiresAt":"{}","issuedAt":"{}","nonce":"{}","taskId":"{}"}}"#,
            payload.approval_id,
            payload.approver_sub,
            payload.decision,
            payload.diff_sha256,
            expires,
            issued,
            payload.nonce,
            payload.task_id
        );
        let js_transcript = format!("animus-approval-attestation-v1\n{js_payload_json}");

        let mut att = HubApprovalAttestation {
            payload,
            key_id: hub_id.key_id().to_string(),
            alg: "EdDSA".to_string(),
            signature: hub_id.sign_b64url(js_transcript.as_bytes()),
        };

        assert_eq!(att.canonical_signing_bytes(), js_transcript.as_bytes());
        assert!(verify_hub_approval_attestation(&att, &hub_id.verifying_key()).unwrap());

        att.alg = "ES256".to_string();
        assert!(!verify_hub_approval_attestation(&att, &hub_id.verifying_key()).unwrap());

        att.alg = "EdDSA".to_string();
        att.payload.expires_at = "2020-01-01T00:00:00.000Z".to_string();
        att.signature = hub_id.sign_b64url(&att.canonical_signing_bytes());
        assert!(!verify_hub_approval_attestation(&att, &hub_id.verifying_key()).unwrap());
    }

    #[test]
    fn zeroize_secret_lifecycle_and_seed_length_boundaries() {
        let mut secret_buf = vec![0xA5u8; 32];
        secret_buf.zeroize();
        assert!(secret_buf.iter().all(|&byte| byte == 0));

        let empty_rand = random_b64url(0).unwrap();
        assert!(empty_rand.is_empty());

        let dir = tempfile::tempdir().unwrap();
        let first = DeviceIdentity::load_or_generate(dir.path(), Channel::Stable).unwrap();
        let second = DeviceIdentity::load_or_generate(dir.path(), Channel::Stable).unwrap();
        assert_eq!(first.key_id(), second.key_id());
        assert_eq!(first.public_key_b64url(), second.public_key_b64url());
        assert_eq!(first.key_path(), second.key_path());

        for bad_len in [31usize, 33usize] {
            let bad_dir = tempfile::tempdir().unwrap();
            let bootstrap =
                DeviceIdentity::load_or_generate(bad_dir.path(), Channel::Stable).unwrap();
            let key_path = bootstrap.key_path().to_path_buf();
            let encoded_bad_seed = URL_SAFE_NO_PAD.encode(vec![0x5Au8; bad_len]);
            write_private_bytes(&key_path, encoded_bad_seed.as_bytes()).unwrap();
            assert!(DeviceIdentity::load_or_generate(bad_dir.path(), Channel::Stable).is_err());
        }

        let identity_src = include_str!("identity.rs");
        let crypto_src = include_str!("../crypto.rs");
        assert!(identity_src.contains("Zeroizing"));
        assert!(crypto_src.contains("Zeroizing"));
        for src in [identity_src, crypto_src] {
            assert!(!src.contains("mem::forget"));
            assert!(!src.contains("Box::leak"));
            assert!(!src.contains("ManuallyDrop::new"));
        }
    }

    #[test]
    fn jwt_clock_skew_jti_segments_and_digest_boundaries() {
        let identity = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let mut trusted = HashMap::new();
        trusted.insert(identity.key_id().to_string(), identity.verifying_key());
        let mut cache = BoundedJtiReplayCache::new(MAX_JWT_REPLAY_JTI_ENTRIES);

        let aud = "http://127.0.0.1:17421";
        let body = br#"{"action":"status"}"#;
        let b64_digest = sha256_b64url(body);
        let hex_digest = sha256_hex(body);
        let now: i64 = 1_700_000_000;

        let make = |iat: i64, exp: i64, jti: &str, b256: &str| {
            forge_custom_jwt(
                &identity,
                serde_json::json!({"alg": "EdDSA", "typ": "JWT"}),
                serde_json::json!({
                    "iss": format!("harness:{}", identity.key_id()),
                    "aud": aud,
                    "iat": iat,
                    "exp": exp,
                    "jti": jti,
                    "b256": b256,
                }),
            )
        };

        assert!(verify_a2a_bearer_jwt_at(
            &make(
                now + JWT_CLOCK_SKEW_SECS,
                now + JWT_CLOCK_SKEW_SECS + 60,
                "j-iat-ok",
                &b64_digest
            ),
            &trusted,
            aud,
            body,
            &mut cache,
            now
        )
        .is_ok());
        assert!(verify_a2a_bearer_jwt_at(
            &make(
                now + JWT_CLOCK_SKEW_SECS + 1,
                now + JWT_CLOCK_SKEW_SECS + 61,
                "j-iat-err",
                &b64_digest
            ),
            &trusted,
            aud,
            body,
            &mut cache,
            now
        )
        .is_err());
        assert!(verify_a2a_bearer_jwt_at(
            &make(
                now - JWT_CLOCK_SKEW_SECS - 60,
                now - JWT_CLOCK_SKEW_SECS,
                "j-exp-ok",
                &b64_digest
            ),
            &trusted,
            aud,
            body,
            &mut cache,
            now
        )
        .is_ok());
        assert!(verify_a2a_bearer_jwt_at(
            &make(
                now - JWT_CLOCK_SKEW_SECS - 61,
                now - JWT_CLOCK_SKEW_SECS - 1,
                "j-exp-err",
                &b64_digest
            ),
            &trusted,
            aud,
            body,
            &mut cache,
            now
        )
        .is_err());
        assert!(verify_a2a_bearer_jwt_at(
            &make(now, now, "j-exp-eq-iat", &b64_digest),
            &trusted,
            aud,
            body,
            &mut cache,
            now
        )
        .is_err());

        let before_len = cache.len();
        let oversized_jti = "a".repeat(MAX_JWT_JTI_BYTES + 1);
        for bad_jti in ["", "   ", "has space", "bad\njti", oversized_jti.as_str()] {
            let tok = make(now, now + 60, bad_jti, &b64_digest);
            assert!(verify_a2a_bearer_jwt_at(&tok, &trusted, aud, body, &mut cache, now).is_err());
            assert_eq!(cache.len(), before_len);
        }
        for bad_tok in ["a.b", "a.b.c.d", ".b.c", "a..c", "a.b.", ""] {
            assert!(
                verify_a2a_bearer_jwt_at(bad_tok, &trusted, aud, body, &mut cache, now).is_err()
            );
            assert_eq!(cache.len(), before_len);
        }
        assert!(verify_a2a_bearer_jwt_at(
            &make(now, now + 60, "j-hex-ok", &hex_digest),
            &trusted,
            aud,
            body,
            &mut cache,
            now
        )
        .is_ok());
    }

    #[test]
    fn ed25519_key_and_signature_decoding_boundaries() {
        let identity = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let vk_bytes = identity.verifying_key().to_bytes();

        for encoded in [
            URL_SAFE_NO_PAD.encode(vk_bytes),
            URL_SAFE.encode(vk_bytes),
            STANDARD.encode(vk_bytes),
            STANDARD_NO_PAD.encode(vk_bytes),
        ] {
            let decoded = decode_verifying_key_b64url(&encoded).unwrap();
            assert_eq!(decoded.to_bytes(), vk_bytes);
        }

        for bad_key in [
            URL_SAFE_NO_PAD.encode([0x11u8; 31]),
            URL_SAFE_NO_PAD.encode([0x11u8; 33]),
            "!!!invalid-base64!!!".to_string(),
        ] {
            assert!(decode_verifying_key_b64url(&bad_key).is_err());
        }

        let msg = b"animus-ed25519-boundary-payload";
        let sig_b64 = identity.sign_b64url(msg);
        assert!(verify_ed25519_b64url(&identity.verifying_key(), msg, &sig_b64).unwrap());

        let sig_63 = URL_SAFE_NO_PAD.encode([0x22u8; 63]);
        let sig_65 = URL_SAFE_NO_PAD.encode([0x22u8; 65]);
        assert!(verify_ed25519_b64url(&identity.verifying_key(), msg, &sig_63).is_err());
        assert!(verify_ed25519_b64url(&identity.verifying_key(), msg, &sig_65).is_err());
        assert!(!verify_ed25519_b64url(&identity.verifying_key(), b"tampered", &sig_b64).unwrap());
    }
}
