use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::DateTime;

use crate::error::CoreError;
use crate::identity::jwk::{aud_matches, extract_str_list};
use crate::identity::spi::VerifiedPrincipal;

const MAX_BEARER_TOKEN_BYTES: usize = 32 * 1024;
const MAX_CLOCK_SKEW_SECS: i64 = 300;

pub(super) struct DecodedJwt {
    pub alg: String,
    pub kid: Option<String>,
    pub signing_input: String,
    pub payload_bytes: Vec<u8>,
    pub sig_bytes: Vec<u8>,
}

fn unauth(msg: &str) -> CoreError {
    CoreError::Unauthorized(msg.to_string())
}

pub(super) fn strip_bearer_prefix(token: &str) -> &str {
    let trimmed = token.trim();
    match trimmed.split_once(' ') {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("bearer") => rest.trim(),
        _ => trimmed,
    }
}

pub(super) fn decode_jwt_segments(token: &str) -> Result<DecodedJwt, CoreError> {
    let cleaned = strip_bearer_prefix(token);
    if cleaned.len() > MAX_BEARER_TOKEN_BYTES {
        return Err(unauth("bearer token exceeds maximum allowed size"));
    }
    let parts: Vec<&str> = cleaned.split('.').collect();
    if parts.len() != 3 {
        return Err(unauth("malformed JWT: expected 3 segments"));
    }
    let dec = |s: &str, msg: &str| URL_SAFE_NO_PAD.decode(s).map_err(|_| unauth(msg));
    let header_bytes = dec(parts[0], "invalid JWT header base64")?;
    let payload_bytes = dec(parts[1], "invalid JWT payload base64")?;
    let sig_bytes = dec(parts[2], "invalid JWT signature base64")?;

    let header: serde_json::Value =
        serde_json::from_slice(&header_bytes).map_err(|_| unauth("invalid JWT header JSON"))?;
    let alg = header
        .get("alg")
        .and_then(|v| v.as_str())
        .ok_or_else(|| unauth("JWT missing alg"))?
        .to_string();
    let kid = header
        .get("kid")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);

    Ok(DecodedJwt {
        alg,
        kid,
        signing_input: format!("{}.{}", parts[0], parts[1]),
        payload_bytes,
        sig_bytes,
    })
}

pub(super) fn verify_claims_to_principal(
    payload_bytes: &[u8],
    expected_iss: &str,
    expected_audience: &str,
    provider_id: &str,
    clock_skew_secs: i64,
    now_ts: i64,
) -> Result<VerifiedPrincipal, CoreError> {
    let claims: serde_json::Value =
        serde_json::from_slice(payload_bytes).map_err(|_| unauth("invalid JWT claims JSON"))?;

    let iss = claims
        .get("iss")
        .and_then(|v| v.as_str())
        .ok_or_else(|| unauth("JWT missing iss"))?;
    if iss.trim_end_matches('/') != expected_iss.trim_end_matches('/') {
        return Err(unauth("JWT issuer mismatch"));
    }
    if !expected_audience.is_empty() && !aud_matches(&claims, expected_audience) {
        return Err(unauth("JWT audience mismatch"));
    }

    let skew = clock_skew_secs.clamp(0, MAX_CLOCK_SKEW_SECS);
    let exp = claims
        .get("exp")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| unauth("JWT missing exp"))?;
    if now_ts > exp.saturating_add(skew) {
        return Err(unauth("JWT expired"));
    }
    if let Some(nbf_val) = claims.get("nbf").filter(|v| !v.is_null()) {
        let nbf = nbf_val.as_i64().ok_or_else(|| unauth("JWT invalid nbf"))?;
        if now_ts.saturating_add(skew) < nbf {
            return Err(unauth("JWT not yet valid"));
        }
    }

    let subject = claims
        .get("sub")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unauth("JWT missing sub"))?
        .to_string();

    Ok(VerifiedPrincipal {
        subject,
        issuer: iss.to_string(),
        provider_id: provider_id.to_string(),
        email: claims
            .get("email")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned),
        scopes: claims
            .get("scope")
            .and_then(|v| v.as_str())
            .map(|s| s.split_whitespace().map(ToOwned::to_owned).collect())
            .unwrap_or_default(),
        roles: extract_str_list(&claims, "roles"),
        memory_spaces: extract_str_list(&claims, "memory_spaces"),
        memory_perms: extract_str_list(&claims, "memory_perms"),
        cardo_roles: extract_str_list(&claims, "cardo_roles"),
        expires_at: DateTime::from_timestamp(exp, 0),
    })
}
