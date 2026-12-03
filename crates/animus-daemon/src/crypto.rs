//! Cryptographic primitives for Animus:
//! - Per-channel isolated `0600` Ed25519 device identity (`~/.animus[-dev]/keys/relay-ed25519.key`)
//! - RFC 8785 JSON Canonicalization Scheme (JCS)
//! - RFC 7515 JWS detached `EdDSA` signatures on A2A v1.0.1 [`AgentCard`]
//! - Domain-separated Relay WebSocket challenge signatures (`animus-relay-auth-v1`)
//! - Hub Approval Attestation verification & short-lived Harness-to-Harness Ed25519 Bearer JWTs

use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::{AgentCard, AgentCardSignature, Channel};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::DaemonError;

/// Computes lowercase hex SHA-256 of arbitrary bytes.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Computes base64url (unpadded) SHA-256 of arbitrary bytes.
pub fn sha256_b64url(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

/// Generates `len` cryptographically random bytes encoded as base64url (no padding).
pub fn random_b64url(len: usize) -> Result<String, DaemonError> {
    let mut buf = vec![0u8; len];
    getrandom::getrandom(&mut buf)
        .map_err(|e| DaemonError::Crypto(format!("CSPRNG failure: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// Per-channel Ed25519 device identity persisted with strict POSIX `0600` permissions.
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
    /// Loads an existing `0600` Ed25519 key from `<profile_dir>/keys/relay-ed25519.key`
    /// or generates and atomically writes a new `0600` keypair.
    ///
    /// Refuses to load any existing key file whose Unix mode exposes group/other permissions (`mode & 0o077 != 0`).
    pub fn load_or_generate(profile_dir: &Path, channel: Channel) -> Result<Self, DaemonError> {
        let keys_dir = profile_dir.join("keys");
        fs::create_dir_all(&keys_dir)?;
        set_dir_mode_0700(&keys_dir)?;

        let key_path = keys_dir.join("relay-ed25519.key");
        let signing_key = if key_path.exists() {
            verify_file_mode_0600(&key_path)?;
            let raw = fs::read_to_string(&key_path)?;
            let decoded = URL_SAFE_NO_PAD
                .decode(raw.trim())
                .map_err(|e| DaemonError::Crypto(format!("invalid Ed25519 key encoding: {e}")))?;
            let seed: [u8; 32] = decoded.try_into().map_err(|_| {
                DaemonError::Crypto("invalid Ed25519 key length (expected 32 bytes)".to_string())
            })?;
            SigningKey::from_bytes(&seed)
        } else {
            let mut seed = [0u8; 32];
            getrandom::getrandom(&mut seed)
                .map_err(|e| DaemonError::Crypto(format!("Ed25519 keygen CSPRNG failed: {e}")))?;
            let key = SigningKey::from_bytes(&seed);
            write_secret_file_0600(&key_path, URL_SAFE_NO_PAD.encode(seed).as_bytes())?;
            key
        };

        let pub_bytes = signing_key.verifying_key().to_bytes();
        let fp = sha256_hex(&pub_bytes);
        let key_id = format!("animus-{}-{}", channel.as_str(), &fp[..12]);

        Ok(Self {
            signing_key,
            key_id,
            key_path,
        })
    }

    /// Creates an ephemeral in-memory identity for isolated unit tests.
    pub fn ephemeral(channel: Channel) -> Result<Self, DaemonError> {
        let mut seed = [0u8; 32];
        getrandom::getrandom(&mut seed)
            .map_err(|e| DaemonError::Crypto(format!("CSPRNG failure: {e}")))?;
        let signing_key = SigningKey::from_bytes(&seed);
        let fp = sha256_hex(&signing_key.verifying_key().to_bytes());
        Ok(Self {
            signing_key,
            key_id: format!("animus-{}-{}", channel.as_str(), &fp[..12]),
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

    /// Raw 32-byte Ed25519 public key encoded as unpadded base64url.
    pub fn public_key_b64url(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.verifying_key().to_bytes())
    }

    /// Signs arbitrary bytes with Ed25519 and returns unpadded base64url signature.
    pub fn sign_b64url(&self, msg: &[u8]) -> String {
        let sig = self.signing_key.sign(msg);
        URL_SAFE_NO_PAD.encode(sig.to_bytes())
    }

    /// Signs the domain-separated Cloudflare Relay authentication challenge:
    /// `animus-relay-auth-v1\n{hubOrigin}\n{harnessId}\n{channel}\n{nonce}\n{ts}`
    pub fn sign_relay_challenge(
        &self,
        hub_origin: &str,
        harness_id: &str,
        channel: Channel,
        nonce: &str,
        ts: i64,
    ) -> String {
        let canonical = format_relay_challenge_payload(hub_origin, harness_id, channel, nonce, ts);
        self.sign_b64url(canonical.as_bytes())
    }

    /// Attaches an RFC 7515 detached JWS (`alg: "EdDSA"`, `typ: "JOSE"`) signature over the
    /// RFC 8785 JCS canonicalized [`AgentCard`] payload (with `signatures` omitted).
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

    /// Issues a short-lived Ed25519 Bearer JWT for Harness-to-Harness A2A v1.0.1 calls
    /// containing `iss`, `aud`, `iat`, `exp`, `jti`, and `b256` (SHA-256 of raw HTTP body).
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

/// Formats the exact domain-separated relay challenge string per `spec-a2a-cloudflare.md` §4.2.3.
pub fn format_relay_challenge_payload(
    hub_origin: &str,
    harness_id: &str,
    channel: Channel,
    nonce: &str,
    ts: i64,
) -> String {
    format!(
        "animus-relay-auth-v1\n{}\n{}\n{}\n{}\n{}",
        hub_origin,
        harness_id,
        channel.as_str(),
        nonce,
        ts
    )
}

/// Decodes a raw 32-byte Ed25519 public key from unpadded base64url.
pub fn decode_verifying_key_b64url(pubkey_b64: &str) -> Result<VerifyingKey, DaemonError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(pubkey_b64.trim())
        .map_err(|e| DaemonError::Crypto(format!("invalid base64url public key: {e}")))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| DaemonError::Crypto("Ed25519 public key must be 32 bytes".to_string()))?;
    VerifyingKey::from_bytes(&arr)
        .map_err(|e| DaemonError::Crypto(format!("invalid Ed25519 public key: {e}")))
}

/// Verifies an Ed25519 unpadded base64url signature against `verifying_key`.
pub fn verify_ed25519_b64url(
    verifying_key: &VerifyingKey,
    message: &[u8],
    sig_b64: &str,
) -> Result<bool, DaemonError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(sig_b64.trim())
        .map_err(|e| DaemonError::Crypto(format!("invalid base64url signature: {e}")))?;
    let arr: [u8; 64] = bytes
        .try_into()
        .map_err(|_| DaemonError::Crypto("Ed25519 signature must be 64 bytes".to_string()))?;
    let sig = Signature::from_bytes(&arr);
    Ok(verifying_key.verify(message, &sig).is_ok())
}

/// Verifies a domain-separated Relay authentication challenge signature.
pub fn verify_relay_challenge_signature(
    verifying_key: &VerifyingKey,
    hub_origin: &str,
    harness_id: &str,
    channel: Channel,
    nonce: &str,
    ts: i64,
    sig_b64: &str,
) -> Result<bool, DaemonError> {
    let payload = format_relay_challenge_payload(hub_origin, harness_id, channel, nonce, ts);
    verify_ed25519_b64url(verifying_key, payload.as_bytes(), sig_b64)
}

/// Verifies the first detached EdDSA JWS signature on an A2A v1.0.1 [`AgentCard`].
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

/// Domain separation prefix matching `web/app/src/worker/security/crypto.ts`.
pub const HUB_APPROVAL_ATTESTATION_DOMAIN: &str = "animus-approval-attestation-v1\n";

/// Signed inner payload of a [`HubApprovalAttestation`].
///
/// `issued_at` and `expires_at` preserve exact RFC 3339 strings (e.g. JS `Date.toISOString()`
/// `.000Z` precision) so RFC 8785 JCS canonicalization is byte-for-byte identical across Rust & TS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubApprovalAttestationPayload {
    pub approval_id: String,
    pub task_id: String,
    pub diff_sha256: String,
    pub decision: String,
    pub approver_sub: String,
    pub nonce: String,
    pub issued_at: String,
    pub expires_at: String,
}

/// Cryptographically attested human approval envelope issued by the Hub (or local operator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubApprovalAttestation {
    pub payload: HubApprovalAttestationPayload,
    pub key_id: String,
    pub alg: String,
    pub signature: String,
}

impl HubApprovalAttestation {
    /// Produces the domain-separated JCS canonical byte payload covered by `signature`:
    /// `animus-approval-attestation-v1\n<JCS(payload)>`
    pub fn canonical_signing_bytes(&self) -> Vec<u8> {
        let obj = serde_json::json!({
            "approvalId": self.payload.approval_id,
            "taskId": self.payload.task_id,
            "diffSha256": self.payload.diff_sha256,
            "decision": self.payload.decision,
            "approverSub": self.payload.approver_sub,
            "nonce": self.payload.nonce,
            "issuedAt": self.payload.issued_at,
            "expiresAt": self.payload.expires_at,
        });
        format!(
            "{HUB_APPROVAL_ATTESTATION_DOMAIN}{}",
            canonicalize_json_jcs(&obj)
        )
        .into_bytes()
    }

    /// Verifies `alg == "EdDSA"`, RFC 3339 expiry, and the Hub Ed25519 signature over `payload`.
    pub fn verify(&self, hub_key: &VerifyingKey) -> Result<bool, DaemonError> {
        if self.alg != "EdDSA" {
            return Ok(false);
        }
        let _issued =
            chrono::DateTime::parse_from_rfc3339(&self.payload.issued_at).map_err(|e| {
                DaemonError::Crypto(format!("invalid attestation issuedAt RFC3339: {e}"))
            })?;
        let expires =
            chrono::DateTime::parse_from_rfc3339(&self.payload.expires_at).map_err(|e| {
                DaemonError::Crypto(format!("invalid attestation expiresAt RFC3339: {e}"))
            })?;
        if chrono::Utc::now() > expires.with_timezone(&chrono::Utc) {
            return Ok(false);
        }
        verify_ed25519_b64url(hub_key, &self.canonical_signing_bytes(), &self.signature)
    }
}

/// RFC 8785 JSON Canonicalization Scheme (JCS) deterministic serializer.
///
/// Sorts object keys recursively by UTF-16 code unit order (RFC 8785 §3.2.3) with no
/// superfluous whitespace.
pub fn canonicalize_json_jcs(value: &serde_json::Value) -> String {
    let mut out = String::new();
    write_jcs(value, &mut out);
    out
}

fn write_jcs(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                if f == 0.0 {
                    out.push('0');
                } else {
                    out.push_str(&serde_json::to_string(&f).unwrap_or_else(|_| n.to_string()));
                }
            } else {
                out.push_str(&n.to_string());
            }
        }
        serde_json::Value::String(s) => {
            out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()));
        }
        serde_json::Value::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_jcs(item, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            out.push('{');
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            // RFC 8785 §3.2.3: sort property names by UTF-16 code unit sequence.
            entries.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            for (i, (k, v)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string()));
                out.push(':');
                write_jcs(v, out);
            }
            out.push('}');
        }
    }
}

#[cfg(unix)]
pub fn set_dir_mode_0700(path: &Path) -> Result<(), DaemonError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
pub fn set_dir_mode_0700(_path: &Path) -> Result<(), DaemonError> {
    Ok(())
}

#[cfg(unix)]
pub fn set_file_mode_0600(path: &Path) -> Result<(), DaemonError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
pub fn set_file_mode_0600(_path: &Path) -> Result<(), DaemonError> {
    Ok(())
}

#[cfg(unix)]
pub fn verify_file_mode_0600(path: &Path) -> Result<(), DaemonError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(DaemonError::SecurityViolation(format!(
            "refusing to load private key '{}' with insecure permissions {:04o}; expected 0600",
            path.display(),
            mode
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn verify_file_mode_0600(_path: &Path) -> Result<(), DaemonError> {
    Ok(())
}

#[cfg(unix)]
fn write_secret_file_0600(path: &Path, content: &[u8]) -> Result<(), DaemonError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content)?;
    file.sync_all()?;
    set_file_mode_0600(path)?;
    Ok(())
}

#[cfg(not(unix))]
fn write_secret_file_0600(path: &Path, content: &[u8]) -> Result<(), DaemonError> {
    fs::write(path, content)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use animus_protocol::a2a::{
        AgentCapabilities, AgentCard, AgentInterface, AgentSkill, A2A_WIRE_VERSION,
    };

    use super::*;

    #[test]
    fn jcs_canonicalizer_sorts_keys_recursively_and_strips_whitespace() {
        let val = serde_json::json!({
            "z": 1,
            "a": { "d": true, "b": [3, 2, 1], "c": null },
            "m": "hello"
        });
        assert_eq!(
            canonicalize_json_jcs(&val),
            r#"{"a":{"b":[3,2,1],"c":null,"d":true},"m":"hello","z":1}"#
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
            version: "0.1.0".to_string(),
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

        // Tamper with card name -> signature must fail!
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

        // Replicate exact JS `animus-approval-attestation-v1\n${canonicalizeJson(payload)}`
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
        assert!(att.verify(&hub_id.verifying_key()).unwrap());

        // Wrong algorithm must fail verification
        att.alg = "ES256".to_string();
        assert!(!att.verify(&hub_id.verifying_key()).unwrap());

        // Expired timestamp must fail verification
        att.alg = "EdDSA".to_string();
        att.payload.expires_at = "2020-01-01T00:00:00.000Z".to_string();
        att.signature = hub_id.sign_b64url(&att.canonical_signing_bytes());
        assert!(!att.verify(&hub_id.verifying_key()).unwrap());
    }
}
