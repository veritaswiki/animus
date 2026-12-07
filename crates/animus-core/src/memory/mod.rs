mod external_memory_client;
mod external_memory_provider;
mod http_provider;
mod router;
mod session_frame;
mod spi;

#[cfg(test)]
mod external_memory_test;
#[cfg(test)]
mod memory_test;

pub use external_memory_provider::{ExternalMemoryProvider, ExternalMemoryProviderConfig};
pub use http_provider::{HttpMemoryDialect, HttpMemoryProvider};
pub use router::{ActiveMemoryBinding, MemoryRouter, MemoryRouterConfig};
pub use session_frame::{SessionFrameProvider, WORKING_CONTEXT_REF_URI};
pub use spi::{
    format_experience_record, redact_write_candidate, validate_writeback_gate, CompiledMemoryFrame,
    MemoryCapabilities, MemoryCompileInput, MemoryDerefBundle, MemoryDerefInput,
    MemoryFeedbackInput, MemoryFeedbackVerdict, MemoryProvider, MemoryProviderHealth, MemoryQuery,
    MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome, DEFAULT_SESSION_FRAME_MAX_BYTES,
    MAX_DEREF_BYTES,
};
