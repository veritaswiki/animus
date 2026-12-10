use std::collections::{HashMap, VecDeque};

use animus_protocol::security::{constant_time_eq, sha256_hex};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;

use super::{
    sha256_b64url, verify_ed25519_b64url, JWT_CLOCK_SKEW_SECS, MAX_JWT_JTI_BYTES,
    MAX_JWT_REPLAY_JTI_ENTRIES,
};
use crate::error::DaemonError;

#[derive(Debug, Clone)]
pub struct BoundedJtiReplayCache {
    capacity: usize,
    entries: HashMap<String, i64>,
    order: VecDeque<String>,
}

impl Default for BoundedJtiReplayCache {
    fn default() -> Self {
        Self::new(MAX_JWT_REPLAY_JTI_ENTRIES)
    }
}

impl BoundedJtiReplayCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn prune_expired(&mut self, now_ts: i64) {
        self.entries
            .retain(|_, exp| exp.saturating_add(JWT_CLOCK_SKEW_SECS) >= now_ts);
        self.order.retain(|jti| self.entries.contains_key(jti));
    }

    pub fn check_and_insert(&mut self, jti: String, exp: i64, now_ts: i64) -> bool {
        while let Some(front) = self.order.front() {
            match self.entries.get(front) {
                Some(&front_exp) if front_exp.saturating_add(JWT_CLOCK_SKEW_SECS) < now_ts => {
                    if let Some(evicted) = self.order.pop_front() {
                        self.entries.remove(&evicted);
                    }
                }
                None => {
                    self.order.pop_front();
                }
                _ => break,
            }
        }

        if let Some(&existing_exp) = self.entries.get(&jti) {
            if existing_exp.saturating_add(JWT_CLOCK_SKEW_SECS) >= now_ts {
                return false;
            }
            self.entries.remove(&jti);
        }

        if self.entries.len() >= self.capacity {
            self.prune_expired(now_ts);
        }

        while self.entries.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }

        self.entries.insert(jti.clone(), exp);
        self.order.push_back(jti);
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedA2aJwtClaims {
    pub issuer: String,
    pub peer_id: String,
    pub audience: String,
    pub iat: i64,
    pub exp: i64,
    pub jti: String,
    pub b256: String,
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    typ: Option<String>,
}

#[derive(Deserialize)]
struct JwtClaims {
    iss: String,
    aud: String,
    iat: i64,
    exp: i64,
    jti: String,
    b256: String,
}

fn normalize_audience(raw: &str) -> &str {
    raw.trim().trim_end_matches('/')
}

fn resolve_trusted_peer_key<'a>(
    issuer: &'a str,
    trusted_peers: &'a HashMap<String, VerifyingKey>,
) -> Option<(&'a str, &'a VerifyingKey)> {
    if let Some(key) = trusted_peers.get(issuer) {
        let peer_id = issuer.strip_prefix("harness:").unwrap_or(issuer);
        return Some((peer_id, key));
    }
    let stripped = issuer.strip_prefix("harness:")?;
    trusted_peers.get(stripped).map(|key| (stripped, key))
}

pub fn verify_a2a_bearer_jwt(
    jwt: &str,
    trusted_peers: &HashMap<String, VerifyingKey>,
    expected_audience: &str,
    raw_body: &[u8],
    replay_cache: &mut BoundedJtiReplayCache,
) -> Result<VerifiedA2aJwtClaims, DaemonError> {
    verify_a2a_bearer_jwt_at(
        jwt,
        trusted_peers,
        expected_audience,
        raw_body,
        replay_cache,
        chrono::Utc::now().timestamp(),
    )
}

pub fn verify_a2a_bearer_jwt_at(
    jwt: &str,
    trusted_peers: &HashMap<String, VerifyingKey>,
    expected_audience: &str,
    raw_body: &[u8],
    replay_cache: &mut BoundedJtiReplayCache,
    now_ts: i64,
) -> Result<VerifiedA2aJwtClaims, DaemonError> {
    let trimmed = jwt.trim();
    let mut parts = trimmed.split('.');
    let (Some(header_b64), Some(claims_b64), Some(sig_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(DaemonError::SecurityViolation(
            "malformed peer JWT compact serialization".to_string(),
        ));
    };
    if header_b64.is_empty() || claims_b64.is_empty() || sig_b64.is_empty() {
        return Err(DaemonError::SecurityViolation(
            "malformed peer JWT contains empty segment".to_string(),
        ));
    }

    let header_bytes = URL_SAFE_NO_PAD.decode(header_b64).map_err(|_| {
        DaemonError::SecurityViolation("invalid peer JWT header encoding".to_string())
    })?;
    let header: JwtHeader = serde_json::from_slice(&header_bytes)
        .map_err(|_| DaemonError::SecurityViolation("invalid peer JWT header JSON".to_string()))?;
    if header.alg != "EdDSA" {
        return Err(DaemonError::SecurityViolation(
            "unsupported peer JWT alg; expected EdDSA".to_string(),
        ));
    }
    if let Some(ref typ) = header.typ {
        if !typ.eq_ignore_ascii_case("JWT") {
            return Err(DaemonError::SecurityViolation(
                "unsupported peer JWT typ".to_string(),
            ));
        }
    }

    let claims_bytes = URL_SAFE_NO_PAD.decode(claims_b64).map_err(|_| {
        DaemonError::SecurityViolation("invalid peer JWT claims encoding".to_string())
    })?;
    let claims: JwtClaims = serde_json::from_slice(&claims_bytes)
        .map_err(|_| DaemonError::SecurityViolation("invalid peer JWT claims JSON".to_string()))?;

    let issuer = claims.iss.trim();
    if issuer.is_empty() {
        return Err(DaemonError::SecurityViolation(
            "peer JWT missing issuer".to_string(),
        ));
    }
    let Some((peer_id, verifying_key)) = resolve_trusted_peer_key(issuer, trusted_peers) else {
        return Err(DaemonError::SecurityViolation(
            "untrusted peer JWT issuer".to_string(),
        ));
    };

    let signing_input = format!("{header_b64}.{claims_b64}");
    let sig_valid = verify_ed25519_b64url(verifying_key, signing_input.as_bytes(), sig_b64)
        .map_err(|_| DaemonError::SecurityViolation("malformed peer JWT signature".to_string()))?;
    if !sig_valid {
        return Err(DaemonError::SecurityViolation(
            "invalid peer JWT Ed25519 signature".to_string(),
        ));
    }

    let expected_aud = normalize_audience(expected_audience);
    let actual_aud = normalize_audience(&claims.aud);
    if expected_aud.is_empty() || !constant_time_eq(actual_aud.as_bytes(), expected_aud.as_bytes())
    {
        return Err(DaemonError::SecurityViolation(
            "peer JWT audience mismatch".to_string(),
        ));
    }

    if claims.exp <= claims.iat {
        return Err(DaemonError::SecurityViolation(
            "peer JWT exp must be greater than iat".to_string(),
        ));
    }
    if claims.iat > now_ts.saturating_add(JWT_CLOCK_SKEW_SECS) {
        return Err(DaemonError::SecurityViolation(
            "peer JWT iat is too far in the future".to_string(),
        ));
    }
    if now_ts > claims.exp.saturating_add(JWT_CLOCK_SKEW_SECS) {
        return Err(DaemonError::SecurityViolation(
            "peer JWT has expired".to_string(),
        ));
    }

    let expected_b256_b64 = sha256_b64url(raw_body);
    let expected_b256_hex = sha256_hex(raw_body);
    let b256_trimmed = claims.b256.trim();
    let digest_ok = constant_time_eq(b256_trimmed.as_bytes(), expected_b256_b64.as_bytes())
        | constant_time_eq(b256_trimmed.as_bytes(), expected_b256_hex.as_bytes());
    if !digest_ok {
        return Err(DaemonError::SecurityViolation(
            "peer JWT body digest b256 mismatch".to_string(),
        ));
    }

    let jti_trimmed = claims.jti.trim();
    if jti_trimmed.is_empty()
        || jti_trimmed.len() > MAX_JWT_JTI_BYTES
        || jti_trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(DaemonError::SecurityViolation(
            "peer JWT jti is missing or malformed".to_string(),
        ));
    }
    if !replay_cache.check_and_insert(jti_trimmed.to_string(), claims.exp, now_ts) {
        return Err(DaemonError::SecurityViolation(
            "peer JWT jti replay detected".to_string(),
        ));
    }

    Ok(VerifiedA2aJwtClaims {
        issuer: issuer.to_string(),
        peer_id: peer_id.to_string(),
        audience: actual_aud.to_string(),
        iat: claims.iat,
        exp: claims.exp,
        jti: jti_trimmed.to_string(),
        b256: b256_trimmed.to_string(),
    })
}
