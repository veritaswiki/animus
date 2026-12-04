//! Guarded / Closed approval challenge state machine, bounded FIFO anti-replay nonce set,
//! fail-closed Hub Ed25519 attestation verification, and [`animus_core::evolution::EvolutionEngine`]
//! proposal synchronization.

use std::collections::{HashSet, VecDeque};

use animus_core::evolution::{ProposalRecord, ProposalStatus};
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{ApprovalChallenge, ApprovalLane, HubApprovalAttestation};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::crypto::{decode_verifying_key_b64url, random_b64url, verify_hub_approval_attestation};
use crate::error::DaemonError;

use super::{DaemonState, MAX_IN_MEMORY_APPROVALS};

/// Bounded FIFO anti-replay nonce store preventing unbounded memory growth in long-lived daemons.
#[derive(Debug)]
pub struct BoundedNonceSet {
    set: HashSet<String>,
    order: VecDeque<String>,
    max_entries: usize,
}

impl BoundedNonceSet {
    pub fn new(max_entries: usize) -> Self {
        Self {
            set: HashSet::new(),
            order: VecDeque::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn contains(&self, nonce: &str) -> bool {
        self.set.contains(nonce)
    }

    pub fn insert(&mut self, nonce: String) -> bool {
        if !self.set.insert(nonce.clone()) {
            return false;
        }
        self.order.push_back(nonce);
        while self.order.len() > self.max_entries {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
        true
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }
}

/// Approval decision lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
}

/// Stored Guarded / Closed approval record with `diffSha256` & one-time `nonce`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub challenge: ApprovalChallenge,
    pub status: ApprovalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Structured decision input for [`DaemonState::decide_approval`].
pub struct ApprovalDecisionInput<'a> {
    pub decision: &'a str,
    pub diff_sha256: &'a str,
    pub nonce: Option<&'a str>,
    pub approver: Option<String>,
    pub reason: Option<String>,
    pub attestation: Option<&'a HubApprovalAttestation>,
    /// When `true` (remote relay/A2A mode), an Ed25519-verified [`HubApprovalAttestation`] is mandatory.
    pub require_attestation: bool,
}

impl DaemonState {
    /// Registers a new Guarded / Closed approval challenge bound to `diff_sha256` & random `nonce`.
    pub async fn create_approval(
        &self,
        task_id: String,
        lane: ApprovalLane,
        action: String,
        summary: String,
        diff_content: &str,
        ttl_secs: i64,
    ) -> Result<ApprovalRecord, DaemonError> {
        let approval_id = format!("apr-{}", uuid::Uuid::new_v4().simple());
        let diff_sha256 = sha256_hex(diff_content.as_bytes());
        let nonce = random_b64url(32)?;
        let preview = if diff_content.len() > 2048 {
            Some(format!("{}...", truncate_utf8_bytes(diff_content, 2048)))
        } else {
            Some(diff_content.to_string())
        };
        let challenge = ApprovalChallenge {
            approval_id: approval_id.clone(),
            task_id,
            lane,
            channel: self.spec.channel,
            action,
            summary,
            diff_sha256,
            diff_preview: preview,
            expires_at: Utc::now() + Duration::seconds(ttl_secs.clamp(30, 3600)),
            nonce,
        };
        let record = ApprovalRecord {
            challenge,
            status: ApprovalStatus::Pending,
            decided_by: None,
            decided_at: None,
            reason: None,
        };
        {
            let mut approvals = self.approvals.write().await;
            approvals.insert(approval_id.clone(), record.clone());
            while approvals.len() > MAX_IN_MEMORY_APPROVALS {
                let evict_key = approvals
                    .iter()
                    .filter(|(k, _)| k.as_str() != approval_id.as_str())
                    .min_by_key(|(_, a)| {
                        let is_pending = a.status == ApprovalStatus::Pending;
                        let ts = a.decided_at.unwrap_or(a.challenge.expires_at);
                        (is_pending, ts)
                    })
                    .map(|(k, _)| k.clone());
                match evict_key {
                    Some(key) => {
                        approvals.remove(&key);
                    }
                    None => break,
                }
            }
        }
        Ok(record)
    }

    /// Validates and records an approval decision, enforcing `diffSha256`, expiry, fail-closed
    /// Hub Ed25519 attestation verification, and verify-before-consume nonce anti-replay.
    pub async fn decide_approval(
        &self,
        approval_id: &str,
        input: ApprovalDecisionInput<'_>,
    ) -> Result<ApprovalRecord, DaemonError> {
        let ApprovalDecisionInput {
            decision,
            diff_sha256: provided_diff_sha256,
            nonce: provided_nonce,
            approver,
            reason,
            attestation,
            require_attestation,
        } = input;
        let normalized_decision = match decision.trim().to_ascii_lowercase().as_str() {
            "approve" | "approved" => "approve",
            "reject" | "rejected" => "reject",
            other => {
                return Err(DaemonError::BadRequest(format!(
                    "invalid approval decision '{other}'; expected 'approve' or 'reject'"
                )));
            }
        };

        let mut approvals = self.approvals.write().await;
        let record = approvals
            .get_mut(approval_id)
            .ok_or_else(|| DaemonError::NotFound(format!("approval '{approval_id}' not found")))?;

        if record.status != ApprovalStatus::Pending {
            return Err(DaemonError::Conflict(format!(
                "approval '{approval_id}' is already {:?}",
                record.status
            )));
        }

        if Utc::now() > record.challenge.expires_at {
            record.status = ApprovalStatus::Expired;
            return Err(DaemonError::Gone(format!(
                "approval '{approval_id}' expired at {}",
                record.challenge.expires_at
            )));
        }

        if !record
            .challenge
            .diff_sha256
            .eq_ignore_ascii_case(provided_diff_sha256.trim())
        {
            return Err(DaemonError::Conflict(format!(
                "diffSha256 mismatch for approval '{approval_id}': expected {}, got {}",
                record.challenge.diff_sha256, provided_diff_sha256
            )));
        }

        if let Some(nonce) = provided_nonce {
            if nonce != record.challenge.nonce {
                return Err(DaemonError::Conflict(format!(
                    "nonce mismatch for approval '{approval_id}'"
                )));
            }
        }

        // Read-only anti-replay check BEFORE cryptographic verification so a forged request
        // can NEVER burn a valid one-time nonce.
        if self
            .consumed_nonces
            .read()
            .await
            .contains(&record.challenge.nonce)
        {
            return Err(DaemonError::Conflict(format!(
                "approval nonce already consumed for '{approval_id}'"
            )));
        }

        if require_attestation && attestation.is_none() {
            return Err(DaemonError::SecurityViolation(
                "remote approval decision requires a signed Hub approval attestation".to_string(),
            ));
        }

        // If a Hub cryptographic attestation is attached, verify fields, alg, expiry, and Ed25519
        // signature fail-closed BEFORE mutating consumed_nonces or approval status.
        if let Some(att) = attestation {
            let att_decision_norm = match att.payload.decision.trim().to_ascii_lowercase().as_str()
            {
                "approve" | "approved" => "approve",
                "reject" | "rejected" => "reject",
                _ => "",
            };
            if att.alg != "EdDSA"
                || att.payload.approval_id != approval_id
                || att.payload.task_id != record.challenge.task_id
                || !att
                    .payload
                    .diff_sha256
                    .eq_ignore_ascii_case(&record.challenge.diff_sha256)
                || att.payload.nonce != record.challenge.nonce
                || att_decision_norm != normalized_decision
            {
                return Err(DaemonError::SecurityViolation(
                    "Hub approval attestation fields or alg do not match challenge".to_string(),
                ));
            }
            let pinned_hub_key = self
                .relay_status
                .read()
                .await
                .hub_pub_key_b64
                .clone()
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| {
                    DaemonError::SecurityViolation(
                        "cannot verify Hub approval attestation: no pinned hub public key configured (fail-closed)"
                            .to_string(),
                    )
                })?;
            let vk = decode_verifying_key_b64url(&pinned_hub_key)?;
            if !verify_hub_approval_attestation(att, &vk)? {
                return Err(DaemonError::SecurityViolation(
                    "Hub approval attestation signature verification failed".to_string(),
                ));
            }
        }

        // Synchronize with any matching pending proposal persisted in CoreRuntime's EvolutionEngine
        // BEFORE consuming the nonce so causal attribution / Closed-lane rejections fail cleanly.
        let resolved_approver = approver.unwrap_or_else(|| "local-operator".to_string());
        if let Some(matched_proposal) = self.find_matching_pending_proposal(&record.challenge) {
            let prop_id = matched_proposal.proposal.proposal_id;
            if normalized_decision == "approve" {
                self.evolution.approve_proposal(
                    &prop_id,
                    Some(&record.challenge.diff_sha256),
                    resolved_approver.clone(),
                    reason.clone(),
                )?;
            } else {
                self.evolution.reject_proposal(
                    &prop_id,
                    resolved_approver.clone(),
                    reason
                        .clone()
                        .unwrap_or_else(|| "rejected via daemon approval".to_string()),
                )?;
            }
            tracing::info!(
                approval_id = %approval_id,
                proposal_id = %prop_id,
                decision = %normalized_decision,
                "synchronized approval decision with EvolutionEngine"
            );
        }

        // All integrity, cryptographic, and evolution governance checks passed — consume the
        // one-time nonce atomically.
        {
            let mut nonces = self.consumed_nonces.write().await;
            if !nonces.insert(record.challenge.nonce.clone()) {
                return Err(DaemonError::Conflict(format!(
                    "approval nonce already consumed for '{approval_id}'"
                )));
            }
        }

        record.status = if normalized_decision == "approve" {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        record.decided_by = Some(resolved_approver);
        record.decided_at = Some(Utc::now());
        record.reason = reason;
        let final_record = record.clone();
        let final_status = final_record.status;
        drop(approvals);

        // Wake any async HITL callers (e.g. `session/request_permission` handlers) awaiting this approval.
        let waiters = self.approval_waiters.write().await.remove(approval_id);
        if let Some(txs) = waiters {
            for tx in txs {
                let _ = tx.send(final_status);
            }
        }
        Ok(final_record)
    }

    /// Suspends asynchronously until `approval_id` reaches a terminal [`ApprovalStatus`] via
    /// `/api/v1/approvals/{id}/decide`, or returns [`ApprovalStatus::Expired`] on timeout.
    pub async fn wait_for_approval(
        &self,
        approval_id: &str,
        timeout: std::time::Duration,
    ) -> ApprovalStatus {
        let rx = {
            // Lock approvals read + waiters write in consistent order to prevent missed wakeups.
            let approvals = self.approvals.read().await;
            match approvals.get(approval_id) {
                Some(rec) if rec.status != ApprovalStatus::Pending => return rec.status,
                None => return ApprovalStatus::Rejected,
                Some(_) => {}
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.approval_waiters
                .write()
                .await
                .entry(approval_id.to_string())
                .or_default()
                .push(tx);
            rx
        };

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(status)) => status,
            Ok(Err(_)) => ApprovalStatus::Rejected,
            Err(_) => {
                // Fail-closed expiration on timeout.
                let mut approvals = self.approvals.write().await;
                if let Some(rec) = approvals.get_mut(approval_id) {
                    if rec.status == ApprovalStatus::Pending {
                        rec.status = ApprovalStatus::Expired;
                    }
                }
                drop(approvals);
                self.approval_waiters.write().await.remove(approval_id);
                ApprovalStatus::Expired
            }
        }
    }

    fn find_matching_pending_proposal(
        &self,
        challenge: &ApprovalChallenge,
    ) -> Option<ProposalRecord> {
        if let Ok(prop) = self.evolution.get_proposal(&challenge.task_id) {
            if prop.status == ProposalStatus::Pending {
                return Some(prop);
            }
        }
        if challenge.action.starts_with("evolution.") {
            if let Ok(pending) = self.evolution.list_proposals(Some(ProposalStatus::Pending)) {
                return pending
                    .into_iter()
                    .find(|p| p.diff_sha256.eq_ignore_ascii_case(&challenge.diff_sha256));
            }
        }
        None
    }
}
