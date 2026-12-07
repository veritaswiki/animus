use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ed25519_dalek::{Signature as Ed25519Sig, Verifier, VerifyingKey};
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwkKey {
    pub kty: String,
    #[serde(default, rename = "use", skip_serializing_if = "Option::is_none")]
    pub key_use: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crv: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwkSet {
    #[serde(default)]
    pub keys: Vec<JwkKey>,
}

fn jwk_compatible_for_sig(key: &JwkKey, alg: &str) -> bool {
    key.key_use.as_deref().map_or(true, |u| u == "sig")
        && key.alg.as_deref().map_or(true, |a| a == alg)
}

pub(crate) fn select_jwk<'a>(
    jwks: &'a JwkSet,
    kid: Option<&str>,
    alg: &str,
) -> Result<&'a JwkKey, CoreError> {
    if let Some(target) = kid {
        return jwks
            .keys
            .iter()
            .find(|k| k.kid.as_deref() == Some(target) && jwk_compatible_for_sig(k, alg))
            .ok_or_else(|| {
                CoreError::Unauthorized(format!(
                    "no compatible signing JWK matching kid '{target}'"
                ))
            });
    }
    jwks.keys
        .iter()
        .find(|k| jwk_compatible_for_sig(k, alg))
        .ok_or_else(|| CoreError::Unauthorized("JWKS contains no matching key".to_string()))
}

pub(crate) fn verify_jwt_signature(
    key: &JwkKey,
    alg: &str,
    signing_input: &[u8],
    sig_bytes: &[u8],
) -> Result<(), CoreError> {
    match alg {
        "ES256" => {
            if key.kty != "EC" || key.crv.as_deref() != Some("P-256") {
                return Err(CoreError::Unauthorized(
                    "JWK key type/curve incompatible with ES256".to_string(),
                ));
            }
            let x = URL_SAFE_NO_PAD
                .decode(key.x.as_deref().unwrap_or(""))
                .map_err(|_| CoreError::Unauthorized("invalid ES256 JWK x".to_string()))?;
            let y = URL_SAFE_NO_PAD
                .decode(key.y.as_deref().unwrap_or(""))
                .map_err(|_| CoreError::Unauthorized("invalid ES256 JWK y".to_string()))?;
            if x.len() != 32 || y.len() != 32 {
                return Err(CoreError::Unauthorized(
                    "ES256 JWK coordinates must be 32 bytes each".to_string(),
                ));
            }
            let mut uncompressed = Vec::with_capacity(65);
            uncompressed.push(0x04);
            uncompressed.extend_from_slice(&x);
            uncompressed.extend_from_slice(&y);
            let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &uncompressed);
            verifier.verify(signing_input, sig_bytes).map_err(|_| {
                CoreError::Unauthorized("ES256 signature verification failed".to_string())
            })
        }
        "EdDSA" => {
            if key.kty != "OKP" || key.crv.as_deref() != Some("Ed25519") {
                return Err(CoreError::Unauthorized(
                    "JWK key type/curve incompatible with EdDSA".to_string(),
                ));
            }
            let x = URL_SAFE_NO_PAD
                .decode(key.x.as_deref().unwrap_or(""))
                .map_err(|_| CoreError::Unauthorized("invalid Ed25519 JWK x".to_string()))?;
            let pk_bytes: [u8; 32] = x.try_into().map_err(|_| {
                CoreError::Unauthorized("Ed25519 JWK x must be 32 bytes".to_string())
            })?;
            let vk = VerifyingKey::from_bytes(&pk_bytes)
                .map_err(|_| CoreError::Unauthorized("invalid Ed25519 public key".to_string()))?;
            let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
                CoreError::Unauthorized("Ed25519 signature must be 64 bytes".to_string())
            })?;
            let sig = Ed25519Sig::from_bytes(&sig_arr);
            vk.verify(signing_input, &sig).map_err(|_| {
                CoreError::Unauthorized("EdDSA signature verification failed".to_string())
            })
        }
        other => Err(CoreError::Unauthorized(format!(
            "unsupported JWT algorithm '{other}'"
        ))),
    }
}

pub(crate) fn aud_matches(claims: &serde_json::Value, expected: &str) -> bool {
    match claims.get("aud") {
        Some(serde_json::Value::String(s)) => s == expected,
        Some(serde_json::Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some(expected)),
        _ => false,
    }
}

pub(crate) fn extract_str_list(claims: &serde_json::Value, key: &str) -> Vec<String> {
    claims
        .get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                .collect()
        })
        .unwrap_or_default()
}
