//! Hot-swappable [`MemoryProvider`] SPI, zero-dependency Layer 1 [`SessionFrameProvider`]
//! fallback, lock-free [`MemoryRouter`] (`ArcSwap` + circuit breaker), and external HTTP
//! memory adapter (zero hardcoded endpoints, zero retired dialects).

mod http_provider;
mod norma_client;
mod norma_provider;
mod router;
mod session_frame;
mod spi;

#[cfg(test)]
mod memory_test;
#[cfg(test)]
mod norma_test;

pub use http_provider::{HttpMemoryDialect, HttpMemoryProvider};
pub use norma_provider::{NormaMemoryProvider, NormaProviderConfig};
pub use router::{ActiveMemoryBinding, MemoryRouter, MemoryRouterConfig};
pub use session_frame::{SessionFrameProvider, WORKING_CONTEXT_REF_URI};
pub use spi::{
    format_experience_record, redact_write_candidate, validate_writeback_gate, CompiledMemoryFrame,
    MemoryCapabilities, MemoryCompileInput, MemoryDerefBundle, MemoryDerefInput,
    MemoryFeedbackInput, MemoryFeedbackVerdict, MemoryProvider, MemoryProviderHealth, MemoryQuery,
    MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome, DEFAULT_SESSION_FRAME_MAX_BYTES,
    MAX_DEREF_BYTES,
};
