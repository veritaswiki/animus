//! Google A2A v1.0.1 (wire version `"1.0"`, ProtoJSON ADR-001) & Animus Relay Frame contracts.
//!
//! Strictly aligned with `a2aproject/A2A` `v1.0.1` (`specification/a2a.proto`, `package lf.a2a.v1`):
//! - Discovery URI: `/.well-known/agent-card.json`
//! - Wire version header: `A2A-Version: 1.0` (`Major.Minor`, never patch)
//! - PascalCase JSON-RPC methods (`SendMessage`, `SendStreamingMessage`, `GetTask`, `ListTasks`,
//!   `CancelTask`, `SubscribeToTask`, `CreateTaskPushNotificationConfig`, etc.)
//! - Unified flat `Part` (`oneof content`: `text` | `raw` | `url` | `data`, NO `kind` field)
//! - `SCREAMING_SNAKE_CASE` enums (`TASK_STATE_*`, `ROLE_*`, American `CANCELED`)
//! - `AgentCard.supportedInterfaces[]` (no top-level `url` / `protocolVersion`)
//! - Outer-key discriminated `StreamResponse` (`task` | `message` | `statusUpdate` | `artifactUpdate`)
//! - Outbound NAT-traversal `RelayEnvelope` / `RelayFrame` (`https://animus.wiki/bindings/relay-ws/v1`)

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::harness::ApprovalLane;
use crate::security::{canonicalize_json_jcs, ANIMUS_APPROVAL_ATTESTATION_DOMAIN};

/// Permanent IANA well-known discovery URI for A2A Agent Cards.
pub const AGENT_CARD_WELL_KNOWN_PATH: &str = "/.well-known/agent-card.json";

/// Wire-level A2A protocol version (`Major.Minor` per Section 3.6; NEVER includes patch).
pub const A2A_WIRE_VERSION: &str = "1.0";

/// Upstream specification release baseline targeted by this contract crate.
pub const A2A_SPEC_RELEASE: &str = "1.0.1";

/// Preferred HTTP+JSON media type per A2A v1.0.1.
pub const A2A_MEDIA_TYPE: &str = "application/a2a+json";

/// Standard HTTP service parameter headers.
pub const A2A_HEADER_VERSION: &str = "A2A-Version";
pub const A2A_HEADER_EXTENSIONS: &str = "A2A-Extensions";

/// JSON-RPC version string required by A2A JSON-RPC transport.
pub const JSON_RPC_VERSION: &str = "2.0";

/// Official Animus A2A extension URIs and internal relay binding URI.
pub mod extensions {
    pub const GENUI_V1: &str = "https://animus.wiki/extensions/genui/v1";
    pub const GUARDED_APPROVAL_V1: &str = "https://animus.wiki/extensions/guarded-approval/v1";
    pub const OPS_CONTROL_V1: &str = "https://animus.wiki/extensions/ops-control/v1";
    pub const BINDING_RELAY_WS_V1: &str = "https://animus.wiki/bindings/relay-ws/v1";

    pub const MEDIA_TYPE_CARD: &str = "application/vnd.animus.card+json";
    pub const MEDIA_TYPE_UI_TEMPLATE: &str = "application/vnd.animus.ui-template+json";
    pub const MEDIA_TYPE_HTML_WIDGET_REF: &str = "application/vnd.animus.html-widget-ref+json";
    pub const MEDIA_TYPE_APPROVAL_CHALLENGE: &str =
        "application/vnd.animus.approval-challenge+json";
    pub const MEDIA_TYPE_APPROVAL_DECISION: &str = "application/vnd.animus.approval-decision+json";
}

/// Canonical A2A v1.0.1 PascalCase JSON-RPC 2.0 method names.
pub mod methods {
    pub const SEND_MESSAGE: &str = "SendMessage";
    pub const SEND_STREAMING_MESSAGE: &str = "SendStreamingMessage";
    pub const GET_TASK: &str = "GetTask";
    pub const LIST_TASKS: &str = "ListTasks";
    pub const CANCEL_TASK: &str = "CancelTask";
    pub const SUBSCRIBE_TO_TASK: &str = "SubscribeToTask";
    pub const CREATE_TASK_PUSH_NOTIFICATION_CONFIG: &str = "CreateTaskPushNotificationConfig";
    pub const GET_TASK_PUSH_NOTIFICATION_CONFIG: &str = "GetTaskPushNotificationConfig";
    pub const LIST_TASK_PUSH_NOTIFICATION_CONFIGS: &str = "ListTaskPushNotificationConfigs";
    pub const DELETE_TASK_PUSH_NOTIFICATION_CONFIG: &str = "DeleteTaskPushNotificationConfig";
    pub const GET_EXTENDED_AGENT_CARD: &str = "GetExtendedAgentCard";
}

/// Standard A2A v1.0.1 & Animus Relay JSON-RPC error codes.
pub mod error_codes {
    pub const JSON_PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;

    pub const TASK_NOT_FOUND: i32 = -32001;
    pub const TASK_NOT_CANCELABLE: i32 = -32002;
    pub const PUSH_NOTIFICATION_NOT_SUPPORTED: i32 = -32003;
    pub const UNSUPPORTED_OPERATION: i32 = -32004;
    pub const CONTENT_TYPE_NOT_SUPPORTED: i32 = -32005;
    pub const INVALID_AGENT_RESPONSE: i32 = -32006;
    pub const EXTENDED_AGENT_CARD_NOT_CONFIGURED: i32 = -32007;
    pub const EXTENSION_SUPPORT_REQUIRED: i32 = -32008;
    pub const VERSION_NOT_SUPPORTED: i32 = -32009;

    /// Animus Relay extension: target harness is offline (`HTTP 503`).
    pub const HARNESS_OFFLINE: i32 = -32010;
    /// Animus Relay extension: missing or invalid HITL approval (`HTTP 403`).
    pub const APPROVAL_REQUIRED: i32 = -32011;
}

/// Interface binding entry in [`AgentCard::supported_interfaces`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInterface {
    pub url: String,
    /// `"JSONRPC"` | `"HTTP+JSON"` | `"GRPC"` | custom binding URI.
    pub protocol_binding: String,
    /// Must be `"1.0"` (`Major.Minor`).
    pub protocol_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
}

/// Optional provider attribution block on [`AgentCard`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProvider {
    pub organization: String,
    pub url: String,
}

/// Protocol extension advertised inside [`AgentCapabilities::extensions`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentExtension {
    pub uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, serde_json::Value>,
}

/// Capabilities declared on an A2A v1.0.1 [`AgentCard`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_notifications: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_agent_card: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<AgentExtension>,
}

/// ProtoJSON `StringList` wrapper inside [`SecurityRequirement`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StringList {
    #[serde(default)]
    pub list: Vec<String>,
}

/// Security requirement object: `{ "schemes": { "<schemeName>": { "list": ["scope1"] } } }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SecurityRequirement {
    #[serde(default)]
    pub schemes: BTreeMap<String, StringList>,
}

/// Declarative capability unit advertised in [`AgentCard::skills`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security_requirements: Vec<SecurityRequirement>,
}

/// API Key security scheme details (`a2a.proto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeySecurityScheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `"query"` | `"header"` | `"cookie"`.
    pub location: String,
    pub name: String,
}

/// HTTP authentication security scheme details (`a2a.proto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpAuthSecurityScheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub scheme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bearer_format: Option<String>,
}

/// OAuth2 security scheme details (`a2a.proto`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuth2SecurityScheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub flows: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth2_metadata_url: Option<String>,
}

/// OpenID Connect security scheme details (`a2a.proto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenIdConnectSecurityScheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub open_id_connect_url: String,
}

/// Mutual TLS security scheme details (`a2a.proto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MutualTlsSecurityScheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// ProtoJSON `oneof scheme` security scheme wrapper (A2A v1.0.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SecurityScheme {
    #[serde(rename = "apiKeySecurityScheme")]
    ApiKey(ApiKeySecurityScheme),
    #[serde(rename = "httpAuthSecurityScheme")]
    HttpAuth(HttpAuthSecurityScheme),
    #[serde(rename = "oauth2SecurityScheme")]
    OAuth2(OAuth2SecurityScheme),
    #[serde(rename = "openIdConnectSecurityScheme")]
    OpenIdConnect(OpenIdConnectSecurityScheme),
    #[serde(rename = "mtlsSecurityScheme")]
    Mtls(MutualTlsSecurityScheme),
}

/// RFC 7515 JWS detached signature entry on [`AgentCard::signatures`] (RFC 8785 JCS payload).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCardSignature {
    pub protected: String,
    pub signature: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<BTreeMap<String, serde_json::Value>>,
}

/// Google A2A v1.0.1 discovery document served at `/.well-known/agent-card.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCard {
    pub name: String,
    pub description: String,
    pub supported_interfaces: Vec<AgentInterface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<AgentProvider>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    pub capabilities: AgentCapabilities,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub security_schemes: BTreeMap<String, SecurityScheme>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security_requirements: Vec<SecurityRequirement>,
    pub default_input_modes: Vec<String>,
    pub default_output_modes: Vec<String>,
    pub skills: Vec<AgentSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<AgentCardSignature>,
}

/// Google A2A v1.0.1 `TaskState` enum — ProtoJSON `SCREAMING_SNAKE_CASE` (ADR-001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskState {
    #[serde(rename = "TASK_STATE_UNSPECIFIED")]
    Unspecified,
    #[serde(rename = "TASK_STATE_SUBMITTED")]
    Submitted,
    #[serde(rename = "TASK_STATE_WORKING")]
    Working,
    #[serde(rename = "TASK_STATE_COMPLETED")]
    Completed,
    #[serde(rename = "TASK_STATE_FAILED")]
    Failed,
    #[serde(rename = "TASK_STATE_CANCELED")]
    Canceled,
    #[serde(rename = "TASK_STATE_INPUT_REQUIRED")]
    InputRequired,
    #[serde(rename = "TASK_STATE_REJECTED")]
    Rejected,
    #[serde(rename = "TASK_STATE_AUTH_REQUIRED")]
    AuthRequired,
}

impl TaskState {
    /// Returns `true` for terminal task states (`COMPLETED`, `FAILED`, `CANCELED`, `REJECTED`).
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Canceled | Self::Rejected
        )
    }

    /// Returns `true` for resumable interrupted states (`INPUT_REQUIRED`, `AUTH_REQUIRED`).
    pub const fn is_interrupted(self) -> bool {
        matches!(self, Self::InputRequired | Self::AuthRequired)
    }
}

/// Google A2A v1.0.1 `Role` enum — ProtoJSON `SCREAMING_SNAKE_CASE` (ADR-001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    #[serde(rename = "ROLE_UNSPECIFIED")]
    Unspecified,
    #[serde(rename = "ROLE_USER")]
    User,
    #[serde(rename = "ROLE_AGENT")]
    Agent,
}

/// Backwards-friendly alias for [`Role`].
pub type MessageRole = Role;

/// ProtoJSON `oneof content` for unified flat [`Part`] (NO `kind` field in A2A v1.0.1!).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartContent {
    Text(String),
    /// Standard base64-encoded inline binary bytes per ProtoJSON.
    Raw(String),
    /// External URI reference.
    Url(String),
    /// Arbitrary structured JSON payload.
    Data(serde_json::Value),
}

/// Unified flat A2A v1.0.1 `Part` (`{"text":"...","mediaType":"text/plain"}`, zero `kind` field).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    #[serde(flatten)]
    pub content: PartContent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
}

impl Part {
    /// Creates a plain-text [`Part`].
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: PartContent::Text(text.into()),
            metadata: None,
            filename: None,
            media_type: Some("text/plain".to_string()),
        }
    }

    /// Creates a structured JSON [`Part`] with an explicit media type.
    pub fn data(data: serde_json::Value, media_type: impl Into<String>) -> Self {
        Self {
            content: PartContent::Data(data),
            metadata: None,
            filename: None,
            media_type: Some(media_type.into()),
        }
    }

    /// Creates a URI-referenced file [`Part`].
    pub fn url(
        url: impl Into<String>,
        filename: Option<String>,
        media_type: Option<String>,
    ) -> Self {
        Self {
            content: PartContent::Url(url.into()),
            metadata: None,
            filename,
            media_type,
        }
    }

    /// Creates an inline base64 binary [`Part`].
    pub fn raw(
        raw_base64: impl Into<String>,
        filename: Option<String>,
        media_type: Option<String>,
    ) -> Self {
        Self {
            content: PartContent::Raw(raw_base64.into()),
            metadata: None,
            filename,
            media_type,
        }
    }
}

/// Turn message exchanged in A2A v1.0.1 (`a2a.proto`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub role: Role,
    pub parts: Vec<Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reference_task_ids: Vec<String>,
}

/// Current state snapshot of an A2A [`Task`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStatus {
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<DateTime<Utc>>,
}

/// Output artifact emitted by an A2A v1.0.1 [`Task`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub artifact_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub parts: Vec<Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
}

/// Stateful Google A2A v1.0.1 execution unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<String>,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Artifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
}

/// Flattened push notification configuration (`a2a.proto` v1.0.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPushNotificationConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authentication: Option<PushAuthenticationInfo>,
}

/// Authentication metadata for webhook push notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushAuthenticationInfo {
    pub scheme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<String>,
}

/// Request options for `SendMessage` and `SendStreamingMessage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageConfiguration {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_output_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_push_notification_config: Option<TaskPushNotificationConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_length: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_immediately: Option<bool>,
}

/// Params object for `SendMessage` / `SendStreamingMessage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    pub message: Message,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<SendMessageConfiguration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
}

/// Non-streaming `SendMessage` response (`oneof`: `{task}` or `{message}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SendMessageResponse {
    Task(Task),
    Message(Message),
}

/// Status update event inside [`StreamResponse::StatusUpdate`] (NO `final` field in v1.0.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStatusUpdateEvent {
    pub task_id: String,
    pub context_id: String,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
}

/// Artifact update event inside [`StreamResponse::ArtifactUpdate`] (NO `index` field in `a2a.proto`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskArtifactUpdateEvent {
    pub task_id: String,
    pub context_id: String,
    pub artifact: Artifact,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_chunk: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, serde_json::Value>>,
}

/// Outer-key discriminated A2A v1.0.1 streaming frame (`oneof payload`, zero `kind` field).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StreamResponse {
    Task(Task),
    Message(Message),
    StatusUpdate(TaskStatusUpdateEvent),
    ArtifactUpdate(TaskArtifactUpdateEvent),
}

/// `google.rpc.ErrorInfo` structured error detail per A2A v1.0.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct A2aErrorInfo {
    #[serde(rename = "@type")]
    pub type_url: String,
    pub reason: String,
    pub domain: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl A2aErrorInfo {
    /// Creates a standard `google.rpc.ErrorInfo` detail entry.
    pub fn new(reason: impl Into<String>, domain: impl Into<String>) -> Self {
        Self {
            type_url: "type.googleapis.com/google.rpc.ErrorInfo".to_string(),
            reason: reason.into(),
            domain: domain.into(),
            metadata: BTreeMap::new(),
        }
    }
}

/// Structured transport-neutral A2A error carried over [`RelayFrame`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2aStructuredError {
    pub code: i32,
    pub http_status: u16,
    pub status: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<A2aErrorInfo>,
}

/// JSON-RPC 2.0 request/response identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonRpcId {
    String(String),
    Number(i64),
    Null,
}

/// Standard JSON-RPC 2.0 request envelope for A2A v1.0.1 methods.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<JsonRpcId>,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

impl JsonRpcRequest {
    /// Builds a JSON-RPC 2.0 request with explicit ID and optional params.
    pub fn new(
        id: JsonRpcId,
        method: impl Into<String>,
        params: Option<serde_json::Value>,
    ) -> Self {
        Self {
            jsonrpc: JSON_RPC_VERSION.to_string(),
            id: Some(id),
            method: method.into(),
            params,
        }
    }
}

/// Standard JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// Standard JSON-RPC 2.0 response envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: JsonRpcId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// Builds a successful JSON-RPC 2.0 response.
    pub fn ok(id: JsonRpcId, result: serde_json::Value) -> Self {
        Self {
            jsonrpc: JSON_RPC_VERSION.to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Builds an error JSON-RPC 2.0 response.
    pub fn err(id: JsonRpcId, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSON_RPC_VERSION.to_string(),
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
                data: None,
            }),
        }
    }
}

/// Guarded HITL approval challenge carried inside `TASK_STATE_INPUT_REQUIRED`
/// (`https://animus.wiki/extensions/guarded-approval/v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_agent_card() -> AgentCard {
        AgentCard {
            name: "Animus Harness (dev)".to_string(),
            description: "Self-evolving ACP + Generative UI harness".to_string(),
            supported_interfaces: vec![
                AgentInterface {
                    url: "https://app.animus.wiki/a2a/dev-1".to_string(),
                    protocol_binding: "JSONRPC".to_string(),
                    protocol_version: A2A_WIRE_VERSION.to_string(),
                    tenant: Some("dev-1".to_string()),
                },
                AgentInterface {
                    url: "https://app.animus.wiki/a2a/dev-1".to_string(),
                    protocol_binding: "HTTP+JSON".to_string(),
                    protocol_version: A2A_WIRE_VERSION.to_string(),
                    tenant: Some("dev-1".to_string()),
                },
            ],
            provider: Some(AgentProvider {
                organization: "Animus Open Source".to_string(),
                url: "https://animus.wiki".to_string(),
            }),
            version: "0.1.0".to_string(),
            documentation_url: Some("https://animus.wiki/docs/a2a".to_string()),
            icon_url: None,
            capabilities: AgentCapabilities {
                streaming: Some(true),
                push_notifications: Some(false),
                extended_agent_card: Some(true),
                extensions: vec![AgentExtension {
                    uri: extensions::GENUI_V1.to_string(),
                    description: Some("Tier 1/2 GenUI".to_string()),
                    required: false,
                    params: BTreeMap::new(),
                }],
            },
            security_schemes: BTreeMap::from([(
                "animusBearer".to_string(),
                SecurityScheme::HttpAuth(HttpAuthSecurityScheme {
                    description: Some("Ed25519 JWT or Cloudflare Access".to_string()),
                    scheme: "Bearer".to_string(),
                    bearer_format: Some("JWT".to_string()),
                }),
            )]),
            security_requirements: vec![SecurityRequirement {
                schemes: BTreeMap::from([(
                    "animusBearer".to_string(),
                    StringList {
                        list: vec!["a2a:invoke".to_string()],
                    },
                )]),
            }],
            default_input_modes: vec!["text/plain".to_string(), "application/json".to_string()],
            default_output_modes: vec![
                "text/plain".to_string(),
                extensions::MEDIA_TYPE_CARD.to_string(),
            ],
            skills: vec![AgentSkill {
                id: "coding-session".to_string(),
                name: "ACP Coding Session".to_string(),
                description: "Executes tasks via isolated ACP".to_string(),
                tags: vec!["acp".to_string(), "genui".to_string()],
                examples: Vec::new(),
                input_modes: Vec::new(),
                output_modes: Vec::new(),
                security_requirements: Vec::new(),
            }],
            signatures: Vec::new(),
        }
    }

    #[test]
    fn a2a_v1_0_1_wire_format_conforms_to_protojson() {
        let part = Part::text("Approve guarded patch?");
        let part_json = serde_json::to_string(&part).unwrap();
        assert!(part_json.contains("\"text\":\"Approve guarded patch?\""));
        assert!(!part_json.contains("\"kind\""));

        let data_part = Part::data(
            serde_json::json!({"schema_version": "1.0"}),
            extensions::MEDIA_TYPE_CARD,
        );
        let data_json = serde_json::to_string(&data_part).unwrap();
        assert!(data_json.contains("\"data\":"));
        assert!(data_json.contains("\"mediaType\":\"application/vnd.animus.card+json\""));
        assert!(!data_json.contains("\"kind\""));

        let task = Task {
            id: "task-42".to_string(),
            context_id: Some("ctx-7".to_string()),
            status: TaskStatus {
                state: TaskState::InputRequired,
                message: Some(Message {
                    message_id: "msg-1".to_string(),
                    context_id: Some("ctx-7".to_string()),
                    task_id: Some("task-42".to_string()),
                    role: Role::Agent,
                    parts: vec![part, data_part],
                    metadata: None,
                    extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
                    reference_task_ids: Vec::new(),
                }),
                timestamp: Some(Utc::now()),
            },
            artifacts: vec![Artifact {
                artifact_id: "art-1".to_string(),
                name: Some("summary-card".to_string()),
                description: None,
                parts: vec![Part::url(
                    "https://app.animus.wiki/api/v1/artifacts/ui-1",
                    Some("widget.html".to_string()),
                    Some("text/html".to_string()),
                )],
                metadata: None,
                extensions: vec![extensions::GENUI_V1.to_string()],
            }],
            history: Vec::new(),
            metadata: None,
        };

        assert!(task.status.state.is_interrupted());
        assert!(!task.status.state.is_terminal());
        assert!(TaskState::Canceled.is_terminal());

        let task_json = serde_json::to_string(&task).unwrap();
        assert!(task_json.contains("\"TASK_STATE_INPUT_REQUIRED\""));
        assert!(task_json.contains("\"ROLE_AGENT\""));
        let decoded_task: Task = serde_json::from_str(&task_json).unwrap();
        assert_eq!(task, decoded_task);

        let stream_ev = StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: "task-42".to_string(),
            context_id: "ctx-7".to_string(),
            status: task.status.clone(),
            metadata: None,
        });
        let ev_json = serde_json::to_string(&stream_ev).unwrap();
        assert!(ev_json.starts_with("{\"statusUpdate\":"));
        assert!(!ev_json.contains("\"final\""));
        let decoded_ev: StreamResponse = serde_json::from_str(&ev_json).unwrap();
        assert_eq!(stream_ev, decoded_ev);
    }

    #[test]
    fn agent_card_and_relay_envelope_roundtrip() {
        let card = sample_agent_card();
        let card_json = serde_json::to_string(&card).unwrap();
        assert!(card_json.contains("\"supportedInterfaces\""));
        assert!(card_json.contains("\"httpAuthSecurityScheme\""));
        assert!(card_json.contains("\"protocolVersion\":\"1.0\""));

        let verify = RelayEnvelope::v1(RelayFrame::AuthVerify {
            harness_id: "dev-1".to_string(),
            channel: Channel::Dev,
            key_id: "kid-1".to_string(),
            ts: 1_796_290_000_000,
            sig: "base64url-sig".to_string(),
            agent_card: Box::new(card),
        });
        let encoded = serde_json::to_string(&verify).unwrap();
        assert!(encoded.contains("\"v\":1"));
        assert!(encoded.contains("\"type\":\"auth.verify\""));
        let decoded: RelayEnvelope = serde_json::from_str(&encoded).unwrap();
        assert_eq!(verify, decoded);

        let req = RelayEnvelope::v1(RelayFrame::A2aRequest {
            stream_id: "stream-1".to_string(),
            traceparent: None,
            caller: RelayCaller {
                kind: "console_ws".to_string(),
                id: "user-sub".to_string(),
                scopes: vec!["a2a:invoke".to_string()],
                auth_iat: Some(1_796_290_000),
            },
            a2a_version: A2A_WIRE_VERSION.to_string(),
            a2a_extensions: vec![extensions::GENUI_V1.to_string()],
            method: methods::SEND_STREAMING_MESSAGE.to_string(),
            params: serde_json::json!({}),
            streaming: true,
        });
        let req_json = serde_json::to_string(&req).unwrap();
        assert!(req_json.contains("\"type\":\"a2a.request\""));
        assert!(req_json.contains("\"SendStreamingMessage\""));
        let decoded_req: RelayEnvelope = serde_json::from_str(&req_json).unwrap();
        assert_eq!(req, decoded_req);
    }

    #[test]
    fn json_rpc_pascal_case_methods_and_error_info() {
        let rpc = JsonRpcRequest::new(
            JsonRpcId::String("rpc-1".to_string()),
            methods::SEND_MESSAGE,
            Some(serde_json::json!({"tenant": "dev-1"})),
        );
        assert_eq!(rpc.jsonrpc, "2.0");
        assert_eq!(rpc.method, "SendMessage");

        let info = A2aErrorInfo::new("HARNESS_OFFLINE", "animus.wiki");
        let info_json = serde_json::to_string(&info).unwrap();
        assert!(info_json.contains("\"@type\":\"type.googleapis.com/google.rpc.ErrorInfo\""));

        let err = JsonRpcResponse::err(
            JsonRpcId::String("rpc-1".to_string()),
            error_codes::HARNESS_OFFLINE,
            "Target harness offline",
        );
        assert_eq!(err.error.unwrap().code, -32010);
    }
}
