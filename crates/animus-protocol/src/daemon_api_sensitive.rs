//! Sensitive approval decision request with redacted `Debug`.

use crate::a2a::HubApprovalAttestation;
use serde::{Deserialize, Serialize};

/// Request body for `POST /api/v1/approvals/{id}/decide`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecideRequest {
    /// `"approve"` | `"reject"`
    pub decision: String,
    #[serde(alias = "diff_sha256")]
    pub diff_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<HubApprovalAttestation>,
}

impl std::fmt::Debug for ApprovalDecideRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalDecideRequest")
            .field("decision", &self.decision)
            .field("diff_sha256", &self.diff_sha256)
            .field("nonce", &self.nonce.as_ref().map(|_| "[REDACTED]"))
            .field("approver", &self.approver)
            .field("reason", &self.reason)
            .field(
                "attestation",
                &self.attestation.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_approval_nonce() {
        let dyn_nonce = ["nonce", "secret", "4242"].join("_");
        let req = ApprovalDecideRequest {
            decision: "approve".to_string(),
            diff_sha256: "abc".to_string(),
            nonce: Some(dyn_nonce.clone()),
            approver: Some("owner".to_string()),
            reason: None,
            attestation: None,
        };
        let dbg = format!("{req:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&dyn_nonce));
    }
}
