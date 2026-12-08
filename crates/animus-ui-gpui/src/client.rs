use std::borrow::Cow;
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

const MAX_API_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_API_ERROR_BYTES: usize = 64 * 1024;
const MAX_SSE_BUFFER_BYTES: usize = 2 * 1024 * 1024;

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
    #[error("response body exceeded limit of {limit} bytes")]
    ResponseTooLarge { limit: usize },
    #[error("invalid path segment for {field}")]
    InvalidPathSegment { field: &'static str },
    #[error("json decode error: {0}")]
    Decode(#[from] serde_json::Error),
}

fn validate_path_segment<'a>(
    field: &'static str,
    segment: &'a str,
) -> Result<&'a str, ClientError> {
    if segment.is_empty()
        || segment == "."
        || segment.contains("..")
        || segment
            .chars()
            .any(|c| matches!(c, '/' | '\\' | '?' | '#' | '%') || c.is_control())
    {
        return Err(ClientError::InvalidPathSegment { field });
    }
    Ok(segment)
}

async fn read_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
    truncate_on_limit: bool,
) -> Result<(Vec<u8>, bool), ClientError> {
    if !truncate_on_limit && resp.content_length().is_some_and(|n| n > max_bytes as u64) {
        return Err(ClientError::ResponseTooLarge { limit: max_bytes });
    }
    let cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(0, |n| n.min(max_bytes).min(64 * 1024));
    let mut buf = Vec::with_capacity(cap);
    while let Some(chunk) = resp.chunk().await? {
        let remaining = max_bytes.saturating_sub(buf.len());
        if chunk.len() > remaining {
            if truncate_on_limit {
                if let Some(head) = chunk.get(..remaining) {
                    buf.extend_from_slice(head);
                }
                return Ok((buf, true));
            }
            return Err(ClientError::ResponseTooLarge { limit: max_bytes });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok((buf, false))
}

async fn read_error_detail(resp: reqwest::Response, max_bytes: usize) -> String {
    let Ok((bytes, truncated)) = read_response_bytes(resp, max_bytes, true).await else {
        return String::new();
    };
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str("...[truncated]");
    }
    text
}

async fn decode_bounded_json<T: for<'de> Deserialize<'de>>(
    resp: reqwest::Response,
    max_json_bytes: usize,
    max_error_bytes: usize,
) -> Result<T, ClientError> {
    let status = resp.status();
    if !status.is_success() {
        let detail = read_error_detail(resp, max_error_bytes).await;
        return Err(ClientError::ApiProblem {
            status: status.as_u16(),
            detail,
        });
    }
    let (bytes, _) = read_response_bytes(resp, max_json_bytes, false).await?;
    Ok(serde_json::from_slice::<T>(&bytes)?)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMessageDto {
    pub turn: u32,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<UiArtifactRef>,
    pub timestamp: DateTime<Utc>,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatusDto {
    Pending,
    Approved,
    Rejected,
    Expired,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DaemonMetricsDto {
    pub status: String,
    pub version: String,
    pub uptime_secs: i64,
    pub active_sessions: usize,
    pub active_tasks: usize,
    pub pending_approvals: usize,
    pub approval_waiters: usize,
    pub acp_pool_ready: usize,
    pub acp_active_bindings: usize,
    pub relay_connected: bool,
    pub relay_epoch: u64,
    pub relay_reconnect_attempts: u64,
    pub ops_audit_entries: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileChangeDto {
    pub path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspaceChangesDto {
    pub cwd: String,
    pub is_git_repo: bool,
    pub branch: String,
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

#[derive(Debug, Clone)]
pub struct SseEventEnvelope {
    pub seq: Option<u64>,
    pub event: DaemonStreamEvent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseSequenceCheck {
    InOrder,
    GapDetected { expected: u64, actual: u64 },
}

#[derive(Debug)]
pub struct SseFrameParser {
    buffer: String,
    last_seq: Option<u64>,
    max_buffer_bytes: usize,
    dropping_oversized_frame: bool,
    trailing_newline: bool,
}

impl Default for SseFrameParser {
    fn default() -> Self {
        Self {
            buffer: String::new(),
            last_seq: None,
            max_buffer_bytes: MAX_SSE_BUFFER_BYTES,
            dropping_oversized_frame: false,
            trailing_newline: false,
        }
    }
}

impl SseFrameParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    fn emit_block(&mut self, block: &str, results: &mut Vec<(SseEventEnvelope, SseSequenceCheck)>) {
        let Some(envelope) = Self::parse_block(block) else {
            return;
        };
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

    pub fn push_chunk(&mut self, chunk: &str) -> Vec<(SseEventEnvelope, SseSequenceCheck)> {
        let normalized: Cow<'_, str> = if chunk.as_bytes().contains(&b'\r') {
            Cow::Owned(chunk.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(chunk)
        };
        let mut remaining = normalized.as_ref();
        let mut results = Vec::new();
        while !remaining.is_empty() {
            if self.dropping_oversized_frame {
                let next = if self.trailing_newline && remaining.starts_with('\n') {
                    remaining.get(1..)
                } else {
                    remaining.find("\n\n").and_then(|p| remaining.get(p + 2..))
                };
                if let Some(rest) = next {
                    self.dropping_oversized_frame = false;
                    self.trailing_newline = false;
                    remaining = rest;
                    continue;
                }
                self.trailing_newline = remaining.ends_with('\n');
                break;
            }
            if self.buffer.ends_with('\n') && remaining.starts_with('\n') {
                self.buffer.pop();
                let block = std::mem::take(&mut self.buffer);
                self.emit_block(&block, &mut results);
                remaining = remaining.get(1..).unwrap_or_default();
                continue;
            }
            if let Some(pos) = remaining.find("\n\n") {
                if self.buffer.len().saturating_add(pos) > self.max_buffer_bytes {
                    self.buffer.clear();
                } else if let Some(piece) = remaining.get(..pos) {
                    if self.buffer.is_empty() {
                        self.emit_block(piece, &mut results);
                    } else {
                        self.buffer.push_str(piece);
                        let block = std::mem::take(&mut self.buffer);
                        self.emit_block(&block, &mut results);
                    }
                }
                remaining = remaining.get(pos + 2..).unwrap_or_default();
            } else if self.buffer.len().saturating_add(remaining.len()) > self.max_buffer_bytes {
                self.buffer.clear();
                self.dropping_oversized_frame = true;
                self.trailing_newline = remaining.ends_with('\n');
                break;
            } else {
                self.buffer.push_str(remaining);
                break;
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

#[derive(Debug, Clone)]
pub struct DaemonClient {
    endpoint: DaemonEndpoint,
    http: reqwest::Client,
    stream_http: reqwest::Client,
}

impl DaemonClient {
    fn build_http_client(timeout: Option<Duration>) -> Result<reqwest::Client, reqwest::Error> {
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_millis(800));
        if let Some(t) = timeout {
            builder = builder.timeout(t);
        }
        builder.build()
    }

    pub fn new(endpoint: DaemonEndpoint) -> Result<Self, ClientError> {
        Ok(Self {
            endpoint,
            http: Self::build_http_client(Some(Duration::from_secs(10)))?,
            stream_http: Self::build_http_client(None)?,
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
        decode_bounded_json(resp, MAX_API_JSON_BYTES, MAX_API_ERROR_BYTES).await
    }

    async fn send_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
    ) -> Result<T, ClientError> {
        let resp = self
            .request_builder_async(&self.http, method, path)
            .await
            .json(body)
            .send()
            .await?;
        decode_bounded_json(resp, MAX_API_JSON_BYTES, MAX_API_ERROR_BYTES).await
    }

    async fn post_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ClientError> {
        self.send_json(reqwest::Method::POST, path, body).await
    }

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

    pub async fn subscribe_events(&self) -> Result<reqwest::Response, ClientError> {
        let resp = self
            .request_builder_async(&self.stream_http, reqwest::Method::GET, "/api/v1/events")
            .await
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let detail = read_error_detail(resp, MAX_API_ERROR_BYTES).await;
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
        self.send_json(reqwest::Method::PATCH, "/api/v1/preferences", patch)
            .await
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
        let approval_id = validate_path_segment("approval_id", approval_id)?;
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
        let locus_id = validate_path_segment("locus_id", locus_id)?;
        self.post_json(&format!("/api/v1/field/loci/{locus_id}/promote"), req)
            .await
    }

    pub async fn retire_locus(
        &self,
        locus_id: &str,
        req: &LocusRetireRequest,
    ) -> Result<LocusRetireResponse, ClientError> {
        let locus_id = validate_path_segment("locus_id", locus_id)?;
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
        let session_id = validate_path_segment("session_id", session_id)?;
        self.post_json(&format!("/api/v1/sessions/{session_id}/rollover"), req)
            .await
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    impl SseFrameParser {
        fn with_max_buffer_bytes(max_buffer_bytes: usize) -> Self {
            Self {
                max_buffer_bytes: max_buffer_bytes.max(1),
                ..Self::default()
            }
        }
    }

    async fn spawn_raw_http_server(raw_response: String) -> Option<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
        let addr = listener.local_addr().ok()?;
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = socket.read(&mut req_buf).await;
                let _ = socket.write_all(raw_response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        Some(format!("http://{addr}"))
    }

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

        let crlf_and_bad = "id: 2\r\ndata: {\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"old\"}\r\n\r\nid: 9\r\ndata: {not-json}\r\n\r\n";
        let extra = parser.push_chunk(crlf_and_bad);
        assert_eq!(extra.len(), 1);
        assert_eq!(parser.last_seq(), Some(4));
    }

    #[test]
    fn sse_parser_caps_oversized_unterminated_frames_without_panic() {
        let mut parser = SseFrameParser::with_max_buffer_bytes(128);
        let multibyte_chunk = "data: ".to_string() + &"🚀中".repeat(40);
        assert!(parser.push_chunk(&multibyte_chunk).is_empty());
        assert!(parser.buffer.len() <= 128);
        assert!(parser.dropping_oversized_frame);

        assert!(parser.push_chunk(&"é".repeat(50)).is_empty());
        assert!(parser.buffer.is_empty());

        let recovery = "\n\nid: 7\ndata: {\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"ok\"}\n\n";
        let events = parser.push_chunk(recovery);
        assert_eq!(events.len(), 1);
        assert!(!parser.dropping_oversized_frame);
        assert_eq!(parser.last_seq(), Some(7));

        let oversized_single_frame = format!(
            "data: {}\n\nid: 8\ndata: {{\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"after\"}}\n\n",
            "x".repeat(200)
        );
        let after = parser.push_chunk(&oversized_single_frame);
        assert_eq!(after.len(), 1);
        assert_eq!(parser.last_seq(), Some(8));
    }

    #[test]
    fn path_segment_validation_rejects_traversal_query_and_control_chars() {
        assert!(validate_path_segment("approval_id", "appr-123_abc").is_ok());
        assert!(validate_path_segment("locus_id", "550e8400-e29b-41d4-a716-446655440000").is_ok());

        for bad in [
            "", ".", "..", "../admin", "a/b", "a\\b", "id?foo=1", "id#frag", "id%2f", "id\n",
            "id\r", "id\0",
        ] {
            let err = validate_path_segment("approval_id", bad);
            assert!(
                matches!(
                    err,
                    Err(ClientError::InvalidPathSegment {
                        field: "approval_id"
                    })
                ),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn bounded_http_reader_rejects_oversized_json_and_truncates_errors() {
        let rt = tokio::runtime::Runtime::new();
        assert!(rt.is_ok());
        let Ok(rt) = rt else {
            return;
        };
        rt.block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build();
            assert!(client.is_ok());
            let Ok(client) = client else { return };

            let oversized_json = format!("{{\"data\":\"{}\"}}", "a".repeat(120));
            let raw_ok = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                oversized_json.len(),
                oversized_json
            );
            let url = spawn_raw_http_server(raw_ok).await;
            assert!(url.is_some());
            if let Some(url) = url {
                let resp = client.get(url).send().await;
                assert!(resp.is_ok());
                if let Ok(resp) = resp {
                    let res = decode_bounded_json::<serde_json::Value>(resp, 64, 32).await;
                    assert!(matches!(
                        res,
                        Err(ClientError::ResponseTooLarge { limit: 64 })
                    ));
                }
            }

            let raw_chunked_ok = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",
                oversized_json
            );
            let url = spawn_raw_http_server(raw_chunked_ok).await;
            assert!(url.is_some());
            if let Some(url) = url {
                let resp = client.get(url).send().await;
                assert!(resp.is_ok());
                if let Ok(resp) = resp {
                    let res = decode_bounded_json::<serde_json::Value>(resp, 64, 32).await;
                    assert!(matches!(
                        res,
                        Err(ClientError::ResponseTooLarge { limit: 64 })
                    ));
                }
            }

            let long_err = "e".repeat(200);
            let raw_err = format!(
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                long_err.len(),
                long_err
            );
            let url = spawn_raw_http_server(raw_err).await;
            assert!(url.is_some());
            if let Some(url) = url {
                let resp = client.get(url).send().await;
                assert!(resp.is_ok());
                if let Ok(resp) = resp {
                    let res = decode_bounded_json::<serde_json::Value>(resp, 64, 32).await;
                    assert!(matches!(
                        res,
                        Err(ClientError::ApiProblem { status: 500, ref detail })
                            if detail.ends_with("...[truncated]") && detail.len() == 32 + "...[truncated]".len()
                    ));
                }
            }

            let raw_redirect =
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_string();
            let url = spawn_raw_http_server(raw_redirect).await;
            assert!(url.is_some());
            if let Some(url) = url {
                let tmp = tempfile::tempdir().ok();
                assert!(tmp.is_some());
                if let Some(dir) = tmp {
                    let ep = DaemonEndpoint::from_env(dir.path(), Some("dev"), None);
                    assert!(ep.is_ok());
                    if let Ok(mut ep) = ep {
                        ep.http_base_url = url;
                        let daemon_client = DaemonClient::new(ep);
                        assert!(daemon_client.is_ok());
                        if let Ok(daemon_client) = daemon_client {
                            let res = daemon_client.health().await;
                            assert!(matches!(
                                res,
                                Err(ClientError::ApiProblem { status: 302, .. })
                            ));
                        }
                    }
                }
            }
        });
    }
}
