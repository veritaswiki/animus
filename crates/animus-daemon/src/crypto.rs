use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use animus_core::fs_util::{ensure_private_dir, verify_private_file_mode, write_private_bytes};
pub use animus_protocol::security::{
    canonicalize_json_jcs, constant_time_eq, format_relay_auth_transcript, sha256_hex,
    ANIMUS_APPROVAL_ATTESTATION_DOMAIN as HUB_APPROVAL_ATTESTATION_DOMAIN,
};
pub use animus_protocol::{
    AgentCard, AgentCardSignature, Channel, HubApprovalAttestation, HubApprovalAttestationPayload,
};
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::DaemonError;

const MAX_KEY_FILE_BYTES: usize = 4096;
pub const MAX_JWT_REPLAY_JTI_ENTRIES: usize = 4096;
pub const JWT_CLOCK_SKEW_SECS: i64 = 30;
const MAX_JWT_JTI_BYTES: usize = 128;

pub fn sha256_b64url(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

pub fn random_b64url(len: usize) -> Result<String, DaemonError> {
    let mut buf = Zeroizing::new(vec![0u8; len]);
    getrandom::getrandom(buf.as_mut_slice())
        .map_err(|e| DaemonError::Crypto(format!("CSPRNG failure: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf.as_slice()))
}

#[derive(Clone)]
pub struct DeviceIdentity {
    signing_key: SigningKey,
    key_id: String,
    key_path: PathBuf,
}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("key_id", &self.key_id)
            .field("key_path", &self.key_path)
            .finish()
    }
}

impl DeviceIdentity {
    pub fn load_or_generate(profile_dir: &Path, channel: Channel) -> Result<Self, DaemonError> {
        let keys_dir = profile_dir.join("keys");
        ensure_private_dir(&keys_dir)?;

        let key_path = keys_dir.join("relay-ed25519.key");
        let signing_key = match fs::symlink_metadata(&key_path) {
            Ok(meta) => {
                let file_type = meta.file_type();
                if file_type.is_symlink() || !file_type.is_file() {
                    return Err(DaemonError::SecurityViolation(format!(
                        "refusing to load non-regular or symlink Ed25519 key file: {}",
                        key_path.display()
                    )));
                }
                verify_private_file_mode(&key_path)?;
                let file = fs::File::open(&key_path)?;
                let mut raw = Zeroizing::new(String::new());
                file.take((MAX_KEY_FILE_BYTES as u64) + 1)
                    .read_to_string(&mut raw)?;
                if raw.len() > MAX_KEY_FILE_BYTES {
                    return Err(DaemonError::SecurityViolation(format!(
                        "Ed25519 key file exceeds maximum size of {MAX_KEY_FILE_BYTES} bytes: {}",
                        key_path.display()
                    )));
                }
                let decoded = Zeroizing::new(URL_SAFE_NO_PAD.decode(raw.trim()).map_err(|_| {
                    DaemonError::Crypto("invalid Ed25519 key encoding".to_string())
                })?);
                if decoded.len() != 32 {
                    return Err(DaemonError::Crypto(
                        "invalid Ed25519 key length (expected 32 bytes)".to_string(),
                    ));
                }
                let mut seed = Zeroizing::new([0u8; 32]);
                seed.copy_from_slice(&decoded);
                SigningKey::from_bytes(&seed)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let mut seed = Zeroizing::new([0u8; 32]);
                getrandom::getrandom(&mut *seed).map_err(|e| {
                    DaemonError::Crypto(format!("Ed25519 keygen CSPRNG failed: {e}"))
                })?;
                let key = SigningKey::from_bytes(&seed);
                let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(seed.as_slice()));
                write_private_bytes(&key_path, encoded.as_bytes())?;
                key
            }
            Err(err) => return Err(DaemonError::Io(err)),
        };

        let pub_bytes = signing_key.verifying_key().to_bytes();
        let fp = sha256_hex(&pub_bytes);
        let key_id = format!(
            "animus-{}-{}",
            channel.as_str(),
            fp.get(..12).unwrap_or(fp.as_str())
        );

        Ok(Self {
            signing_key,
            key_id,
            key_path,
        })
    }

    pub fn ephemeral(channel: Channel) -> Result<Self, DaemonError> {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut *seed)
            .map_err(|e| DaemonError::Crypto(format!("CSPRNG failure: {e}")))?;
        let signing_key = SigningKey::from_bytes(&seed);
        let fp = sha256_hex(&signing_key.verifying_key().to_bytes());
        Ok(Self {
            signing_key,
            key_id: format!(
                "animus-{}-{}",
                channel.as_str(),
                fp.get(..12).unwrap_or(fp.as_str())
            ),
            key_path: PathBuf::from("<ephemeral>"),
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }

    pub fn public_key_b64url(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.verifying_key().to_bytes())
    }

    pub fn sign_b64url(&self, msg: &[u8]) -> String {
        let sig = self.signing_key.sign(msg);
        URL_SAFE_NO_PAD.encode(sig.to_bytes())
    }

    pub fn sign_relay_challenge(
        &self,
        hub_origin: &str,
        harness_id: &str,
        channel: Channel,
        nonce: &str,
        ts: i64,
    ) -> String {
        let canonical = format_relay_auth_transcript(hub_origin, harness_id, channel, nonce, ts);
        self.sign_b64url(canonical.as_bytes())
    }

    pub fn sign_agent_card(&self, card: &mut AgentCard) -> Result<(), DaemonError> {
        let mut unsigned = card.clone();
        unsigned.signatures.clear();

        let value = serde_json::to_value(&unsigned)?;
        let jcs_payload = canonicalize_json_jcs(&value);
        let protected_json = serde_json::json!({
            "alg": "EdDSA",
            "typ": "JOSE",
            "kid": self.key_id,
        });
        let protected_b64 = URL_SAFE_NO_PAD.encode(canonicalize_json_jcs(&protected_json));
        let payload_b64 = URL_SAFE_NO_PAD.encode(jcs_payload.as_bytes());
        let signing_input = format!("{protected_b64}.{payload_b64}");
        let signature_b64 = self.sign_b64url(signing_input.as_bytes());

        card.signatures = vec![AgentCardSignature {
            protected: protected_b64,
            signature: signature_b64,
            header: None,
        }];
        Ok(())
    }

    pub fn sign_a2a_bearer_jwt(
        &self,
        caller_harness_id: &str,
        audience: &str,
        raw_body: &[u8],
        ttl_secs: i64,
    ) -> Result<String, DaemonError> {
        let now = chrono::Utc::now().timestamp();
        let header = serde_json::json!({
            "alg": "EdDSA",
            "typ": "JWT",
            "kid": self.key_id,
        });
        let claims = serde_json::json!({
            "iss": format!("harness:{caller_harness_id}"),
            "aud": audience,
            "iat": now,
            "exp": now + ttl_secs.clamp(5, 300),
            "jti": uuid::Uuid::new_v4().to_string(),
            "b256": sha256_b64url(raw_body),
        });
        let header_b64 = URL_SAFE_NO_PAD.encode(canonicalize_json_jcs(&header));
        let claims_b64 = URL_SAFE_NO_PAD.encode(canonicalize_json_jcs(&claims));
        let signing_input = format!("{header_b64}.{claims_b64}");
        let sig_b64 = self.sign_b64url(signing_input.as_bytes());
        Ok(format!("{signing_input}.{sig_b64}"))
    }
}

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

pub fn decode_verifying_key_b64url(pubkey_b64: &str) -> Result<VerifyingKey, DaemonError> {
    let trimmed = pubkey_b64.trim();
    let bytes = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| STANDARD.decode(trimmed))
        .or_else(|_| STANDARD_NO_PAD.decode(trimmed))
        .map_err(|_| DaemonError::Crypto("invalid base64url public key".to_string()))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| DaemonError::Crypto("Ed25519 public key must be 32 bytes".to_string()))?;
    VerifyingKey::from_bytes(&arr)
        .map_err(|_| DaemonError::Crypto("invalid Ed25519 public key".to_string()))
}

pub fn verify_ed25519_b64url(
    verifying_key: &VerifyingKey,
    message: &[u8],
    sig_b64: &str,
) -> Result<bool, DaemonError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(sig_b64.trim())
        .map_err(|_| DaemonError::Crypto("invalid base64url signature".to_string()))?;
    let arr: [u8; 64] = bytes
        .try_into()
        .map_err(|_| DaemonError::Crypto("Ed25519 signature must be 64 bytes".to_string()))?;
    let sig = Signature::from_bytes(&arr);
    Ok(verifying_key.verify(message, &sig).is_ok())
}

pub fn verify_relay_challenge_signature(
    verifying_key: &VerifyingKey,
    hub_origin: &str,
    harness_id: &str,
    channel: Channel,
    nonce: &str,
    ts: i64,
    sig_b64: &str,
) -> Result<bool, DaemonError> {
    let payload = format_relay_auth_transcript(hub_origin, harness_id, channel, nonce, ts);
    verify_ed25519_b64url(verifying_key, payload.as_bytes(), sig_b64)
}

pub fn verify_agent_card_signature(
    card: &AgentCard,
    verifying_key: &VerifyingKey,
) -> Result<bool, DaemonError> {
    let Some(sig_entry) = card.signatures.first() else {
        return Ok(false);
    };
    let mut unsigned = card.clone();
    unsigned.signatures.clear();

    let value = serde_json::to_value(&unsigned)?;
    let jcs_payload = canonicalize_json_jcs(&value);
    let payload_b64 = URL_SAFE_NO_PAD.encode(jcs_payload.as_bytes());
    let signing_input = format!("{}.{payload_b64}", sig_entry.protected);

    verify_ed25519_b64url(
        verifying_key,
        signing_input.as_bytes(),
        &sig_entry.signature,
    )
}

pub fn verify_hub_approval_attestation(
    att: &HubApprovalAttestation,
    hub_key: &VerifyingKey,
) -> Result<bool, DaemonError> {
    if att.alg != "EdDSA" {
        return Ok(false);
    }
    let _issued = chrono::DateTime::parse_from_rfc3339(&att.payload.issued_at)
        .map_err(|_| DaemonError::Crypto("invalid attestation issuedAt RFC3339".to_string()))?;
    let expires = chrono::DateTime::parse_from_rfc3339(&att.payload.expires_at)
        .map_err(|_| DaemonError::Crypto("invalid attestation expiresAt RFC3339".to_string()))?;
    if chrono::Utc::now() > expires.with_timezone(&chrono::Utc) {
        return Ok(false);
    }
    verify_ed25519_b64url(hub_key, &att.canonical_signing_bytes(), &att.signature)
}

#[cfg(test)]
mod tests {
    use animus_protocol::a2a::{
        AgentCapabilities, AgentCard, AgentInterface, AgentSkill, A2A_WIRE_VERSION,
    };

    use super::*;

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
}
