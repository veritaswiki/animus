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

mod agent_card;
mod jsonrpc;
mod push_auth;
mod relay;
mod scheme_ext;
pub use scheme_ext::{ApiKeySecurityScheme, SecurityScheme};
mod types;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::Utc;

    use crate::channel::Channel;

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

pub use agent_card::{
    AgentCapabilities, AgentCard, AgentCardSignature, AgentExtension, AgentInterface,
    AgentProvider, AgentSkill, HttpAuthSecurityScheme, MutualTlsSecurityScheme,
    OAuth2SecurityScheme, OpenIdConnectSecurityScheme, SecurityRequirement, StringList,
};
pub use jsonrpc::{
    A2aErrorInfo, A2aStructuredError, JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse,
};
pub use relay::{
    ApprovalChallenge, HarnessHealth, HubApprovalAttestation, HubApprovalAttestationPayload,
    RelayCaller, RelayEnvelope, RelayFrame,
};
pub use types::{
    Artifact, Message, MessageRole, Part, PartContent, PushAuthenticationInfo, Role,
    SendMessageConfiguration, SendMessageRequest, SendMessageResponse, StreamResponse, Task,
    TaskArtifactUpdateEvent, TaskPushNotificationConfig, TaskState, TaskStatus,
    TaskStatusUpdateEvent,
};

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
