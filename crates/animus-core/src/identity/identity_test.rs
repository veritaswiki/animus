#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    use chrono::Utc;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::error::CoreError;
    use crate::identity::{
        generate_pkce_s256, ClavisOidcIdentityProvider, GenericOidcIdentityProvider,
        IdentityProvider, IdentityProviderRouter, LocalBearerIdentityProvider, OidcProviderConfig,
    };

    struct TestEs256Issuer {
        kid: String,
        keypair: EcdsaKeyPair,
        jwk_x: String,
        jwk_y: String,
    }

    impl TestEs256Issuer {
        fn generate(kid: &str) -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
                .expect("generate ES256 keypair");
            let keypair =
                EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
                    .expect("parse ES256 keypair");
            let pub_bytes = keypair.public_key().as_ref();
            assert_eq!(pub_bytes.len(), 65);
            assert_eq!(pub_bytes[0], 0x04);
            let jwk_x = URL_SAFE_NO_PAD.encode(&pub_bytes[1..33]);
            let jwk_y = URL_SAFE_NO_PAD.encode(&pub_bytes[33..65]);
            Self {
                kid: kid.to_string(),
                keypair,
                jwk_x,
                jwk_y,
            }
        }

        fn sign_jwt(&self, claims: &serde_json::Value) -> String {
            let header = serde_json::json!({
                "alg": "ES256",
                "typ": "JWT",
                "kid": self.kid,
            });
            let h_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
            let p_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
            let signing_input = format!("{h_b64}.{p_b64}");
            let rng = SystemRandom::new();
            let sig = self.keypair.sign(&rng, signing_input.as_bytes()).unwrap();
            let s_b64 = URL_SAFE_NO_PAD.encode(sig.as_ref());
            format!("{signing_input}.{s_b64}")
        }

        async fn spawn_oidc_server(&self, delay_ms: u64) -> std::net::SocketAddr {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let issuer = format!("http://{addr}");
            let jwk_json = serde_json::json!({
                "keys": [{
                    "kty": "EC",
                    "crv": "P-256",
                    "alg": "ES256",
                    "kid": self.kid,
                    "x": self.jwk_x,
                    "y": self.jwk_y,
                }]
            })
            .to_string();
            let disc_json = serde_json::json!({
                "issuer": issuer,
                "authorization_endpoint": format!("{issuer}/oauth/authorize"),
                "token_endpoint": format!("{issuer}/oauth/token"),
                "userinfo_endpoint": format!("{issuer}/oauth/userinfo"),
                "jwks_uri": format!("{issuer}/oauth/jwks"),
                "scopes_supported": ["openid", "email", "profile", "mcp:memory", "cardo"],
                "claims_supported": ["sub", "email", "memory_spaces", "memory_perms", "cardo_roles"],
            })
            .to_string();

            tokio::spawn(async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    let disc = disc_json.clone();
                    let jwks = jwk_json.clone();
                    tokio::spawn(async move {
                        if delay_ms > 0 {
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        }
                        let mut buf = vec![0u8; 4096];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let first = req.lines().next().unwrap_or("");
                        let (status, body) =
                            if first.starts_with("GET /.well-known/openid-configuration") {
                                ("200 OK", disc)
                            } else if first.starts_with("GET /oauth/jwks") {
                                ("200 OK", jwks)
                            } else {
                                ("404 Not Found", r#"{"error":"not_found"}"#.to_string())
                            };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    });
                }
            });
            addr
        }
    }

    #[tokio::test]
    async fn local_bearer_constant_time_and_revocation_fail_closed() {
        let local_tok = ["loc", "_bearer_", "high_entropy_424242"].concat();
        let provider = LocalBearerIdentityProvider::new(
            "local-bearer",
            &local_tok,
            "local-operator",
            vec!["admin".to_string()],
            vec!["owner".to_string()],
        )
        .unwrap();

        let p = provider
            .verify_bearer(&format!("Bearer {local_tok}"), "animus")
            .await
            .unwrap();
        assert_eq!(p.subject, "local-operator");

        // Wrong token fails closed 401.
        let wrong = ["loc", "_bearer_", "wrong_000000"].concat();
        assert!(matches!(
            provider.verify_bearer(&wrong, "animus").await.unwrap_err(),
            CoreError::Unauthorized(_)
        ));

        // Revocation fails closed immediately.
        provider.revoke();
        assert!(!provider.health().await.unwrap());
        assert!(matches!(
            provider
                .verify_bearer(&local_tok, "animus")
                .await
                .unwrap_err(),
            CoreError::Unauthorized(_)
        ));
    }

    #[tokio::test]
    async fn clavis_oidc_es256_claims_pkce_negative_cases_and_arcswap_hot_swap() {
        let issuer_keys = TestEs256Issuer::generate("clavis-es256-k1");
        let addr = issuer_keys.spawn_oidc_server(0).await;
        let issuer_url = format!("http://{addr}");

        let clavis_oidc = Arc::new(
            ClavisOidcIdentityProvider::new(
                "clavis-oidc",
                &issuer_url,
                "animus-client",
                Duration::from_secs(2),
            )
            .unwrap(),
        );
        let disc = clavis_oidc.refresh_discovery_and_jwks().await.unwrap();
        assert_eq!(disc.issuer, issuer_url);

        // PKCE S256 authorize URL generation.
        let pkce = generate_pkce_s256("a".repeat(64)).unwrap();
        assert_eq!(pkce.method, "S256");
        let auth_url = clavis_oidc
            .build_authorize_url(
                "http://127.0.0.1:17420/callback",
                &["openid", "mcp:memory", "cardo"],
                "state-xyz",
                &pkce,
            )
            .unwrap();
        assert!(auth_url.as_str().contains("code_challenge_method=S256"));

        // 1. Valid ES256 JWT with Clavis federated claims.
        let exp = Utc::now().timestamp() + 300;
        let valid_jwt = issuer_keys.sign_jwt(&serde_json::json!({
            "iss": issuer_url,
            "sub": "user-op-1",
            "aud": "animus",
            "exp": exp,
            "email": "op@example.com",
            "scope": "openid mcp:memory cardo",
            "memory_spaces": ["ops-infra", "work-biz"],
            "memory_perms": ["read", "write"],
            "cardo_roles": ["operator"],
        }));
        let principal = clavis_oidc
            .verify_bearer(&valid_jwt, "animus")
            .await
            .unwrap();
        assert_eq!(principal.subject, "user-op-1");
        assert_eq!(principal.memory_spaces, vec!["ops-infra", "work-biz"]);
        assert_eq!(principal.memory_perms, vec!["read", "write"]);
        assert_eq!(principal.cardo_roles, vec!["operator"]);

        // Negative Case 2: Bad signature / wrong audience / expired token -> all 401 Unauthorized.
        // Deterministically corrupt the first byte of the signature segment (never a trailing padding char).
        let jwt_parts: Vec<&str> = valid_jwt.split('.').collect();
        let flipped_first = if jwt_parts[2].starts_with('A') {
            'B'
        } else {
            'A'
        };
        let tampered_sig = format!("{flipped_first}{}", &jwt_parts[2][1..]);
        let tampered = format!("{}.{}.{}", jwt_parts[0], jwt_parts[1], tampered_sig);
        assert!(matches!(
            clavis_oidc
                .verify_bearer(&tampered, "animus")
                .await
                .unwrap_err(),
            CoreError::Unauthorized(_)
        ));
        assert!(matches!(
            clavis_oidc
                .verify_bearer(&valid_jwt, "wrong-aud")
                .await
                .unwrap_err(),
            CoreError::Unauthorized(_)
        ));
        let expired_jwt = issuer_keys.sign_jwt(&serde_json::json!({
            "iss": issuer_url,
            "sub": "user-op-1",
            "aud": "animus",
            "exp": Utc::now().timestamp() - 120,
        }));
        assert!(matches!(
            clavis_oidc
                .verify_bearer(&expired_jwt, "animus")
                .await
                .unwrap_err(),
            CoreError::Unauthorized(_)
        ));

        // Negative Case 1: Network down -> health false / verify fails closed.
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let offline = ClavisOidcIdentityProvider::new(
            "clavis-offline",
            format!("http://{dead_addr}"),
            "animus-client",
            Duration::from_millis(400),
        )
        .unwrap();
        assert!(!offline.health().await.unwrap());
        assert!(matches!(
            offline
                .verify_bearer(&valid_jwt, "animus")
                .await
                .unwrap_err(),
            CoreError::Unauthorized(_)
        ));

        // Negative Case 3: Timeout -> hot_swap fails closed and preserves active provider.
        let slow_addr = issuer_keys.spawn_oidc_server(300).await;
        let slow_oidc = Arc::new(
            GenericOidcIdentityProvider::new(OidcProviderConfig {
                provider_id: "slow-oidc".to_string(),
                issuer_url: format!("http://{slow_addr}"),
                client_id: "animus-client".to_string(),
                http_timeout: Duration::from_millis(60),
                jwks_ttl: Duration::from_secs(60),
                clock_skew_secs: 30,
            })
            .unwrap(),
        );

        // Runtime ArcSwap hot-swap: Local -> Clavis OIDC -> Generic OIDC.
        let local_tok = ["loc", "_swap_", "tok_555555"].concat();
        let local = Arc::new(
            LocalBearerIdentityProvider::new(
                "local-bearer",
                &local_tok,
                "local-op",
                vec![],
                vec![],
            )
            .unwrap(),
        );
        let router = IdentityProviderRouter::with_timeouts(
            local,
            Duration::from_millis(120),
            Duration::from_secs(2),
        );
        assert_eq!(router.active_provider_id(), "local-bearer");
        assert_eq!(router.generation(), 1);

        // Slow OIDC hot_swap fails closed and preserves local-bearer.
        assert!(router.hot_swap(slow_oidc).await.is_err());
        assert_eq!(router.active_provider_id(), "local-bearer");
        assert_eq!(router.generation(), 1);

        // Healthy Clavis OIDC hot_swap succeeds atomically.
        router.hot_swap(clavis_oidc).await.unwrap();
        assert_eq!(router.active_provider_id(), "clavis-oidc");
        assert_eq!(router.generation(), 2);
        let p2 = router.verify_bearer(&valid_jwt, "animus").await.unwrap();
        assert_eq!(p2.subject, "user-op-1");
        assert!(router.oidc_metadata().is_some());

        // Hot-swap to GenericOidcIdentityProvider succeeds atomically.
        let generic = Arc::new(
            GenericOidcIdentityProvider::new(OidcProviderConfig {
                provider_id: "generic-oidc".to_string(),
                issuer_url,
                client_id: "animus-client".to_string(),
                http_timeout: Duration::from_secs(2),
                jwks_ttl: Duration::from_secs(300),
                clock_skew_secs: 30,
            })
            .unwrap(),
        );
        router.hot_swap(generic).await.unwrap();
        assert_eq!(router.active_provider_id(), "generic-oidc");
        assert_eq!(router.generation(), 3);
    }
}
