//! Animus Polycentric Field Root identity (`NoemaKeypair`) and out-of-repo atomic `0600`
//! keystore (`FieldRootKeystore`).
//!
//! - Stores Ed25519 + X25519 Field Root key material under
//!   `<profile>/noema/root-identity.json` (kept for v0.3.0 backwards compatibility)
//!   with strict `0700`/`0600` permissions and out-of-repo boundary enforcement.
//! - Zeroizes all secret key material on drop (`Zeroizing`) and redacts private
//!   keys in `Debug` output.
//! - Supports ephemeral diskless generation for tests and child Locus derivation.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::security::sha256_hex;
use animus_protocol::{LocusCapabilityMask, LocusLineageCert};
use chrono::{Duration, Utc};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::{Zeroize, Zeroizing};

use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, verify_private_file_mode, write_private_file};
use crate::noema::{
    b64_decode_fixed, b64_encode, fill_os_random, is_all_zero, parse_rfc3339_utc,
    verify_ed25519_sig,
};
use crate::profile;

/// Filename for persisted Field Root identity inside `<profile>/noema/`.
pub const NOEMA_ROOT_IDENTITY_FILENAME: &str = "root-identity.json";

/// Canonical default Prime locus identifier for a newly initialized Animus Polycentric Field.
pub const DEFAULT_PRIME_LOCUS_ID: &str = "locus-prime-01";

/// Default validity period (in days) for a self-signed root lineage certificate.
pub const DEFAULT_ROOT_CERT_VALIDITY_DAYS: i64 = 365;

const ROOT_IDENTITY_FILE_VERSION: u32 = 1;

/// Derives the canonical deterministic `field_root_id` for an Animus Polycentric Field
/// from a 32-byte Root Ed25519 public key:
/// `noema-field-<first 16 lowercase hex chars of SHA-256(root_ed25519_pk)>`
/// (prefix preserved for strict v0.3.0 wire & persisted keystore backwards compatibility).
pub fn derive_field_root_id(root_ed25519_pk: &[u8; 32]) -> String {
    let digest = sha256_hex(root_ed25519_pk);
    format!("noema-field-{}", digest.get(..16).unwrap_or(&digest))
}

/// Parameters for issuing a custom self-signed root (`lineage_depth = 0`) [`LocusLineageCert`].
#[derive(Debug, Clone)]
pub struct RootCertParams<'a> {
    pub cert_id: Option<&'a str>,
    pub field_root_id: Option<&'a str>,
    pub locus_id: &'a str,
    pub fencing_epoch: u64,
    pub revocation_epoch: u64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
}

/// Dual-algorithm NOEMA locus identity holding zeroized Ed25519 (signing) and
/// X25519 (key agreement) secret keys.
#[derive(Clone)]
pub struct NoemaKeypair {
    ed25519_seed: Zeroizing<[u8; 32]>,
    x25519_secret: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for NoemaKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoemaKeypair")
            .field("field_root_id", &self.field_root_id())
            .field("ed25519_pk_b64", &self.ed25519_public_key_b64())
            .field("x25519_pk_b64", &self.x25519_public_key_b64())
            .field("secrets", &"[REDACTED]")
            .finish()
    }
}

impl NoemaKeypair {
    /// Generates a fresh in-memory Ed25519 + X25519 keypair using the OS CSPRNG.
    pub fn generate() -> Result<Self, CoreError> {
        let mut ed_seed = Zeroizing::new([0u8; 32]);
        let mut x_secret = Zeroizing::new([0u8; 32]);
        fill_os_random(&mut *ed_seed)?;
        fill_os_random(&mut *x_secret)?;
        Ok(Self {
            ed25519_seed: ed_seed,
            x25519_secret: x_secret,
        })
    }

    /// Constructs a deterministic [`NoemaKeypair`] from explicit 32-byte seeds.
    ///
    /// Intended for keystore hydration and deterministic test vectors; input copies
    /// are immediately zeroized after capture.
    pub fn from_seeds(mut ed25519_seed: [u8; 32], mut x25519_secret: [u8; 32]) -> Self {
        let kp = Self {
            ed25519_seed: Zeroizing::new(ed25519_seed),
            x25519_secret: Zeroizing::new(x25519_secret),
        };
        ed25519_seed.zeroize();
        x25519_secret.zeroize();
        kp
    }

    /// Returns the 32-byte Ed25519 verifying public key.
    pub fn ed25519_public_key_bytes(&self) -> [u8; 32] {
        self.ed25519_verifying_key().to_bytes()
    }

    /// Returns the Ed25519 [`VerifyingKey`].
    pub fn ed25519_verifying_key(&self) -> VerifyingKey {
        SigningKey::from_bytes(&self.ed25519_seed).verifying_key()
    }

    /// Returns the URL-safe no-pad base64 encoded Ed25519 public key.
    pub fn ed25519_public_key_b64(&self) -> String {
        b64_encode(&self.ed25519_public_key_bytes())
    }

    /// Returns the X25519 [`X25519PublicKey`].
    pub fn x25519_public_key(&self) -> X25519PublicKey {
        let static_sk = X25519StaticSecret::from(*self.x25519_secret);
        X25519PublicKey::from(&static_sk)
    }

    /// Returns the 32-byte X25519 public key.
    pub fn x25519_public_key_bytes(&self) -> [u8; 32] {
        *self.x25519_public_key().as_bytes()
    }

    /// Returns the URL-safe no-pad base64 encoded X25519 public key.
    pub fn x25519_public_key_b64(&self) -> String {
        b64_encode(&self.x25519_public_key_bytes())
    }

    /// Derives the canonical `noema-field-<16hex>` root identifier from this keypair's
    /// Ed25519 public key.
    pub fn field_root_id(&self) -> String {
        derive_field_root_id(&self.ed25519_public_key_bytes())
    }

    /// Signs `message` with this locus's Ed25519 private key.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        let sk = SigningKey::from_bytes(&self.ed25519_seed);
        sk.sign(message).to_bytes()
    }

    /// Signs `message` and returns URL-safe no-pad base64 signature bytes.
    pub fn sign_b64(&self, message: &[u8]) -> String {
        b64_encode(&self.sign(message))
    }

    /// Computes a contributory X25519 Diffie-Hellman shared secret wrapped in [`Zeroizing`].
    pub fn diffie_hellman(
        &self,
        peer_public: &X25519PublicKey,
    ) -> Result<Zeroizing<[u8; 32]>, CoreError> {
        let static_sk = X25519StaticSecret::from(*self.x25519_secret);
        let shared = static_sk.diffie_hellman(peer_public);
        let raw = Zeroizing::new(*shared.as_bytes());
        if is_all_zero(&*raw) {
            return Err(CoreError::NoemaCrypto(
                "non-contributory all-zero X25519 shared secret rejected".to_string(),
            ));
        }
        Ok(raw)
    }

    /// Issues a self-signed Root (`lineage_depth = 0`) [`LocusLineageCert`] with full
    /// sovereign capabilities and derived `noema-field-<hex>` identifier.
    pub fn issue_root_cert(
        &self,
        locus_id: &str,
        fencing_epoch: u64,
        revocation_epoch: u64,
        issued_at: &str,
        expires_at: &str,
    ) -> Result<LocusLineageCert, CoreError> {
        self.issue_root_cert_with_params(&RootCertParams {
            cert_id: None,
            field_root_id: None,
            locus_id,
            fencing_epoch,
            revocation_epoch,
            issued_at,
            expires_at,
        })
    }

    /// Issues a self-signed Root (`lineage_depth = 0`) [`LocusLineageCert`] with explicit parameters.
    pub fn issue_root_cert_with_params(
        &self,
        params: &RootCertParams<'_>,
    ) -> Result<LocusLineageCert, CoreError> {
        let locus_id = params.locus_id.trim();
        if locus_id.is_empty() {
            return Err(CoreError::NoemaLineage(
                "root certificate locus_id must not be empty".to_string(),
            ));
        }
        let issued_dt = parse_rfc3339_utc("issuedAt", params.issued_at)?;
        let expires_dt = parse_rfc3339_utc("expiresAt", params.expires_at)?;
        if expires_dt <= issued_dt {
            return Err(CoreError::NoemaLineage(
                "root certificate expiresAt must be strictly later than issuedAt".to_string(),
            ));
        }

        let field_root_id = match params.field_root_id {
            Some(explicit) if !explicit.trim().is_empty() => explicit.trim().to_string(),
            Some(_) => {
                return Err(CoreError::NoemaLineage(
                    "root certificate field_root_id must not be empty".to_string(),
                ));
            }
            None => self.field_root_id(),
        };

        let cert_id = match params.cert_id {
            Some(explicit) if !explicit.trim().is_empty() => explicit.trim().to_string(),
            _ => {
                let short = sha256_hex(
                    format!(
                        "{field_root_id}:{locus_id}:{}:{}",
                        params.fencing_epoch, params.revocation_epoch
                    )
                    .as_bytes(),
                );
                format!("cert-root-{}", short.get(..12).unwrap_or(&short))
            }
        };

        let mut cert = LocusLineageCert {
            cert_id,
            field_root_id,
            locus_id: locus_id.to_string(),
            parent_locus_id: None,
            lineage_depth: 0,
            ed25519_public_key_b64: self.ed25519_public_key_b64(),
            x25519_public_key_b64: self.x25519_public_key_b64(),
            capabilities: LocusCapabilityMask::sovereign_full(),
            fencing_epoch: params.fencing_epoch,
            revocation_epoch: params.revocation_epoch,
            issued_at: params.issued_at.to_string(),
            expires_at: params.expires_at.to_string(),
            issuer_signature_b64: String::new(),
        };
        cert.issuer_signature_b64 = self.sign_b64(cert.canonical_signing_string().as_bytes());
        Ok(cert)
    }

    pub(crate) fn ed25519_seed_b64(&self) -> Zeroizing<String> {
        Zeroizing::new(b64_encode(&*self.ed25519_seed))
    }

    pub(crate) fn x25519_secret_b64(&self) -> Zeroizing<String> {
        Zeroizing::new(b64_encode(&*self.x25519_secret))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RootIdentityFile {
    version: u32,
    field_root_id: String,
    prime_locus_id: String,
    ed25519_seed_b64: String,
    x25519_secret_b64: String,
    root_cert: LocusLineageCert,
    created_at: String,
}

impl Drop for RootIdentityFile {
    fn drop(&mut self) {
        self.ed25519_seed_b64.zeroize();
        self.x25519_secret_b64.zeroize();
    }
}

/// Out-of-repo atomic `0600` Field Root keystore (`<profile>/noema/root-identity.json`)
/// with optional diskless in-memory mode for tests and ephemeral sandboxes.
#[derive(Clone)]
pub struct FieldRootKeystore {
    path: Option<PathBuf>,
    field_root_id: String,
    prime_locus_id: String,
    keypair: NoemaKeypair,
    root_cert: LocusLineageCert,
    created_at: String,
}

impl fmt::Debug for FieldRootKeystore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldRootKeystore")
            .field("path", &self.path)
            .field("field_root_id", &self.field_root_id)
            .field("prime_locus_id", &self.prime_locus_id)
            .field("keypair", &self.keypair)
            .field("root_cert_id", &self.root_cert.cert_id)
            .finish()
    }
}

impl FieldRootKeystore {
    /// Opens an existing `<profile_dir>/noema/root-identity.json` (enforcing `0600`
    /// permissions and out-of-repo isolation) or atomically generates and persists a
    /// new Field Root Ed25519 + X25519 identity.
    pub fn open_or_create(profile_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let profile_root = profile_dir.as_ref();
        profile::ensure_outside_repo(profile_root, None)?;

        let noema_dir = profile_root.join("noema");
        ensure_private_dir(&noema_dir)?;
        let identity_path = noema_dir.join(NOEMA_ROOT_IDENTITY_FILENAME);

        if identity_path.exists() {
            return Self::load_existing(&identity_path);
        }

        let keypair = NoemaKeypair::generate()?;
        let now = Utc::now();
        let issued_at = now.to_rfc3339();
        let expires_at = (now + Duration::days(DEFAULT_ROOT_CERT_VALIDITY_DAYS)).to_rfc3339();
        let root_cert =
            keypair.issue_root_cert(DEFAULT_PRIME_LOCUS_ID, 1, 1, &issued_at, &expires_at)?;
        let store = Self {
            path: Some(identity_path),
            field_root_id: keypair.field_root_id(),
            prime_locus_id: DEFAULT_PRIME_LOCUS_ID.to_string(),
            keypair,
            root_cert,
            created_at: issued_at,
        };
        store.persist()?;
        Ok(store)
    }

    /// Creates a diskless in-memory [`FieldRootKeystore`] for unit tests and ephemeral nodes.
    pub fn in_memory() -> Result<Self, CoreError> {
        let keypair = NoemaKeypair::generate()?;
        Self::from_keypair_in_memory(keypair, DEFAULT_PRIME_LOCUS_ID)
    }

    /// Wraps an explicit [`NoemaKeypair`] into a diskless in-memory [`FieldRootKeystore`].
    pub fn from_keypair_in_memory(
        keypair: NoemaKeypair,
        prime_locus_id: impl Into<String>,
    ) -> Result<Self, CoreError> {
        let prime_id = prime_locus_id.into();
        let now = Utc::now();
        let issued_at = now.to_rfc3339();
        let expires_at = (now + Duration::days(DEFAULT_ROOT_CERT_VALIDITY_DAYS)).to_rfc3339();
        let root_cert = keypair.issue_root_cert(&prime_id, 1, 1, &issued_at, &expires_at)?;
        Ok(Self {
            path: None,
            field_root_id: keypair.field_root_id(),
            prime_locus_id: prime_id,
            keypair,
            root_cert,
            created_at: issued_at,
        })
    }

    /// Backing file path on disk, or `None` when operating in diskless in-memory mode.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Canonical `noema-field-<16hex>` root identifier.
    pub fn field_root_id(&self) -> &str {
        &self.field_root_id
    }

    /// Prime locus identifier bound to this root keystore.
    pub fn prime_locus_id(&self) -> &str {
        &self.prime_locus_id
    }

    /// Reference to the Field Root Ed25519 + X25519 keypair.
    pub fn keypair(&self) -> &NoemaKeypair {
        &self.keypair
    }

    /// Self-signed `lineage_depth = 0` Root certificate.
    pub fn root_cert(&self) -> &LocusLineageCert {
        &self.root_cert
    }

    /// 32-byte Root Ed25519 verifying key used as the offline trust anchor.
    pub fn root_ed25519_public_key(&self) -> [u8; 32] {
        self.keypair.ed25519_public_key_bytes()
    }

    /// RFC 3339 creation timestamp of this root identity.
    pub fn created_at(&self) -> &str {
        &self.created_at
    }

    /// Re-issues the self-signed Root certificate with updated fencing/revocation epochs
    /// and atomically persists (`0600`) when backed by disk.
    pub fn rotate_root_cert(
        &mut self,
        fencing_epoch: u64,
        revocation_epoch: u64,
        validity_days: i64,
    ) -> Result<LocusLineageCert, CoreError> {
        if validity_days <= 0 {
            return Err(CoreError::NoemaLineage(
                "root certificate validity_days must be positive".to_string(),
            ));
        }
        if revocation_epoch < self.root_cert.revocation_epoch {
            return Err(CoreError::NoemaLineage(format!(
                "root revocation_epoch {revocation_epoch} cannot regress below {}",
                self.root_cert.revocation_epoch
            )));
        }
        let now = Utc::now();
        let issued_at = now.to_rfc3339();
        let expires_at = (now + Duration::days(validity_days)).to_rfc3339();
        let next_cert = self.keypair.issue_root_cert(
            &self.prime_locus_id,
            fencing_epoch,
            revocation_epoch,
            &issued_at,
            &expires_at,
        )?;
        self.root_cert = next_cert.clone();
        self.persist()?;
        Ok(next_cert)
    }

    fn load_existing(path: &Path) -> Result<Self, CoreError> {
        verify_private_file_mode(path)?;
        let raw = Zeroizing::new(fs::read_to_string(path)?);
        let parsed: RootIdentityFile = serde_json::from_str(&raw)?;
        if parsed.version != ROOT_IDENTITY_FILE_VERSION {
            return Err(CoreError::NoemaCrypto(format!(
                "unsupported root-identity.json version {}",
                parsed.version
            )));
        }

        let ed_seed: [u8; 32] = b64_decode_fixed("ed25519SeedB64", &parsed.ed25519_seed_b64)?;
        let x_secret: [u8; 32] = b64_decode_fixed("x25519SecretB64", &parsed.x25519_secret_b64)?;
        let keypair = NoemaKeypair::from_seeds(ed_seed, x_secret);

        let derived_field_id = keypair.field_root_id();
        if parsed.field_root_id != derived_field_id {
            return Err(CoreError::NoemaCrypto(format!(
                "root-identity.json fieldRootId '{}' does not match Ed25519 public key digest '{derived_field_id}'",
                parsed.field_root_id
            )));
        }
        if parsed.root_cert.lineage_depth != 0 || parsed.root_cert.parent_locus_id.is_some() {
            return Err(CoreError::NoemaLineage(
                "persisted rootCert must have lineageDepth == 0 and no parentLocusId".to_string(),
            ));
        }
        if parsed.root_cert.field_root_id != derived_field_id
            || parsed.root_cert.ed25519_public_key_b64 != keypair.ed25519_public_key_b64()
            || parsed.root_cert.x25519_public_key_b64 != keypair.x25519_public_key_b64()
        {
            return Err(CoreError::NoemaLineage(
                "persisted rootCert keys or fieldRootId mismatch loaded root keypair".to_string(),
            ));
        }
        verify_ed25519_sig(
            &keypair.ed25519_public_key_bytes(),
            parsed.root_cert.canonical_signing_string().as_bytes(),
            &parsed.root_cert.issuer_signature_b64,
            "persisted rootCert",
        )?;

        Ok(Self {
            path: Some(path.to_path_buf()),
            field_root_id: derived_field_id,
            prime_locus_id: parsed.prime_locus_id.clone(),
            keypair,
            root_cert: parsed.root_cert.clone(),
            created_at: parsed.created_at.clone(),
        })
    }

    fn persist(&self) -> Result<(), CoreError> {
        let Some(ref path) = self.path else {
            return Ok(());
        };
        let ed_b64 = self.keypair.ed25519_seed_b64();
        let x_b64 = self.keypair.x25519_secret_b64();
        let doc = RootIdentityFile {
            version: ROOT_IDENTITY_FILE_VERSION,
            field_root_id: self.field_root_id.clone(),
            prime_locus_id: self.prime_locus_id.clone(),
            ed25519_seed_b64: (*ed_b64).clone(),
            x25519_secret_b64: (*x_b64).clone(),
            root_cert: self.root_cert.clone(),
            created_at: self.created_at.clone(),
        };
        let encoded = Zeroizing::new(serde_json::to_string_pretty(&doc)?);
        write_private_file(path, &encoded)
    }
}
