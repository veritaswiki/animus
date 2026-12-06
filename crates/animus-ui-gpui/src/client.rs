//! Real-time `animus-daemon` HTTP + SSE client, `ANIMUS_CHANNEL` endpoint
//! resolver, and wire-accurate DTOs.
//!
//! Wire casing note:
//! - `animus_protocol::daemon_api::*`, `noema::*`, `ai_memory::*`, `mesh::*`,
//!   `self_improve::*`, `WorkspaceChangesDto`, and `DaemonMetricsDto` are
//!   `camelCase`.
//! - `SessionRecordDto`, `SessionMessageDto`, `ApprovalRecordDto`, and
//!   `DaemonStreamEvent` / `ContextMeter` are `snake_case`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use animus_protocol::{
    AcpProviderKind, AiMemoryFrame, ApprovalChallenge, ApprovalDecideRequest, Channel, ChannelSpec,
    ContextMeter, DaemonStreamEvent, GenUiMode, HealthResponse, LocusPromoteRequest,
    LocusPromoteResponse, LocusRetireRequest, LocusRetireResponse, LocusSpawnRequest,
    LocusSpawnResponse, MemoryDecayReport, MemoryDecayRequest, MemoryGraphResponse,
    MeshHostsResponse, MitosisUpgradeRequest, MitosisUpgradeRun, NoemaTopologyResponse,
    OpsStatusResponse, ProtocolError, RolloverRequest, RolloverResponse, SelfImproveRequest,
    SelfImproveResponse, UiArtifactRef, UiPreferences, UiPreferencesPatch,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::state::WorkspaceSnapshot;

/// Resolved daemon endpoint honoring `ANIMUS_CHANNEL` (`17420` stable / `17421` dev)
/// and `<profile>/run/animus-daemon.sock` UDS isolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonEndpoint {
    pub spec: ChannelSpec,
    pub preferred_uds: PathBuf,
    pub http_base_url: String,
    pub token_path: PathBuf,
}

impl DaemonEndpoint {
    pub fn from_env(
        home_dir: impl AsRef<Path>,
        channel_override: Option<&str>,
        profile_override: Option<&str>,
    ) -> Result<Self, ClientError> {
        let spec = ChannelSpec::resolve_isolated(home_dir, channel_override, profile_override)?;
        Ok(Self::from_spec(spec))
    }

    pub fn from_spec(spec: ChannelSpec) -> Self {
        let preferred_uds = spec.uds_socket_path.clone();
        let http_base_url = format!("http://{}", spec.http_bind_addr);
        let token_path = spec.run_dir.join("daemon.token");
        Self {
            spec,
            preferred_uds,
            http_base_url,
            token_path,
        }
    }

    pub fn uds_available(&self) -> bool {
        self.preferred_uds.exists()
    }

    pub fn read_bearer_token(&self) -> Option<String> {
        std::fs::read_to_string(&self.token_path) // ASYNC-SYNC-OK: sync helper for non-async callers; async paths use read_bearer_token_async
            .ok()
            .map(|raw| raw.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Reads the daemon bearer token off the UI/async reactor thread via `tokio::fs`.
    pub async fn read_bearer_token_async(&self) -> Option<String> {
        tokio::fs::read_to_string(&self.token_path)
            .await
            .ok()
            .map(|raw| raw.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("channel resolution failed: {0}")]
    Channel(#[from] ProtocolError),
    #[error("http transport error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("daemon returned HTTP {status}: {detail}")]
    ApiProblem { status: u16, detail: String },
    #[error("json decode error: {0}")]
    Decode(#[from] serde_json::Error),
}

/// Wire mirror of `animus_daemon::state::SessionMessage` (`snake_case`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMessageDto {
    pub turn: u32,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<UiArtifactRef>,
    pub timestamp: DateTime<Utc>,
}

/// Wire mirror of `animus_daemon::state::SessionState` (`snake_case`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRecordDto {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: AcpProviderKind,
    pub channel: Channel,
    pub cwd: String,
    #[serde(default)]
    pub genui_mode: GenUiMode,
    pub turn: u32,
    #[serde(default)]
    pub ui_emitted: bool,
    pub meter: ContextMeter,
    #[serde(default)]
    pub consecutive_low_cache_turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_over_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_summary: Option<String>,
    #[serde(default)]
    pub messages: Vec<SessionMessageDto>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Wire mirror of `animus_daemon::state::ApprovalStatus` (`snake_case`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatusDto {
    Pending,
    Approved,
    Rejected,
    Expired,
}

/// Wire mirror of `animus_daemon::state::ApprovalRecord` (top-level `snake_case`,
/// embedded `challenge` is `camelCase`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecordDto {
    pub challenge: ApprovalChallenge,
    pub status: ApprovalStatusDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Wire mirror of `GET /api/v1/metrics` (`camelCase`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DaemonMetricsDto {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub uptime_secs: i64,
    #[serde(default)]
    pub active_sessions: usize,
    #[serde(default)]
    pub active_tasks: usize,
    #[serde(default)]
    pub pending_approvals: usize,
    #[serde(default)]
    pub approval_waiters: usize,
    #[serde(default)]
    pub acp_pool_ready: usize,
    #[serde(default)]
    pub acp_active_bindings: usize,
    #[serde(default)]
    pub relay_connected: bool,
    #[serde(default)]
    pub relay_epoch: u64,
    #[serde(default)]
    pub relay_reconnect_attempts: u64,
    #[serde(default)]
    pub ops_audit_entries: usize,
}

/// Wire mirror of `WorkspaceFileChange` (`camelCase`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileChangeDto {
    pub path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
}

/// Wire mirror of `GET /api/v1/workspace/changes` (`camelCase`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangesDto {
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub is_git_repo: bool,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub files: Vec<WorkspaceFileChangeDto>,
}

#[derive(Debug, Clone, Deserialize)]
struct SessionsEnvelope {
    #[serde(default)]
    sessions: Vec<SessionRecordDto>,
}

#[derive(Debug, Clone, Deserialize)]
struct ApprovalsEnvelope {
    #[serde(default)]
    approvals: Vec<ApprovalRecordDto>,
}

/// Single parsed SSE frame from `GET /api/v1/events`.
#[derive(Debug, Clone)]
pub struct SseEventEnvelope {
    pub seq: Option<u64>,
    pub event: DaemonStreamEvent,
}

/// Sequence gap detection outcome for `/api/v1/events` SSE streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseSequenceCheck {
    InOrder,
    GapDetected { expected: u64, actual: u64 },
}

/// Incremental, pure-function SSE parser (zero network dependencies, unit tested).
#[derive(Debug, Default)]
pub struct SseFrameParser {
    buffer: String,
    last_seq: Option<u64>,
}

impl SseFrameParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    /// Feeds raw UTF-8 chunk bytes and returns decoded events plus any sequence gap.
    ///
    /// Uses a cursor-advancing single-compaction pass (`O(N)` instead of `O(K^2)` per-frame
    /// `drain`) and a zero-allocation single-line `data:` fast path.
    pub fn push_chunk(&mut self, chunk: &str) -> Vec<(SseEventEnvelope, SseSequenceCheck)> {
        if chunk.as_bytes().contains(&b'\r') {
            self.buffer.push_str(&chunk.replace("\r\n", "\n"));
        } else {
            self.buffer.push_str(chunk);
        }
        let mut results = Vec::new();
        let mut read_pos = 0usize;

        while let Some(rel_pos) = self.buffer.get(read_pos..).and_then(|s| s.find("\n\n")) {
            let block_end = read_pos + rel_pos;
            if let Some(envelope) = self
                .buffer
                .get(read_pos..block_end)
                .and_then(Self::parse_block)
            {
                let seq_check = match (self.last_seq, envelope.seq) {
                    (Some(prev), Some(curr)) if curr > prev.saturating_add(1) => {
                        SseSequenceCheck::GapDetected {
                            expected: prev.saturating_add(1),
                            actual: curr,
                        }
                    }
                    _ => SseSequenceCheck::InOrder,
                };
                if let Some(curr) = envelope.seq {
                    self.last_seq = Some(self.last_seq.map_or(curr, |prev| prev.max(curr)));
                }
                results.push((envelope, seq_check));
            }
            read_pos = block_end + 2;
        }

        if read_pos > 0 {
            if read_pos >= self.buffer.len() {
                self.buffer.clear();
            } else {
                self.buffer.drain(..read_pos);
            }
        }
        results
    }

    fn parse_block(block: &str) -> Option<SseEventEnvelope> {
        let mut seq: Option<u64> = None;
        let mut first_data: Option<&str> = None;
        let mut multi_data: Option<String> = None;

        for line in block.lines() {
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("id:") {
                seq = rest.trim().parse::<u64>().ok();
            } else if let Some(rest) = line.strip_prefix("data:") {
                let trimmed = rest.trim_start();
                if let Some(buf) = &mut multi_data {
                    buf.push('\n');
                    buf.push_str(trimmed);
                } else if let Some(prev) = first_data {
                    let mut buf = String::with_capacity(prev.len() + 1 + trimmed.len());
                    buf.push_str(prev);
                    buf.push('\n');
                    buf.push_str(trimmed);
                    multi_data = Some(buf);
                } else {
                    first_data = Some(trimmed);
                }
            }
        }

        let payload = match (&multi_data, first_data) {
            (Some(buf), _) => buf.as_str(),
            (None, Some(single)) => single,
            (None, None) => return None,
        };
        let event = serde_json::from_str::<DaemonStreamEvent>(payload).ok()?;
        Some(SseEventEnvelope { seq, event })
    }
}

/// Async HTTP client for `animus-daemon` `/api/v1/*` endpoints.
#[derive(Debug, Clone)]
pub struct DaemonClient {
    endpoint: DaemonEndpoint,
    http: reqwest::Client,
    stream_http: reqwest::Client,
}

impl DaemonClient {
    pub fn new(endpoint: DaemonEndpoint) -> Result<Self, ClientError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(800))
            .timeout(Duration::from_secs(10))
            .build()?;
        let stream_http = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(800))
            .build()?;
        Ok(Self {
            endpoint,
            http,
            stream_http,
        })
    }

    pub fn endpoint(&self) -> &DaemonEndpoint {
        &self.endpoint
    }

    async fn request_builder_async(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        path: &str,
    ) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.endpoint.http_base_url, path);
        let mut req = client.request(method, url);
        if let Some(token) = self.endpoint.read_bearer_token_async().await {
            req = req.bearer_auth(token);
        }
        req
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, ClientError> {
        let resp = self
            .request_builder_async(&self.http, reqwest::Method::GET, path)
            .await
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            return Err(ClientError::ApiProblem {
                status: status.as_u16(),
                detail,
            });
        }
        Ok(resp.json::<T>().await?)
    }

    async fn post_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ClientError> {
        let resp = self
            .request_builder_async(&self.http, reqwest::Method::POST, path)
            .await
            .json(body)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            return Err(ClientError::ApiProblem {
                status: status.as_u16(),
                detail,
            });
        }
        Ok(resp.json::<T>().await?)
    }

    /// Fetches a real live [`WorkspaceSnapshot`] from `animus-daemon`.
    ///
    /// Fails cleanly if `/api/v1/health` is unreachable; optional sub-endpoints degrade
    /// gracefully to empty defaults rather than injecting synthetic data.
    pub async fn fetch_live_snapshot(
        &self,
        channel: Channel,
    ) -> Result<WorkspaceSnapshot, ClientError> {
        let health = self.health().await?;
        let (
            ops_res,
            metrics_res,
            prefs_res,
            topology_res,
            mem_frame_res,
            mem_graph_res,
            sessions_res,
            mesh_res,
            self_improve_res,
            approvals_res,
            changes_res,
        ) = futures_util::join!(
            self.ops_status(),
            self.metrics(),
            self.preferences(),
            self.field_topology(),
            self.memory_frame(),
            self.memory_graph(),
            self.sessions(),
            self.mesh_hosts(),
            self.self_improve_status(),
            self.approvals(),
            self.workspace_changes(),
        );

        let mut snapshot = WorkspaceSnapshot::empty(channel);
        snapshot.health = health.clone();
        if let Ok(ops) = ops_res {
            snapshot.ops_status = ops;
        } else {
            snapshot.ops_status.channel = health.channel;
            snapshot.ops_status.daemon_version = health.version.clone();
            snapshot.ops_status.harness_id = health.harness_id.clone();
            snapshot.ops_status.bind_addr = health.bind_addr.clone();
            snapshot.ops_status.uds_socket_path = health.uds_socket_path.clone();
            snapshot.ops_status.acp_pool_ready = health.acp_pool_ready;
            snapshot.ops_status.active_sessions = health.active_sessions;
            snapshot.ops_status.active_tasks = health.active_tasks;
            snapshot.ops_status.pending_approvals = health.pending_approvals;
            snapshot.ops_status.relay_connected = health.relay_connected;
            snapshot.ops_status.relay_epoch = health.relay_epoch;
            snapshot.ops_status.uptime_secs = health.uptime_secs;
        }
        if let Ok(metrics) = metrics_res {
            snapshot.metrics = metrics;
        } else {
            snapshot.metrics = DaemonMetricsDto {
                status: health.status,
                version: health.version,
                uptime_secs: health.uptime_secs,
                active_sessions: health.active_sessions,
                active_tasks: health.active_tasks,
                pending_approvals: health.pending_approvals,
                acp_pool_ready: health.acp_pool_ready,
                relay_connected: health.relay_connected,
                relay_epoch: health.relay_epoch,
                ..DaemonMetricsDto::default()
            };
        }
        if let Ok(prefs) = prefs_res {
            snapshot.preferences = prefs;
        }
        if let Ok(topology) = topology_res {
            snapshot.field_topology = topology;
        }
        if let Ok(frame) = mem_frame_res {
            snapshot.memory_frame = frame;
        }
        if let Ok(graph) = mem_graph_res {
            snapshot.memory_graph = graph;
        }
        if let Ok(sessions) = sessions_res {
            snapshot.sessions = sessions;
        }
        if let Ok(mesh) = mesh_res {
            snapshot.mesh_hosts = mesh;
        }
        if let Ok(self_improve) = self_improve_res {
            snapshot.self_improve = self_improve;
        }
        if let Ok(approvals) = approvals_res {
            snapshot.approvals = approvals;
        }
        if let Ok(changes) = changes_res {
            snapshot.workspace_changes = changes;
        }

        Ok(snapshot)
    }

    /// Opens a long-lived SSE stream against `GET /api/v1/events`.
    pub async fn subscribe_events(&self) -> Result<reqwest::Response, ClientError> {
        let resp = self
            .request_builder_async(&self.stream_http, reqwest::Method::GET, "/api/v1/events")
            .await
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            return Err(ClientError::ApiProblem {
                status: status.as_u16(),
                detail,
            });
        }
        Ok(resp)
    }

    pub async fn health(&self) -> Result<HealthResponse, ClientError> {
        self.get_json("/api/v1/health").await
    }

    pub async fn ops_status(&self) -> Result<OpsStatusResponse, ClientError> {
        self.get_json("/api/v1/ops/status").await
    }

    pub async fn metrics(&self) -> Result<DaemonMetricsDto, ClientError> {
        self.get_json("/api/v1/metrics").await
    }

    pub async fn preferences(&self) -> Result<UiPreferences, ClientError> {
        self.get_json("/api/v1/preferences").await
    }

    pub async fn patch_preferences(
        &self,
        patch: &UiPreferencesPatch,
    ) -> Result<UiPreferences, ClientError> {
        let resp = self
            .request_builder_async(&self.http, reqwest::Method::PATCH, "/api/v1/preferences")
            .await
            .json(patch)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            return Err(ClientError::ApiProblem {
                status: status.as_u16(),
                detail,
            });
        }
        Ok(resp.json::<UiPreferences>().await?)
    }

    pub async fn sessions(&self) -> Result<Vec<SessionRecordDto>, ClientError> {
        let env: SessionsEnvelope = self.get_json("/api/v1/sessions").await?;
        Ok(env.sessions)
    }

    pub async fn approvals(&self) -> Result<Vec<ApprovalRecordDto>, ClientError> {
        let env: ApprovalsEnvelope = self.get_json("/api/v1/approvals").await?;
        Ok(env.approvals)
    }

    pub async fn decide_approval(
        &self,
        approval_id: &str,
        req: &ApprovalDecideRequest,
    ) -> Result<ApprovalRecordDto, ClientError> {
        self.post_json(&format!("/api/v1/approvals/{approval_id}/decide"), req)
            .await
    }

    pub async fn field_topology(&self) -> Result<NoemaTopologyResponse, ClientError> {
        self.get_json("/api/v1/field/topology").await
    }

    pub async fn spawn_locus(
        &self,
        req: &LocusSpawnRequest,
    ) -> Result<LocusSpawnResponse, ClientError> {
        self.post_json("/api/v1/field/loci/spawn", req).await
    }

    pub async fn promote_locus(
        &self,
        locus_id: &str,
        req: &LocusPromoteRequest,
    ) -> Result<LocusPromoteResponse, ClientError> {
        self.post_json(&format!("/api/v1/field/loci/{locus_id}/promote"), req)
            .await
    }

    pub async fn retire_locus(
        &self,
        locus_id: &str,
        req: &LocusRetireRequest,
    ) -> Result<LocusRetireResponse, ClientError> {
        self.post_json(&format!("/api/v1/field/loci/{locus_id}/retire"), req)
            .await
    }

    pub async fn trigger_mitosis(
        &self,
        req: &MitosisUpgradeRequest,
    ) -> Result<MitosisUpgradeRun, ClientError> {
        self.post_json("/api/v1/field/mitosis", req).await
    }

    pub async fn memory_frame(&self) -> Result<AiMemoryFrame, ClientError> {
        self.get_json("/api/v1/memory/frame").await
    }

    pub async fn memory_graph(&self) -> Result<MemoryGraphResponse, ClientError> {
        self.get_json("/api/v1/memory/graph").await
    }

    pub async fn trigger_memory_decay(
        &self,
        req: &MemoryDecayRequest,
    ) -> Result<MemoryDecayReport, ClientError> {
        self.post_json("/api/v1/memory/decay", req).await
    }

    pub async fn mesh_hosts(&self) -> Result<MeshHostsResponse, ClientError> {
        self.get_json("/api/v1/mesh/hosts").await
    }

    pub async fn self_improve_status(&self) -> Result<SelfImproveResponse, ClientError> {
        self.get_json("/api/v1/evolve/self-improve").await
    }

    pub async fn trigger_self_improve(
        &self,
        req: &SelfImproveRequest,
    ) -> Result<SelfImproveResponse, ClientError> {
        self.post_json("/api/v1/evolve/self-improve", req).await
    }

    pub async fn workspace_changes(&self) -> Result<WorkspaceChangesDto, ClientError> {
        self.get_json("/api/v1/workspace/changes").await
    }

    pub async fn rollover_session(
        &self,
        session_id: &str,
        req: &RolloverRequest,
    ) -> Result<RolloverResponse, ClientError> {
        self.post_json(&format!("/api/v1/sessions/{session_id}/rollover"), req)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_resolves_stable_and_dev_ports_with_isolation() {
        let tmp = tempfile::tempdir().ok();
        assert!(tmp.is_some());
        if let Some(dir) = tmp {
            let stable = DaemonEndpoint::from_env(dir.path(), Some("stable"), None);
            assert!(stable.is_ok());
            if let Ok(ep) = stable {
                assert_eq!(ep.spec.http_port, 17420);
                assert_eq!(ep.http_base_url, "http://127.0.0.1:17420");
                assert!(ep.token_path.ends_with("run/daemon.token"));
            }

            let dev = DaemonEndpoint::from_env(dir.path(), Some("dev"), None);
            assert!(dev.is_ok());
            if let Ok(ep) = dev {
                assert_eq!(ep.spec.http_port, 17421);
                assert_eq!(ep.http_base_url, "http://127.0.0.1:17421");
            }

            let invalid = DaemonEndpoint::from_env(dir.path(), Some("staging"), None);
            assert!(invalid.is_err());
        }
    }

    #[test]
    fn sse_parser_handles_keepalive_chunking_and_sequence_gaps() {
        let mut parser = SseFrameParser::new();
        let chunk1 = ":keepalive\n\nid: 1\ndata: {\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,";
        assert!(parser.push_chunk(chunk1).is_empty());

        let chunk2 = "\"delta\":\"hello\"}\n\nid: 4\ndata: {\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"world\"}\n\n";
        let events = parser.push_chunk(chunk2);
        assert_eq!(events.len(), 2);

        if let Some((env0, check0)) = events.first() {
            assert_eq!(env0.seq, Some(1));
            assert_eq!(*check0, SseSequenceCheck::InOrder);
        }
        if let Some((env1, check1)) = events.get(1) {
            assert_eq!(env1.seq, Some(4));
            assert_eq!(
                *check1,
                SseSequenceCheck::GapDetected {
                    expected: 2,
                    actual: 4
                }
            );
        }
        assert_eq!(parser.last_seq(), Some(4));

        // Out-of-order / malformed / CRLF resilience
        let crlf_and_bad = "id: 2\r\ndata: {\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"old\"}\r\n\r\nid: 9\r\ndata: {not-json}\r\n\r\n";
        let extra = parser.push_chunk(crlf_and_bad);
        assert_eq!(extra.len(), 1);
        // Out-of-order seq 2 must NOT regress last_seq below 4, and malformed id 9 must not advance it
        assert_eq!(parser.last_seq(), Some(4));
    }
}
