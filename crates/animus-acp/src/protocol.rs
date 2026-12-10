mod initialize;
mod session;
mod updates;

#[cfg(test)]
mod protocol_test;

pub use initialize::{
    AcpAgentCapabilities, AcpAgentInfo, AcpClientInfo, AcpInitializeParams, AcpInitializeResult,
    AcpMcpCapabilities, AntigravityMetaCapabilities, AntigravitySystemPromptCapability,
};
pub use session::{
    AcpContentBlock, AcpEmbeddedResource, AcpEnvPair, AcpHttpHeader, AcpMcpServerSpec,
    AcpPermissionDecision, AcpSessionNewResult, AcpSessionPromptResult, SessionNewRequest,
    DEFAULT_SYSTEM_PROMPT_APPEND,
};
pub use updates::{AcpSessionUpdate, AcpSessionUpdateEvent};
