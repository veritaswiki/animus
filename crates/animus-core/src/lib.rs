//! Core runtime engines for Animus:
#![forbid(unsafe_code)]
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

use std::path::{Path, PathBuf};

use animus_protocol::{Channel, ChannelSpec, ProfileConfig, ProtocolError};
use serde::{Deserialize, Serialize};

pub use error::CoreError;

/// Unified result returned by [`CoreRuntime::rollback_atomic`] across both `animus-daemon`
/// (`ops.rollback`) and `animus` CLI (`animus rollback`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtomicRollbackReport {
    pub channel: Channel,
    pub gene_rollback: Option<gene_store::GeneRollbackResult>,
    pub gene_skipped_reason: Option<String>,
    pub config_restored_from: Option<PathBuf>,
    pub config_skipped_reason: Option<String>,
}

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

    /// Constructs a validated [`CoreRuntime`] from an explicit [`ChannelSpec`] and
    /// [`ProfileConfig`], enforcing out-of-repo profile isolation.
    pub fn from_parts(spec: ChannelSpec, config: ProfileConfig) -> Result<Self, CoreError> {
        config.validate()?;
        profile::ensure_outside_repo(&spec.profile_dir, None)?;
        Ok(Self { spec, config })
    }

    /// Loads an out-of-repo profile from disk (or channel-isolated defaults) using strict
    /// cross-channel and out-of-repo boundaries.
    pub fn load_out_of_repo(
        home_dir: impl AsRef<Path>,
        opts: &profile::ProfileResolveOptions,
    ) -> Result<Self, CoreError> {
        Self::load_with_config_path(home_dir, opts, None)
    }

    /// Loads an out-of-repo profile using an optional explicit config file path, strictly enforcing
    /// cross-channel isolation, out-of-repo boundaries, and `config.channel.mode == spec.channel`.
    pub fn load_with_config_path(
        home_dir: impl AsRef<Path>,
        opts: &profile::ProfileResolveOptions,
        explicit_config: Option<&Path>,
    ) -> Result<Self, CoreError> {
        let spec = profile::resolve_channel_spec(home_dir, opts)?;
        let loaded = match explicit_config {
            Some(path) => profile::load_profile_from_path(&spec, path)?,
            None => profile::load_profile_or_default(&spec)?,
        };
        Ok(Self {
            spec: loaded.spec,
            config: loaded.config,
        })
    }

    /// Computes the rolling revert rate (`0.0..=1.0`) from this profile's [`evolution::EvolutionEngine`].
    pub fn revert_rate(&self, window_size: usize) -> Result<f64, CoreError> {
        let report = self
            .open_evolution_engine()?
            .revert_telemetry_report(window_size)?;
        Ok(report.revert_rate)
    }

    /// Executes an atomic channel-scoped rollback across the Harness² CAS [`gene_store::GeneStore`]
    /// and/or `<profile_dir>/backups/config-*.toml` snapshots.
    ///
    /// Fails closed with [`CoreError::RollbackUnavailable`] if neither target can be restored.
    pub fn rollback_atomic(
        &self,
        target_hash: Option<&str>,
        config_backup: Option<&str>,
        config_only: bool,
        genes_only: bool,
    ) -> Result<AtomicRollbackReport, CoreError> {
        let want_genes = !config_only;
        let want_config = !genes_only;

        let mut gene_rollback = None;
        let mut gene_skipped_reason = None;
        if want_genes {
            let store = self.open_gene_store()?;
            match store.rollback(target_hash) {
                Ok(res) => gene_rollback = Some(res),
                Err(err) => {
                    if genes_only || target_hash.is_some() {
                        return Err(err);
                    }
                    gene_skipped_reason = Some(err.to_string());
                }
            }
        }

        let mut config_restored_from = None;
        let mut config_skipped_reason = None;
        if want_config {
            let cfg_res = match config_backup {
                Some(name) => profile::rollback_config_by_name(&self.spec, name),
                None => profile::rollback_latest_config(&self.spec),
            };
            match cfg_res {
                Ok(path) => config_restored_from = Some(path),
                Err(err) => {
                    if config_only || config_backup.is_some() {
                        return Err(err);
                    }
                    config_skipped_reason = Some(err.to_string());
                }
            }
        }

        if gene_rollback.is_none() && config_restored_from.is_none() {
            return Err(CoreError::RollbackUnavailable(format!(
                "rollback unavailable for channel '{}' (genes: {}; config: {})",
                self.spec.channel,
                gene_skipped_reason.as_deref().unwrap_or("skipped"),
                config_skipped_reason.as_deref().unwrap_or("skipped"),
            )));
        }

        Ok(AtomicRollbackReport {
            channel: self.spec.channel,
            gene_rollback,
            gene_skipped_reason,
            config_restored_from,
            config_skipped_reason,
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
