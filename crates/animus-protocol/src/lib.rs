//! Shared protocol contracts for the Animus ecosystem.
//!
//! All Rust crates, Go desktop clients, and Web/Cloudflare Relay components
//! align against the schemas defined in this crate:
//! - [`channel`]: Deterministic `dev` / `stable` isolation paths, ports, bundle IDs, and services.
//! - [`config`]: Out-of-repo profile, external memory provider, A2A relay, and Varlock proxy config.
//! - [`genui`]: Tier 1 declarative `CardSchema`, Tier 2 `Tier2Widget`, and trajectory-safe `UiArtifactRef`.
//! - [`a2a`]: Google A2A v1.0.1 (`A2A-Version: 1.0`, ProtoJSON) Agent Card, Task/Message/Part/Artifact,
//!   StreamResponse, JSON-RPC 2.0, and outbound `RelayEnvelope`/`RelayFrame`.
//! - [`harness`]: Harness² `c1..c8` gene evolution, approval lanes, 5-field rework, 3-field learning edge,
//!   FreeHand `ContextMeter`, and streaming `DaemonStreamEvent`.

pub mod a2a;
pub mod channel;
pub mod config;
pub mod error;
pub mod genui;
pub mod harness;

pub use a2a::{
    A2aErrorInfo, A2aStructuredError, AgentCapabilities, AgentCard, AgentCardSignature,
    AgentExtension, AgentInterface, AgentProvider, AgentSkill, ApiKeySecurityScheme,
    ApprovalChallenge, Artifact, HarnessHealth, HttpAuthSecurityScheme, JsonRpcError, JsonRpcId,
    JsonRpcRequest, JsonRpcResponse, Message, MessageRole, MutualTlsSecurityScheme,
    OAuth2SecurityScheme, OpenIdConnectSecurityScheme, Part, PartContent, PushAuthenticationInfo,
    RelayCaller, RelayEnvelope, RelayFrame, Role, SecurityRequirement, SecurityScheme,
    SendMessageConfiguration, SendMessageRequest, SendMessageResponse, StreamResponse, StringList,
    Task, TaskArtifactUpdateEvent, TaskPushNotificationConfig, TaskState, TaskStatus,
    TaskStatusUpdateEvent, A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION, A2A_MEDIA_TYPE,
    A2A_SPEC_RELEASE, A2A_WIRE_VERSION, AGENT_CARD_WELL_KNOWN_PATH,
};
pub use channel::{Channel, ChannelSpec, ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR};
pub use config::{
    A2aRelayConfig, AcpConfig, ChannelConfig, DaemonConfig, EvolutionConfig, GenUiConfig,
    McpPlaneConfig, MemoryConfig, MemoryProviderConfig, MemoryProviderKind, ProfileConfig,
    SecurityConfig, VarlockProxyConfig, VarlockRoute,
};
pub use error::ProtocolError;
pub use genui::{
    validate_tier2_html, ActionButton, ActionStyle, CardBlock, CardSchema, DagNodeView,
    DiffFileSummary, GenUiMode, KpiItem, KpiTone, RenderUiPayload, Severity, Tier2Widget,
    UiArtifactKind, UiArtifactRef,
};
pub use harness::{
    ApprovalLane, AttributionVerdict, ContextMeter, DaemonStreamEvent, DagNodeKind, DagNodeState,
    EvolutionProposal, GeneComponent, LearningEdge, UnitReworkTicket, MAX_UNIT_REWORK_ROUNDS,
};
