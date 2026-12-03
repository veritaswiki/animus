//! Core runtime engines for Animus:
//! - [`profile`]: Out-of-repo personal profile loader, `0700`/`0600` initializer, and rollback
//! - [`gene_store`]: Harness² `c1..c8` SHA-256 CAS tree store, static validator, `autotrigger`,
//!   `<= 3 KB` always-on hot compiler with one-in-one-out guard, and atomic rollback
//! - [`evolution`]: Dual-speed self-evolution engine (fast traces, Guarded proposals with
//!   `Kill Date`, causal attribution gate, `RevertTelemetry` step-down, `Polish & Prune`, `IMPOSSIBLE.md`)
//! - [`context`]: FreeHand four-track context engine (`.animus/working_context.md`, isolated CAS
//!   trace, append-only human `journal.jsonl`, trust gate, progressive skills, spill+truncate, meter)
//! - [`dag`]: Heterogeneous DAG scheduler (`CodeNode` + `AgentNode`), 5-field single-unit rework
//!   + 3-round circuit breaker, three-lane blast-radius policy, and 3-field `LearningEdge`
//! - [`secret_proxy`]: Varlock `@secret:<name>` proxy, `SCRUB_ENV`, allowlist signing, response
//!   redaction, and HITL escalation
//! - [`mcp_gateway`]: FreeHand Data-Plane `0600` UDS zero-schema-tax MCP registry and gateway
//! - [`memory`]: Pluggable `MemoryProvider` async trait, external HTTP adapter, and `NO_ENTRY` +
//!   `LearningEdge` writeback gate

pub mod context;
pub mod dag;
pub mod error;
pub mod evolution;
pub mod fs_util;
pub mod gene_store;
pub mod mcp_gateway;
pub mod memory;
pub mod profile;
pub mod secret_proxy;

use std::path::Path;

use animus_protocol::{Channel, ChannelSpec, ProfileConfig, ProtocolError};

pub use error::CoreError;

/// Runtime bootstrap container holding validated configuration and isolated channel paths.
#[derive(Debug, Clone)]
pub struct CoreRuntime {
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
}

impl CoreRuntime {
    /// Initializes a validated [`CoreRuntime`] for the given channel and home directory.
    pub fn bootstrap(
        channel: Channel,
        home_dir: impl AsRef<Path>,
        config: ProfileConfig,
    ) -> Result<Self, ProtocolError> {
        config.validate()?;
        let spec = channel.spec(home_dir);
        Ok(Self { spec, config })
    }

    /// Loads an out-of-repo profile from disk (or channel-isolated defaults) using strict
    /// cross-channel and out-of-repo boundaries.
    pub fn load_out_of_repo(
        home_dir: impl AsRef<Path>,
        opts: &profile::ProfileResolveOptions,
    ) -> Result<Self, CoreError> {
        let spec = profile::resolve_channel_spec(home_dir, opts)?;
        let loaded = profile::load_profile_or_default(&spec)?;
        Ok(Self {
            spec: loaded.spec,
            config: loaded.config,
        })
    }

    /// Opens this runtime's channel-isolated Harness² CAS [`gene_store::GeneStore`].
    pub fn open_gene_store(&self) -> Result<gene_store::GeneStore, CoreError> {
        gene_store::GeneStore::open(&self.spec.cas_dir)
    }

    /// Opens this runtime's channel-isolated [`evolution::EvolutionEngine`].
    pub fn open_evolution_engine(&self) -> Result<evolution::EvolutionEngine, CoreError> {
        evolution::EvolutionEngine::open(
            profile::evolution_dir_for(&self.spec),
            self.config.evolution.clone(),
        )
    }

    /// Opens this runtime's physically out-of-workspace [`context::OutOfBandTraceStore`].
    pub fn open_trace_store(
        &self,
        workspace_root: Option<&Path>,
    ) -> Result<context::OutOfBandTraceStore, CoreError> {
        context::OutOfBandTraceStore::open_isolated(&self.spec.traces_dir, workspace_root)
    }

    /// Loads this runtime's out-of-repo [`secret_proxy::SecretStore`].
    pub fn open_secret_store(
        &self,
        allow_env_fallback: bool,
    ) -> Result<secret_proxy::SecretStore, CoreError> {
        secret_proxy::SecretStore::from_vault_file(
            profile::vault_file_for(&self.spec),
            allow_env_fallback,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn bootstraps_isolated_runtime() {
        let rt = CoreRuntime::bootstrap(
            Channel::Dev,
            Path::new("/tmp/animus-core-test"),
            ProfileConfig::default(),
        )
        .expect("default config should bootstrap cleanly");
        assert_eq!(rt.spec.channel, Channel::Dev);
        assert_eq!(rt.spec.http_port, 17421);
    }
}
