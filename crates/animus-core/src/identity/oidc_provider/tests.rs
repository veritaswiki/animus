#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    use url::Url;

    use super::super::endpoint::{build_discovery_url, validate_oidc_endpoint};
    use super::super::jwt::{decode_jwt_segments, strip_bearer_prefix, verify_claims_to_principal};

    #[test]
    fn build_discovery_url_strips_query_and_fragment() {
        let base = Url::parse("https://idp.example.com/realms/main/?a=1#frag").expect("url");
        assert_eq!(
            build_discovery_url(&base).as_str(),
            "https://idp.example.com/realms/main/.well-known/openid-configuration"
        );
    }

    #[test]
    fn validate_oidc_endpoint_blocks_ssrf_and_reserved_ranges() {
        let https_issuer = Url::parse("https://idp.example.com").expect("https issuer");
        assert!(validate_oidc_endpoint(&https_issuer, "https://idp.example.com/jwks").is_ok());

        let dynamic_ips = [
            Ipv4Addr::new(127, 0, 0, 1),
            Ipv4Addr::new(10, 0, 0, 1),
            Ipv4Addr::new(169, 254, 169, 254),
            Ipv4Addr::new(100, 64, 0, 1),
            Ipv4Addr::new(198, 18, 0, 1),
            Ipv4Addr::new(0, 0, 0, 1),
            Ipv4Addr::new(192, 0, 0, 1),
            Ipv4Addr::new(240, 0, 0, 1),
        ];
        for ip in dynamic_ips {
            let raw = format!("https://{ip}/jwks");
            assert!(
                validate_oidc_endpoint(&https_issuer, &raw).is_err(),
                "must reject {raw}"
            );
        }

        let cred_uri = format!("https://{}:{}@example.com/jwks", "u", "p");
        assert!(validate_oidc_endpoint(&https_issuer, &cred_uri).is_err());

        let rejected = [
            "http://idp.example.com/jwks",
            "https://idp.example.com/jwks#frag",
            "https://[::1]/jwks",
            "https://[fc00::1]/jwks",
            "https://[fe80::1]/jwks",
            "https://[::ffff:127.0.0.1]/jwks",
            "https://[64:ff9b::192.0.2.1]/jwks",
            "https://[2001:db8::1]/jwks",
            "https://localhost/jwks",
            "https://sub.localhost/jwks",
            "https://metadata.google.internal/jwks",
            "https://metadata.goog/jwks",
            "https://svc.internal/jwks",
            "https://svc.local/jwks",
        ];
        for raw in rejected {
            assert!(
                validate_oidc_endpoint(&https_issuer, raw).is_err(),
                "must reject {raw}"
            );
        }

        let loopback_issuer = Url::parse("http://127.0.0.1:8080").expect("loopback issuer");
        assert!(validate_oidc_endpoint(&loopback_issuer, "http://127.0.0.1:8080/jwks").is_ok());
        assert!(validate_oidc_endpoint(&loopback_issuer, "https://localhost:8443/jwks").is_ok());
        assert!(validate_oidc_endpoint(&loopback_issuer, "http://idp.example.com/jwks").is_err());
        assert!(validate_oidc_endpoint(&loopback_issuer, "ftp://127.0.0.1/jwks").is_err());

        let plain_http_issuer = Url::parse("http://idp.example.com").expect("plain http");
        assert!(validate_oidc_endpoint(&plain_http_issuer, "http://idp.example.com/jwks").is_err());
    }

    #[test]
    fn strip_bearer_prefix_and_decode_jwt_segments_enforce_bounds() {
        assert_eq!(strip_bearer_prefix("Bearer abc.def.ghi"), "abc.def.ghi");
        assert_eq!(strip_bearer_prefix("  bearer   abc  "), "abc");
        assert_eq!(strip_bearer_prefix("raw_token"), "raw_token");
        assert_eq!(strip_bearer_prefix("  "), "");

        assert!(decode_jwt_segments("only.two").is_err());
        assert!(decode_jwt_segments("a.b.c.d").is_err());
        assert!(decode_jwt_segments(&"a".repeat(40 * 1024)).is_err());

        let bad_hdr = URL_SAFE_NO_PAD.encode(b"{}");
        let body = URL_SAFE_NO_PAD.encode(b"{}");
        let sig = URL_SAFE_NO_PAD.encode(b"sig");
        assert!(decode_jwt_segments(&format!("{bad_hdr}.{body}.{sig}")).is_err());

        let ok_hdr = URL_SAFE_NO_PAD.encode(br#"{"alg":"EdDSA","kid":"k1"}"#);
        let dec = decode_jwt_segments(&format!("Bearer {ok_hdr}.{body}.{sig}")).expect("decode");
        assert_eq!(dec.alg, "EdDSA");
        assert_eq!(dec.kid.as_deref(), Some("k1"));
    }

    #[test]
    fn verify_claims_to_principal_enforces_iss_aud_exp_nbf_and_sub() {
        let now = 1_700_000_000i64;
        let valid = serde_json::json!({
            "iss": "https://idp.example.com/",
            "sub": "user-1",
            "aud": "animus-api",
            "exp": now + 60,
            "nbf": now - 10,
            "email": "u@example.com",
            "scope": "read write",
            "roles": ["admin"],
            "memory_spaces": ["default"],
            "memory_perms": ["rw"],
            "cardo_roles": ["member"]
        });
        let principal = verify_claims_to_principal(
            &serde_json::to_vec(&valid).expect("json"),
            "https://idp.example.com",
            "animus-api",
            "oidc-main",
            30,
            now,
        )
        .expect("valid principal");
        assert_eq!(principal.subject, "user-1");
        assert_eq!(principal.email.as_deref(), Some("u@example.com"));
        assert_eq!(principal.scopes, vec!["read", "write"]);
        assert_eq!(principal.roles, vec!["admin"]);

        let bad_nbf = serde_json::json!({
            "iss": "https://idp.example.com",
            "sub": "user-1",
            "exp": now + 60,
            "nbf": "9999999999"
        });
        assert!(verify_claims_to_principal(
            &serde_json::to_vec(&bad_nbf).expect("json"),
            "https://idp.example.com",
            "",
            "oidc-main",
            30,
            now,
        )
        .is_err());

        let expired = serde_json::json!({
            "iss": "https://idp.example.com",
            "sub": "user-1",
            "exp": now - 100
        });
        assert!(verify_claims_to_principal(
            &serde_json::to_vec(&expired).expect("json"),
            "https://idp.example.com",
            "",
            "oidc-main",
            30,
            now,
        )
        .is_err());

        let empty_sub = serde_json::json!({
            "iss": "https://idp.example.com",
            "sub": "",
            "exp": now + 60
        });
        assert!(verify_claims_to_principal(
            &serde_json::to_vec(&empty_sub).expect("json"),
            "https://idp.example.com",
            "",
            "oidc-main",
            30,
            now,
        )
        .is_err());
    }
}
