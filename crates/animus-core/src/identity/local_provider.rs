//! Lightweight zero-dependency [`LocalBearerIdentityProvider`] using constant-time SHA-256
//! digest comparison and instant in-memory revocation.

use std::sync::atomic::{AtomicBool, Ordering};

use animus_protocol::security::constant_time_eq;
use async_trait::async_trait;
use sha2::{Digest, Sha256};

use crate::error::CoreError;
use crate::identity::spi::{IdentityProvider, VerifiedPrincipal};

/// Zero-dependency local bearer [`IdentityProvider`] (constant-time digest verification).
#[derive(Debug)]
pub struct LocalBearerIdentityProvider {
    provider_id: String,
    expected_digest: [u8; 32],
    subject: String,
    scopes: Vec<String>,
    roles: Vec<String>,
    revoked: AtomicBool,
}

impl LocalBearerIdentityProvider {
    /// Builds a [`LocalBearerIdentityProvider`] storing only the SHA-256 digest of `token`.
    pub fn new(
        provider_id: impl Into<String>,
        raw_token: &str,
        subject: impl Into<String>,
        scopes: Vec<String>,
        roles: Vec<String>,
    ) -> Result<Self, CoreError> {
        if raw_token.trim().is_empty() {
            return Err(CoreError::Unauthorized(
                "local bearer token must be non-empty".to_string(),
            ));
        }
        let digest: [u8; 32] = Sha256::digest(raw_token.as_bytes()).into();
        Ok(Self {
            provider_id: provider_id.into(),
            expected_digest: digest,
            subject: subject.into(),
            scopes,
            roles,
            revoked: AtomicBool::new(false),
        })
    }

    /// Immediately revokes this local bearer token (subsequent verifications fail closed `401`).
    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl IdentityProvider for LocalBearerIdentityProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    async fn health(&self) -> Result<bool, CoreError> {
        Ok(!self.revoked.load(Ordering::SeqCst))
    }

    async fn verify_bearer(
        &self,
        token: &str,
        _expected_audience: &str,
    ) -> Result<VerifiedPrincipal, CoreError> {
        if self.revoked.load(Ordering::SeqCst) {
            return Err(CoreError::Unauthorized(
                "local bearer token has been revoked".to_string(),
            ));
        }
        let cleaned = token.strip_prefix("Bearer ").unwrap_or(token).trim();
        if cleaned.is_empty() {
            return Err(CoreError::Unauthorized("missing bearer token".to_string()));
        }
        let candidate_digest: [u8; 32] = Sha256::digest(cleaned.as_bytes()).into();
        if !constant_time_eq(&candidate_digest, &self.expected_digest) {
            return Err(CoreError::Unauthorized(
                "invalid local bearer token".to_string(),
            ));
        }
        Ok(VerifiedPrincipal {
            subject: self.subject.clone(),
            issuer: "local://animus".to_string(),
            provider_id: self.provider_id.clone(),
            email: None,
            scopes: self.scopes.clone(),
            roles: self.roles.clone(),
            memory_spaces: Vec::new(),
            memory_perms: Vec::new(),
            cardo_roles: Vec::new(),
            expires_at: None,
        })
    }
}
