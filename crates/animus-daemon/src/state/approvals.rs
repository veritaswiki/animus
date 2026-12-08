use std::collections::{HashSet, VecDeque};

use animus_core::evolution::{ProposalRecord, ProposalStatus};
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{ApprovalChallenge, ApprovalLane, HubApprovalAttestation};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::crypto::{decode_verifying_key_b64url, random_b64url, verify_hub_approval_attestation};
use crate::error::DaemonError;

use super::{DaemonState, MAX_IN_MEMORY_APPROVALS};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
}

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

pub struct ApprovalDecisionInput<'a> {
    pub decision: &'a str,
    pub diff_sha256: &'a str,
    pub nonce: Option<&'a str>,
    pub approver: Option<String>,
    pub reason: Option<String>,
    pub attestation: Option<&'a HubApprovalAttestation>,
    pub require_attestation: bool,
}

impl DaemonState {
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
        let mut evicted_keys = Vec::new();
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
                        evicted_keys.push(key);
                    }
                    None => break,
                }
            }
        }
        if !evicted_keys.is_empty() {
            let mut waiters_to_wake = Vec::new();
            {
                let mut waiters = self.approval_waiters.write().await;
                for key in evicted_keys {
                    if let Some(txs) = waiters.remove(&key) {
                        waiters_to_wake.extend(txs);
                    }
                }
            }
            for tx in waiters_to_wake {
                let _ = tx.send(ApprovalStatus::Expired);
            }
        }
        Ok(record)
    }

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
            let expired_at = record.challenge.expires_at;
            drop(approvals);
            let waiters = self.approval_waiters.write().await.remove(approval_id);
            if let Some(txs) = waiters {
                for tx in txs {
                    let _ = tx.send(ApprovalStatus::Expired);
                }
            }
            return Err(DaemonError::Gone(format!(
                "approval '{approval_id}' expired at {expired_at}"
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
            self.verify_approval_attestation_key(att, approver.as_deref())
                .await?;
        }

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

        let waiters = self.approval_waiters.write().await.remove(approval_id);
        if let Some(txs) = waiters {
            for tx in txs {
                let _ = tx.send(final_status);
            }
        }
        Ok(final_record)
    }

    pub async fn wait_for_approval(
        &self,
        approval_id: &str,
        timeout: std::time::Duration,
    ) -> ApprovalStatus {
        let rx = {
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
                let authoritative_status = {
                    let mut approvals = self.approvals.write().await;
                    if let Some(rec) = approvals.get_mut(approval_id) {
                        if rec.status == ApprovalStatus::Pending {
                            rec.status = ApprovalStatus::Expired;
                        }
                        rec.status
                    } else {
                        ApprovalStatus::Expired
                    }
                };
                let waiters = self.approval_waiters.write().await.remove(approval_id);
                if let Some(txs) = waiters {
                    for tx in txs {
                        let _ = tx.send(authoritative_status);
                    }
                }
                authoritative_status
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

const MAX_PEERS_CONFIG_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone)]
struct StaticPeerRecord {
    id: String,
    key_id: Option<String>,
    public_key_b64: String,
    capabilities: Vec<String>,
    enabled: bool,
}

impl Default for StaticPeerRecord {
    fn default() -> Self {
        Self {
            id: String::new(),
            key_id: None,
            public_key_b64: String::new(),
            capabilities: Vec::new(),
            enabled: true,
        }
    }
}

impl StaticPeerRecord {
    fn can_approve(&self) -> bool {
        self.enabled
            && !self.public_key_b64.trim().is_empty()
            && self
                .capabilities
                .iter()
                .any(|c| c.trim().eq_ignore_ascii_case("approve"))
    }

    fn matches_issuer(&self, att: &HubApprovalAttestation, approver_hint: Option<&str>) -> bool {
        if !self.can_approve() {
            return false;
        }
        let att_kid = att.key_id.trim();
        let att_sub = att.payload.approver_sub.trim();
        let peer_id = self.id.trim();

        if let Some(expected_kid) = self
            .key_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return att_kid == expected_kid;
        }
        if peer_id.is_empty() {
            return false;
        }
        att_kid == peer_id
            || att_sub == peer_id
            || att_sub.strip_prefix("peer:") == Some(peer_id)
            || att_sub.strip_prefix("harness:") == Some(peer_id)
            || approver_hint.map(str::trim) == Some(peer_id)
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_double {
            escaped = true;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '#' && !in_double && !in_single {
            return line.get(..idx).unwrap_or("");
        }
    }
    line
}

fn parse_toml_string_literal(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner.replace("\\\"", "\"").replace("\\\\", "\\");
    }
    if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        return inner.to_string();
    }
    trimmed.to_string()
}

fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let inner = raw
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw);
    inner
        .split(',')
        .map(parse_toml_string_literal)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_static_peers_toml(raw: &str) -> Vec<StaticPeerRecord> {
    let mut peers = Vec::new();
    let mut current: Option<StaticPeerRecord> = None;
    let mut pending_caps: Option<String> = None;

    for raw_line in raw.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(mut acc) = pending_caps.take() {
            acc.push(' ');
            acc.push_str(line);
            if line.contains(']') {
                if let Some(ref mut entry) = current {
                    entry.capabilities = parse_toml_string_array(&acc);
                }
            } else {
                pending_caps = Some(acc);
            }
            continue;
        }
        if line == "[[peers]]" {
            if let Some(prev) = current.take() {
                peers.push(prev);
            }
            current = Some(StaticPeerRecord::default());
            continue;
        }
        if line.starts_with('[') {
            if let Some(prev) = current.take() {
                peers.push(prev);
            }
            continue;
        }
        let Some(ref mut entry) = current else {
            continue;
        };
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        match key {
            "id" | "peer_id" | "harness_id" => entry.id = parse_toml_string_literal(val),
            "key_id" | "keyId" => {
                let parsed = parse_toml_string_literal(val);
                if !parsed.is_empty() {
                    entry.key_id = Some(parsed);
                }
            }
            "public_key_b64"
            | "pub_key_b64"
            | "pubkey_b64"
            | "ed25519_pub_key_b64"
            | "public_key" => {
                entry.public_key_b64 = parse_toml_string_literal(val);
            }
            "enabled" => {
                entry.enabled = val.eq_ignore_ascii_case("true");
            }
            "capabilities" => {
                if val.starts_with('[') && !val.ends_with(']') {
                    pending_caps = Some(val.to_string());
                } else {
                    entry.capabilities = parse_toml_string_array(val);
                }
            }
            _ => {}
        }
    }
    if let Some(prev) = current {
        peers.push(prev);
    }
    peers
}

impl DaemonState {
    async fn load_static_peers(&self) -> Vec<StaticPeerRecord> {
        let path = &self.spec.config_file;
        let Ok(meta) = tokio::fs::symlink_metadata(path).await else {
            return Vec::new();
        };
        if meta.file_type().is_symlink()
            || !meta.file_type().is_file()
            || meta.len() > MAX_PEERS_CONFIG_BYTES
        {
            return Vec::new();
        }
        match tokio::fs::read_to_string(path).await {
            Ok(raw) => parse_static_peers_toml(&raw),
            Err(_) => Vec::new(),
        }
    }

    pub async fn has_approval_peers(&self) -> bool {
        self.load_static_peers()
            .await
            .iter()
            .any(StaticPeerRecord::can_approve)
    }

    async fn verify_approval_attestation_key(
        &self,
        att: &HubApprovalAttestation,
        approver_hint: Option<&str>,
    ) -> Result<(), DaemonError> {
        let pinned_hub_key = self
            .relay_status
            .read()
            .await
            .hub_pub_key_b64
            .clone()
            .filter(|k| !k.trim().is_empty());

        let mut verified = false;
        let mut had_trusted_key = false;

        if let Some(hub_key) = pinned_hub_key {
            had_trusted_key = true;
            let vk = decode_verifying_key_b64url(&hub_key)?;
            if verify_hub_approval_attestation(att, &vk)? {
                verified = true;
            }
        }

        if !verified {
            let peers = self.load_static_peers().await;
            let approvable_peers: Vec<&StaticPeerRecord> =
                peers.iter().filter(|p| p.can_approve()).collect();
            if !approvable_peers.is_empty() {
                had_trusted_key = true;
            }
            for peer in approvable_peers {
                if !peer.matches_issuer(att, approver_hint) {
                    continue;
                }
                let vk = decode_verifying_key_b64url(&peer.public_key_b64)?;
                if verify_hub_approval_attestation(att, &vk)? {
                    verified = true;
                    break;
                }
            }
        }

        if !had_trusted_key {
            return Err(DaemonError::SecurityViolation(
                "cannot verify approval attestation: no pinned hub or authorized peer public key configured (fail-closed)"
                    .to_string(),
            ));
        }
        if !verified {
            return Err(DaemonError::SecurityViolation(
                "approval attestation signature or issuer verification failed".to_string(),
            ));
        }
        Ok(())
    }
}
