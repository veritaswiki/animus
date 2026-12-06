//! Multi-ACP provider specification registry, safe argument guardrail, routing policy,
//! and non-invasive local ACP binary discovery.
//!
//! Enforces the hard Antigravity safety invariant at both compile time and runtime:
//! `AcpProviderKind::Antigravity` unconditionally rejects custom agent CLI flags.

mod discovery;
mod registry;
mod spec;

#[cfg(test)]
mod providers_test;

pub use discovery::{
    discover_local_agents, discover_local_agents_with_path, resolve_provider_binary,
    sanitize_version_output,
};
pub use registry::{AcpProviderRegistry, ProviderRouteDecision};
pub use spec::{validate_provider_args, AcpProviderSpec, ENV_ANIMUS_ACP_PROVIDER};
