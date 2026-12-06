use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::harness::ApprovalLane;
use crate::security::{canonicalize_json_jcs, ANIMUS_APPROVAL_ATTESTATION_DOMAIN};

use super::{A2aStructuredError, AgentCard, StreamResponse};

/// Guarded HITL approval challenge carried inside `TASK_STATE_INPUT_REQUIRED`
/// (`https://animus.wiki/extensions/guarded-approval/v1`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalChallenge {
    pub approval_id: String,
    pub task_id: String,
    pub lane: ApprovalLane,
    pub channel: Channel,
    pub action: String,
    pub summary: String,
    pub diff_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_preview: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub nonce: String,
}

/// Signed inner payload of a [`HubApprovalAttestation`].
///
/// `issued_at` and `expires_at` preserve exact RFC 3339 strings (e.g. JS `Date.toISOString()`
/// `.000Z` precision) so RFC 8785 JCS canonicalization is byte-for-byte identical across
/// Rust, Go, and TypeScript.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl HubApprovalAttestationPayload {
    /// Serializes this payload using RFC 8785 JCS (`camelCase` keys sorted by UTF-16 order).
    pub fn canonical_jcs(&self) -> String {
        let obj = serde_json::json!({
            "approvalId": self.approval_id,
            "taskId": self.task_id,
            "diffSha256": self.diff_sha256,
            "decision": self.decision,
            "approverSub": self.approver_sub,
            "nonce": self.nonce,
            "issuedAt": self.issued_at,
            "expiresAt": self.expires_at,
        });
        canonicalize_json_jcs(&obj)
    }

    /// Produces the domain-separated UTF-8 transcript covered by Ed25519 signature:
    /// `animus-approval-attestation-v1\n<JCS(payload)>`
    pub fn canonical_signing_string(&self) -> String {
        format!(
            "{ANIMUS_APPROVAL_ATTESTATION_DOMAIN}{}",
            self.canonical_jcs()
        )
    }
}

/// Cryptographically attested human approval envelope issued by the Hub (Ed25519 `alg: "EdDSA"`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubApprovalAttestation {
    pub payload: HubApprovalAttestationPayload,
    pub key_id: String,
    pub alg: String,
    pub signature: String,
}

impl HubApprovalAttestation {
    /// Returns the RFC 8785 JCS canonical JSON string of `self.payload`.
    pub fn canonical_jcs_payload(&self) -> String {
        self.payload.canonical_jcs()
    }

    /// Produces the domain-separated UTF-8 transcript string covered by `signature`.
    pub fn canonical_signing_string(&self) -> String {
        self.payload.canonical_signing_string()
    }

    /// Produces the domain-separated JCS canonical bytes covered by `signature`:
    /// `animus-approval-attestation-v1\n<JCS(payload)>`
    pub fn canonical_signing_bytes(&self) -> Vec<u8> {
        self.canonical_signing_string().into_bytes()
    }
}

/// Caller context forwarded inside [`RelayFrame::A2aRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayCaller {
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_iat: Option<i64>,
}

/// Runtime health snapshot piggybacked on [`RelayFrame::CardUpdate`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessHealth {
    pub acp_pool_ready: bool,
    pub active_tasks: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_rate: Option<f64>,
    pub daemon_version: String,
}

/// Top-level versioned wire envelope for outbound `animus-daemon` ↔ `app.animus.wiki` WebSocket
/// frames (`https://animus.wiki/bindings/relay-ws/v1`, `wss://app.animus.wiki/relay/v1/connect`).
///
/// Note: WebSocket hibernation keepalives use raw text `"ping"` / `"pong"` outside this JSON envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelayEnvelope {
    pub v: u8,
    #[serde(flatten)]
    pub frame: RelayFrame,
}

impl RelayEnvelope {
    /// Current relay wire protocol version (`v = 1`).
    pub const VERSION: u8 = 1;

    /// Wraps a [`RelayFrame`] with protocol version `1`.
    pub fn v1(frame: RelayFrame) -> Self {
        Self {
            v: Self::VERSION,
            frame,
        }
    }
}

/// Outbound WebSocket tunnel frames for NAT-private `animus-daemon` ↔ `app.animus.wiki` Relay Hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RelayFrame {
    /// Hub → Harness initial Ed25519 challenge (must complete within 10s).
    #[serde(rename = "auth.challenge", rename_all = "camelCase")]
    AuthChallenge {
        nonce: String,
        ts: i64,
        hub_origin: String,
    },
    /// Harness → Hub Ed25519 signature & JWS-signed A2A v1.0 AgentCard.
    #[serde(rename = "auth.verify", rename_all = "camelCase")]
    AuthVerify {
        harness_id: String,
        channel: Channel,
        key_id: String,
        ts: i64,
        sig: String,
        agent_card: Box<AgentCard>,
    },
    /// Hub → Harness authentication confirmation with epoch fencing & Hub verify key.
    #[serde(rename = "auth.ok", rename_all = "camelCase")]
    AuthOk {
        epoch: u64,
        hub_key_id: String,
        hub_pub_key_b64: String,
        server_time: i64,
        heartbeat_ms: u64,
    },
    /// Harness → Hub updated signed AgentCard and runtime health snapshot.
    #[serde(rename = "card.update", rename_all = "camelCase")]
    CardUpdate {
        agent_card: Box<AgentCard>,
        health: HarnessHealth,
    },
    /// Hub → Harness forwarded A2A v1.0 request (PascalCase method + ProtoJSON params).
    #[serde(rename = "a2a.request", rename_all = "camelCase")]
    A2aRequest {
        stream_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        traceparent: Option<String>,
        caller: RelayCaller,
        a2a_version: String,
        #[serde(default)]
        a2a_extensions: Vec<String>,
        method: String,
        params: serde_json::Value,
        streaming: bool,
    },
    /// Harness → Hub single response for non-streaming A2A operations.
    #[serde(rename = "a2a.response", rename_all = "camelCase")]
    A2aResponse {
        stream_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        activated_extensions: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<A2aStructuredError>,
    },
    /// Harness → Hub ordered streaming A2A [`StreamResponse`] chunk.
    #[serde(rename = "a2a.stream_event", rename_all = "camelCase")]
    A2aStreamEvent {
        stream_id: String,
        seq: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        activated_extensions: Vec<String>,
        payload: Box<StreamResponse>,
    },
    /// Harness → Hub stream completion marker triggering HTTP SSE close.
    #[serde(rename = "a2a.stream_end", rename_all = "camelCase")]
    A2aStreamEnd {
        stream_id: String,
        final_seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<A2aStructuredError>,
    },
    /// Hub → Harness stream/task cancellation notice.
    #[serde(rename = "a2a.cancel", rename_all = "camelCase")]
    A2aCancel {
        stream_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
        reason: String,
    },
}

impl std::fmt::Debug for ApprovalChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalChallenge")
            .field("approval_id", &self.approval_id)
            .field("task_id", &self.task_id)
            .field("lane", &self.lane)
            .field("channel", &self.channel)
            .field("action", &self.action)
            .field("diff_sha256", &self.diff_sha256)
            .field(
                "diff_preview",
                &self.diff_preview.as_ref().map(|_| "[REDACTED]"),
            )
            .field("nonce", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for HubApprovalAttestationPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubApprovalAttestationPayload")
            .field("approval_id", &self.approval_id)
            .field("task_id", &self.task_id)
            .field("diff_sha256", &self.diff_sha256)
            .field("decision", &self.decision)
            .field("nonce", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for HubApprovalAttestation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubApprovalAttestation")
            .field("payload", &self.payload)
            .field("key_id", &self.key_id)
            .field("alg", &self.alg)
            .field("signature", &"[REDACTED]")
            .finish()
    }
}
