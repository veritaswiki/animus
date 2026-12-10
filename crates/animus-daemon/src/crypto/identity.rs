use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use animus_core::fs_util::{ensure_private_dir, verify_private_file_mode, write_private_bytes};
use animus_protocol::security::{canonicalize_json_jcs, format_relay_auth_transcript, sha256_hex};
use animus_protocol::{AgentCard, AgentCardSignature, Channel};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

use super::{sha256_b64url, MAX_KEY_FILE_BYTES};
use crate::error::DaemonError;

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
