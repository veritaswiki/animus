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
//! - [`ai_memory`]: AI-native 4-layer cognitive memory fabric (Hot Working Attention Frame
//!   compiler, Episodic Causal Graph, Progressive L0/L1/L2 Skill Index, Federated Gated Bridge)
//! - [`self_improve`]: Autonomous self-critique scanner, isolated worktree patching, 4-layer
//!   verification gates, self-PR publication, and post-reload watchdog auto-revert
//! - [`noema`]: Animus Polycentric Field Root identity, offline recursive lineage delegation,
//!   Animus Sovereign Cipher (`noema-cipher/v1` / NSRP) double-ratchet E2EE, and encrypted cognitive checkpoints

pub mod ai_memory;
pub mod context;
pub mod dag;
pub mod error;
pub mod evolution;
pub mod fs_util;
pub mod gene_store;
pub mod identity;
pub mod mcp_gateway;
pub mod memory;
pub mod noema;
pub mod profile;
pub mod resilience;
pub mod secret_proxy;
pub mod self_improve;

use std::path::{Path, PathBuf};

use animus_protocol::{
    AiMemoryFrame, Channel, ChannelSpec, GeneComponent, MemoryDecayReport, MemoryDecayRequest,
    MemoryGraphResponse, ProfileConfig, ProtocolError, SelfCritiqueDefect, SelfImproveRequest,
    SelfImproveResponse, SelfPrRun, SkillIndexEntry,
};
use serde::{Deserialize, Serialize};

pub use error::CoreError;

/// Explicit scope for atomic rollbacks (eliminates invalid `(config_only=true, genes_only=true)` state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RollbackScope {
    All,
    ConfigOnly,
    GenesOnly,
}

impl RollbackScope {
    /// Converts legacy boolean flags to an explicit [`RollbackScope`], rejecting contradictory flags.
    pub fn from_flags(config_only: bool, genes_only: bool) -> Result<Self, CoreError> {
        match (config_only, genes_only) {
            (false, false) => Ok(Self::All),
            (true, false) => Ok(Self::ConfigOnly),
            (false, true) => Ok(Self::GenesOnly),
            (true, true) => Err(CoreError::ValidationFailed(vec![
                "config_only and genes_only cannot both be true".to_string(),
            ])),
        }
    }
}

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

    /// Executes a Saga-compensated atomic channel-scoped rollback across the Harness² CAS
    /// [`gene_store::GeneStore`] and/or `<profile_dir>/backups/config-*.toml` snapshots.
    ///
    /// If gene rollback succeeds and a required config rollback fails, compensates by restoring
    /// the prior gene HEAD so the profile is never left split-brained.
    pub fn rollback_with_scope(
        &self,
        target_hash: Option<&str>,
        config_backup: Option<&str>,
        scope: RollbackScope,
    ) -> Result<AtomicRollbackReport, CoreError> {
        let want_genes = matches!(scope, RollbackScope::All | RollbackScope::GenesOnly);
        let want_config = matches!(scope, RollbackScope::All | RollbackScope::ConfigOnly);

        let mut previous_gene_head: Option<String> = None;
        let mut gene_rollback = None;
        let mut gene_skipped_reason = None;
        if want_genes {
            let store = self.open_gene_store()?;
            previous_gene_head = store.head().ok().flatten().map(|m| m.tree_hash);
            match store.rollback(target_hash) {
                Ok(res) => gene_rollback = Some(res),
                Err(err) => {
                    if scope == RollbackScope::GenesOnly || target_hash.is_some() {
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
                    if scope == RollbackScope::ConfigOnly || config_backup.is_some() {
                        // Saga compensation: restore previous gene HEAD if Step 1 mutated it.
                        if gene_rollback.is_some() {
                            if let (Ok(store), Some(prev_head)) =
                                (self.open_gene_store(), previous_gene_head.as_deref())
                            {
                                let _ = store.rollback(Some(prev_head));
                            }
                        }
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

    /// Backwards-compatible wrapper around [`Self::rollback_with_scope`].
    pub fn rollback_atomic(
        &self,
        target_hash: Option<&str>,
        config_backup: Option<&str>,
        config_only: bool,
        genes_only: bool,
    ) -> Result<AtomicRollbackReport, CoreError> {
        let scope = RollbackScope::from_flags(config_only, genes_only)?;
        self.rollback_with_scope(target_hash, config_backup, scope)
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

    /// Builds Layer 1 identity slots from committed always-on [`gene_store::GeneStore`] blobs.
    fn collect_identity_slots(&self) -> Vec<animus_protocol::AttentionFrameSlot> {
        let mut identity_slots = Vec::new();
        if let Ok(store) = self.open_gene_store() {
            if let Ok(Some(manifest)) = store.head() {
                for (path, entry) in &manifest.entries {
                    if !entry.component.is_always_on() {
                        continue;
                    }
                    if let Ok(bytes) = store.get_blob(&entry.blob_sha256) {
                        let text = String::from_utf8_lossy(&bytes).trim().to_string();
                        if !text.is_empty() {
                            identity_slots.push(ai_memory::build_identity_slot(
                                format!("gene-{path}"),
                                text,
                                100,
                                Some(format!("gene://{path}")),
                            ));
                        }
                    }
                }
            }
        }
        if identity_slots.is_empty() {
            identity_slots.push(ai_memory::build_identity_slot(
                "slot-identity-core",
                format!(
                    "Animus ({}) invariant: isolate dev/stable out-of-repo profiles, forbid unsafe code, and require Guarded Diff approval.",
                    self.spec.channel
                ),
                100,
                Some("core://identity".to_string()),
            ));
        }
        identity_slots
    }

    /// Scans committed Harness² `c6` progressive skills directly in memory (zero `skill-index.json`).
    pub fn list_gene_skills(&self) -> Result<Vec<SkillIndexEntry>, CoreError> {
        let store = self.open_gene_store()?;
        let Some(manifest) = store.head()? else {
            return Ok(Vec::new());
        };
        let mut skills = Vec::new();
        for entry in manifest
            .entries
            .values()
            .filter(|e| e.component == GeneComponent::C6)
        {
            let name = entry
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&entry.path)
                .trim_end_matches(".md")
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let l0_summary = entry
                .description
                .clone()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| format!("Progressive skill at {}", entry.path));
            let hash_prefix = entry.blob_sha256.get(..12).unwrap_or(&entry.blob_sha256);
            skills.push(SkillIndexEntry {
                skill_id: format!("skill-{hash_prefix}"),
                name,
                l0_summary,
                triggers: entry.autotrigger.clone(),
                l1_outline: None,
                l2_uri: Some(format!("gene://{}", entry.path)),
                tier_loaded: 0,
                usage_count: 0,
            });
        }
        Ok(skills)
    }

    /// Opens a lock-free [`memory::MemoryRouter`] backed by a zero-dependency Layer 1
    /// [`memory::SessionFrameProvider`] fallback and optional configured external provider.
    pub fn open_memory_router(
        &self,
        workspace_root: Option<std::path::PathBuf>,
    ) -> Result<memory::MemoryRouter, CoreError> {
        let fallback = std::sync::Arc::new(
            memory::SessionFrameProvider::new(self.collect_identity_slots(), workspace_root)
                .with_max_bytes(self.config.memory.always_on_max_bytes),
        );
        let secret_store = self.open_secret_store(true).unwrap_or_default();
        memory::MemoryRouter::from_configs(
            &self.config.memory.providers,
            &self.config.security.varlock,
            &secret_store,
            fallback,
        )
    }

    /// Compiles a KV-cache-stable Layer 1 [`AiMemoryFrame`] bounded strictly by `max_bytes`
    /// (defaults to `config.memory.always_on_max_bytes`, i.e., `3072` bytes).
    pub fn compile_ai_memory_frame(
        &self,
        max_bytes: Option<usize>,
        active_goal: Option<&str>,
        _task_hint: Option<&str>,
    ) -> Result<AiMemoryFrame, CoreError> {
        let budget = max_bytes.unwrap_or(self.config.memory.always_on_max_bytes);
        let identity_slots = self.collect_identity_slots();
        let skills = self.list_gene_skills().unwrap_or_default();
        ai_memory::compile_session_frame(identity_slots, active_goal, &skills, Vec::new(), budget)
    }

    /// Returns a zero-op [`MemoryDecayReport`] (local Layer 2 Ebbinghaus decay has been retired;
    /// external [`memory::MemoryProvider`]s own long-term memory lifecycle).
    pub fn decay_ai_memory(
        &self,
        req: &MemoryDecayRequest,
    ) -> Result<MemoryDecayReport, CoreError> {
        Ok(MemoryDecayReport {
            evaluated_edges: 0,
            decayed_edges: 0,
            pruned_edges: 0,
            preserved_invariants: 0,
            avg_utility_before: 0.0,
            avg_utility_after: 0.0,
            dry_run: req.dry_run,
        })
    }

    /// Returns the [`MemoryGraphResponse`] DTO (in-memory `c6` skills, zero local Layer 2/3 files).
    pub fn memory_graph_snapshot(&self) -> Result<MemoryGraphResponse, CoreError> {
        let skills = self.list_gene_skills()?;
        Ok(ai_memory::build_memory_graph_response(skills))
    }

    /// Opens the production [`self_improve::SelfImproveOrchestrator`] for this profile.
    pub fn open_self_improve_orchestrator(&self) -> self_improve::SelfImproveOrchestrator {
        self_improve::SelfImproveOrchestrator::new(
            profile::evolution_dir_for(&self.spec),
            self.config.evolution.clone(),
            self.config.acp.clone(),
        )
    }

    /// Scans transcripts, `RevertTelemetry`, `IMPOSSIBLE.md`, and optional `arch-check` output
    /// for deduplicated, ranked [`SelfCritiqueDefect`] items.
    pub fn scan_self_critique_defects(
        &self,
        input: &self_improve::SelfCritiqueInput,
    ) -> Result<Vec<SelfCritiqueDefect>, CoreError> {
        let engine = self.open_evolution_engine()?;
        self_improve::SelfCritiqueScanner::scan(input, Some(&engine))
    }

    /// Executes an autonomous self-improvement cycle (defaults to fail-safe `dry_run: true`).
    pub async fn run_self_improve(
        &self,
        req: &SelfImproveRequest,
        input: &self_improve::SelfCritiqueInput,
    ) -> Result<SelfImproveResponse, CoreError> {
        let orchestrator = self.open_self_improve_orchestrator();
        orchestrator.execute(req, input).await
    }

    /// Lists all persisted autonomous self-PR runs under `<profile>/evolution/self-pr-runs.json`.
    pub fn list_self_improve_runs(&self) -> Result<Vec<SelfPrRun>, CoreError> {
        self.open_self_improve_orchestrator().list_runs()
    }

    /// Evaluates post-reload revert telemetry for `run_id`, automatically transitioning to
    /// `SelfPrStage::AutoReverted` and generating rollback commands on regression spike.
    pub fn evaluate_self_improve_watchdog(
        &self,
        run_id: &str,
        revert_rate_after: f64,
        threshold: Option<f64>,
    ) -> Result<self_improve::WatchdogEvaluation, CoreError> {
        let delta = threshold.unwrap_or(self_improve::DEFAULT_WATCHDOG_REVERT_THRESHOLD);
        self.open_self_improve_orchestrator()
            .evaluate_post_reload_watchdog(
                run_id,
                revert_rate_after,
                delta,
                self.spec.channel.as_str(),
            )
    }

    /// Opens or initializes this profile's out-of-repo `0600` Animus Field Root keystore
    /// (`<profile_dir>/noema/root-identity.json`, preserved path for v0.3.0 compatibility).
    pub fn noema_root_keystore(&self) -> Result<noema::FieldRootKeystore, CoreError> {
        noema::FieldRootKeystore::open_or_create(&self.spec.profile_dir)
    }

    /// Exports a validated [`noema::NoemaCognitiveCheckpoint`] capturing this locus's compiled
    /// [`AiMemoryFrame`], Layer 2 causal edges, Layer 3 skill index, autonomous [`SelfPrRun`]
    /// history, `fencing_epoch`, and active session IDs for encrypted Living Mitosis transfer.
    pub fn export_cognitive_checkpoint(
        &self,
        source_locus_id: &str,
        fencing_epoch: u64,
        active_session_ids: Vec<String>,
    ) -> Result<noema::NoemaCognitiveCheckpoint, CoreError> {
        let root_store = self.noema_root_keystore()?;
        let memory_frame = self.compile_ai_memory_frame(None, None, None)?;
        let causal_edges = Vec::new();
        let skill_index = self.list_gene_skills()?;
        let self_pr_runs = self.list_self_improve_runs()?;
        noema::NoemaCognitiveCheckpoint::build(
            source_locus_id,
            root_store.field_root_id(),
            fencing_epoch,
            noema::CheckpointPayload {
                memory_frame,
                causal_edges,
                skill_index,
                self_pr_runs,
                active_session_ids,
            },
        )
    }

    /// Atomically verifies and imports a [`noema::NoemaCognitiveCheckpoint`] into this profile,
    /// deduplicating causal edges while preserving higher `utility_score` entries.
    pub fn import_cognitive_checkpoint(
        &self,
        checkpoint: &noema::NoemaCognitiveCheckpoint,
    ) -> Result<noema::CheckpointMergeReport, CoreError> {
        noema::merge_checkpoint_into_runtime(self, checkpoint)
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
