#![forbid(unsafe_code)]

pub mod auth;
pub mod client;
pub mod config;
pub mod error;
pub mod headless;
pub mod protocol;
pub mod providers;
pub mod transcript;
pub mod transport;
mod wire;

pub use auth::{build_effective_search_path, fallback_binary_dirs, inspect_gemini_auth_state};
pub use client::{
    sync_permission_handler, AcpClient, AcpPromptOutcome, AcpWarmPool, AsyncPermissionHandler,
    PermissionFuture, PermissionHandler, MAX_PROMPT_UPDATES,
};
pub use config::{assert_no_agent_flag, scrub_environment, AcpLaunchSpec, AcpProcessConfig};
pub use error::AcpError;
pub use headless::{
    CommandExecutor, CommandOutput, HeadlessEvalRequest, HeadlessEvalResult, HeadlessEvalRunner,
    HeadlessUsage, TokioCommandExecutor,
};
#[cfg(any(test, feature = "test-support"))]
pub use headless::{MockCommandExecutor, RecordedInvocation};
pub use protocol::{
    AcpAgentCapabilities, AcpAgentInfo, AcpClientInfo, AcpContentBlock, AcpEmbeddedResource,
    AcpEnvPair, AcpHttpHeader, AcpInitializeParams, AcpInitializeResult, AcpMcpCapabilities,
    AcpMcpServerSpec, AcpPermissionDecision, AcpSessionNewResult, AcpSessionPromptResult,
    AcpSessionUpdate, AcpSessionUpdateEvent, AntigravityMetaCapabilities,
    AntigravitySystemPromptCapability, SessionNewRequest, DEFAULT_SYSTEM_PROMPT_APPEND,
};
pub use providers::{
    discover_local_agents, discover_local_agents_with_path, resolve_provider_binary,
    sanitize_version_output, validate_provider_args, AcpProviderRegistry, AcpProviderSpec,
    ProviderRouteDecision, ENV_ANIMUS_ACP_PROVIDER,
};
pub use transcript::{TranscriptEntry, TranscriptReader, TranscriptSummary, TranscriptToolCall};
pub use transport::{AcpTransport, AcpTransportFactory, StdioAcpTransport, StdioTransportFactory};
#[cfg(any(test, feature = "test-support"))]
pub use transport::{MockAcpTransport, MockResponder, MockTransportFactory};

#[cfg(test)]
mod tests;
