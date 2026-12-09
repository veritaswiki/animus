#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use animus_core::ai_memory::render_attention_frame_text;
use animus_core::context::{
    compile_skill_index, scan_trusted_skills, CompiledSkillIndex, DirectoryTrustGate,
    SkillFrontMatter,
};
use animus_core::memory::{
    CompiledMemoryFrame, MemoryCompileInput, MemoryProvider, MemoryRouter, MemoryRouterConfig,
    SessionFrameProvider, DEFAULT_SESSION_FRAME_MAX_BYTES,
};
use animus_core::CoreRuntime;
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{AcpProviderKind, AiMemoryFrame};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::state::{DaemonState, SessionState};

pub const CONTEXT_INJECT_SCHEMA_VERSION: &str = "k2.v1";
pub const DEFAULT_CONTEXT_INJECT_TIMEOUT: Duration = Duration::from_millis(1500);
pub const DEFAULT_SKILL_INDEX_MAX_BYTES: usize = 1024;
pub const DEFAULT_TOTAL_PREFIX_MAX_BYTES: usize = 4096;
pub const MAX_SESSION_PREFIX_CACHE_ENTRIES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextInjectOptions {
    pub active_goal: Option<String>,
    pub task_hint: Option<String>,
    pub workspace_root: Option<PathBuf>,
    pub known_prefix_hash: Option<String>,
    pub max_memory_bytes: usize,
    pub max_skill_bytes: usize,
    pub max_total_bytes: usize,
    pub compile_timeout: Duration,
    pub extra_metadata: BTreeMap<String, String>,
}

impl Default for ContextInjectOptions {
    fn default() -> Self {
        Self {
            active_goal: None,
            task_hint: None,
            workspace_root: None,
            known_prefix_hash: None,
            max_memory_bytes: DEFAULT_SESSION_FRAME_MAX_BYTES,
            max_skill_bytes: DEFAULT_SKILL_INDEX_MAX_BYTES,
            max_total_bytes: DEFAULT_TOTAL_PREFIX_MAX_BYTES,
            compile_timeout: DEFAULT_CONTEXT_INJECT_TIMEOUT,
            extra_metadata: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseLockedContext {
    pub schema_version: String,
    pub provider_id: String,
    pub degraded_to_fallback: bool,
    pub frame_prefix_hash: String,
    pub skill_index_digest: String,
    pub static_prefix_digest: String,
    pub prefix_unchanged: bool,
    pub static_prefix_text: String,
    pub byte_len: usize,
    pub truncated: bool,
    pub skill_count: usize,
}

pub fn resolve_effective_memory_budget(configured_max_bytes: usize) -> usize {
    if configured_max_bytes == 0 {
        DEFAULT_SESSION_FRAME_MAX_BYTES
    } else {
        configured_max_bytes.clamp(1, DEFAULT_SESSION_FRAME_MAX_BYTES)
    }
}

pub fn build_memory_router(
    core: &CoreRuntime,
    workspace_root: Option<PathBuf>,
) -> Arc<MemoryRouter> {
    build_memory_router_with_config(core, workspace_root, MemoryRouterConfig::default())
}

pub fn build_memory_router_with_config(
    core: &CoreRuntime,
    workspace_root: Option<PathBuf>,
    router_cfg: MemoryRouterConfig,
) -> Arc<MemoryRouter> {
    let effective_budget = resolve_effective_memory_budget(core.config.memory.always_on_max_bytes);
    let identity_slots = core
        .compile_ai_memory_frame(Some(effective_budget), None, None)
        .map(|frame| {
            frame
                .slots
                .into_iter()
                .filter(|slot| slot.stable_prefix)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let fallback = Arc::new(
        SessionFrameProvider::new(identity_slots, workspace_root).with_max_bytes(effective_budget),
    );
    let secret_store = core.open_secret_store(true).unwrap_or_default();
    match MemoryRouter::from_configs_with_config(
        &core.config.memory.providers,
        &core.config.security.varlock,
        &secret_store,
        Arc::clone(&fallback),
        router_cfg,
    ) {
        Ok(router) => Arc::new(router),
        Err(err) => {
            tracing::warn!(
                error = %err,
                provider_count = core.config.memory.providers.len(),
                "memory provider bootstrap failed; degrading to local SessionFrameProvider"
            );
            Arc::new(MemoryRouter::new(None, fallback, router_cfg))
        }
    }
}

pub fn assemble_phase_locked_prefix(
    compiled_frame: &CompiledMemoryFrame,
    skill_index: &CompiledSkillIndex,
    metadata: &BTreeMap<String, String>,
    max_total_bytes: usize,
    known_prefix_hash: Option<&str>,
    degraded_to_fallback: bool,
) -> PhaseLockedContext {
    let mut raw = String::new();
    raw.push_str("[animus-context-prefix v=");
    raw.push_str(CONTEXT_INJECT_SCHEMA_VERSION);
    raw.push_str("]\n");

    for (key, value) in metadata {
        let clean_key = key.trim();
        let clean_val = value.trim();
        if !clean_key.is_empty() && !clean_val.is_empty() {
            raw.push_str("meta.");
            raw.push_str(clean_key);
            raw.push('=');
            raw.push_str(clean_val);
            raw.push('\n');
        }
    }

    let rendered_frame = render_attention_frame_text(&compiled_frame.frame);
    let frame_body = rendered_frame.trim_end();
    if !frame_body.is_empty() {
        raw.push_str("[session-frame]\n");
        raw.push_str(frame_body);
        raw.push('\n');
    }

    if !skill_index.rendered.is_empty() {
        raw.push_str("[skill-index]\n");
        raw.push_str(&skill_index.rendered);
        raw.push('\n');
    }

    raw.push_str("[/animus-context-prefix]");

    let bounded = truncate_utf8_bytes(&raw, max_total_bytes).to_string();
    let byte_len = bounded.len();
    let truncated =
        byte_len < raw.len() || skill_index.truncated || compiled_frame.frame.evicted_count > 0;
    let static_prefix_digest = sha256_hex(bounded.as_bytes());
    let prefix_unchanged = known_prefix_hash.is_some_and(|known| known == static_prefix_digest);

    PhaseLockedContext {
        schema_version: CONTEXT_INJECT_SCHEMA_VERSION.to_string(),
        provider_id: compiled_frame.provider_id.clone(),
        degraded_to_fallback,
        frame_prefix_hash: compiled_frame.frame.prefix_hash.clone(),
        skill_index_digest: skill_index.digest_sha256.clone(),
        static_prefix_digest,
        prefix_unchanged,
        static_prefix_text: bounded,
        byte_len,
        truncated,
        skill_count: skill_index.entries.len(),
    }
}

async fn collect_deterministic_skills(state: &DaemonState) -> Vec<SkillFrontMatter> {
    let runtime = state.live_core_runtime();
    let profile_dir = state.spec.profile_dir.clone();
    tokio::task::spawn_blocking(move || {
        let mut ordered: BTreeMap<(String, PathBuf), SkillFrontMatter> = BTreeMap::new();

        if let Ok(gene_skills) = runtime.list_gene_skills() {
            for entry in gene_skills {
                let path = PathBuf::from(
                    entry
                        .l2_uri
                        .unwrap_or_else(|| format!("gene://{}", entry.skill_id)),
                );
                let fm = SkillFrontMatter {
                    name: entry.name.clone(),
                    description: entry.l0_summary,
                    triggers: entry.triggers,
                    tags: Vec::new(),
                    version: None,
                    path: path.clone(),
                };
                ordered.insert((entry.name, path), fm);
            }
        }

        let trust_store_path = profile_dir.join("trusted-skill-dirs.json");
        let skills_dir = profile_dir.join("skills");
        if let Ok(trust_gate) = DirectoryTrustGate::load(&trust_store_path) {
            if let Ok(fs_skills) = scan_trusted_skills(&skills_dir, &trust_gate) {
                for fm in fs_skills {
                    ordered.insert((fm.name.clone(), fm.path.clone()), fm);
                }
            }
        }

        ordered.into_values().collect()
    })
    .await
    .unwrap_or_default()
}

async fn fallback_compile_local(
    input: &MemoryCompileInput,
    workspace_root: Option<PathBuf>,
    effective_mem_bytes: usize,
) -> CompiledMemoryFrame {
    let fallback =
        SessionFrameProvider::new(Vec::new(), workspace_root).with_max_bytes(effective_mem_bytes);
    match fallback.compile_context(input).await {
        Ok(frame) => frame,
        Err(_) => {
            let mut empty = AiMemoryFrame {
                frame_id: "frm-fallback-empty".to_string(),
                compiled_at: Utc::now().to_rfc3339(),
                max_bytes: effective_mem_bytes,
                used_bytes: 0,
                prefix_hash: String::new(),
                slots: Vec::new(),
                evicted_count: 0,
            };
            empty.prefix_hash = empty.compute_stable_prefix_hash();
            CompiledMemoryFrame {
                frame: empty,
                prefix_unchanged: false,
                provider_id: "session-frame-fallback".to_string(),
            }
        }
    }
}

pub async fn compile_phase_locked_context(
    state: &DaemonState,
    opts: ContextInjectOptions,
) -> PhaseLockedContext {
    let cfg_budget =
        resolve_effective_memory_budget(state.current_config().memory.always_on_max_bytes);
    let effective_mem_bytes = if opts.max_memory_bytes == 0 {
        cfg_budget
    } else {
        opts.max_memory_bytes
            .min(cfg_budget)
            .clamp(1, DEFAULT_SESSION_FRAME_MAX_BYTES)
    };

    let input = MemoryCompileInput {
        active_goal: opts.active_goal.clone(),
        task_hint: opts.task_hint.clone(),
        max_bytes: effective_mem_bytes,
        known_prefix_hash: opts.known_prefix_hash.clone(),
        workspace_root: opts.workspace_root.clone(),
        identity_slots: Vec::new(),
    };

    let router_had_primary = state.memory_router.has_primary();
    let (compiled_frame, degraded_to_fallback) = match tokio::time::timeout(
        opts.compile_timeout,
        state.memory_router.compile_context(&input),
    )
    .await
    {
        Ok(Ok(frame)) => {
            let degraded = router_had_primary && frame.provider_id == "session-frame-fallback";
            (frame, degraded)
        }
        Ok(Err(err)) => {
            tracing::warn!(
                error = %err,
                "memory_router compile_context failed; falling back to local SessionFrameProvider"
            );
            (
                fallback_compile_local(&input, opts.workspace_root.clone(), effective_mem_bytes)
                    .await,
                true,
            )
        }
        Err(_) => {
            tracing::warn!(
                timeout_ms = u64::try_from(opts.compile_timeout.as_millis()).unwrap_or(u64::MAX),
                "memory_router compile_context timed out; falling back to local SessionFrameProvider"
            );
            (
                fallback_compile_local(&input, opts.workspace_root.clone(), effective_mem_bytes)
                    .await,
                true,
            )
        }
    };

    let skills = collect_deterministic_skills(state).await;
    let skill_index = compile_skill_index(&skills, opts.max_skill_bytes);

    assemble_phase_locked_prefix(
        &compiled_frame,
        &skill_index,
        &opts.extra_metadata,
        opts.max_total_bytes,
        opts.known_prefix_hash.as_deref(),
        degraded_to_fallback,
    )
}

async fn store_session_prefix_hash(state: &DaemonState, session_id: &str, digest: String) {
    let mut cache = state.context_prefix_hashes.write().await;
    cache.insert(session_id.to_string(), digest);
    while cache.len() > MAX_SESSION_PREFIX_CACHE_ENTRIES {
        let evict_key = cache.keys().find(|key| key.as_str() != session_id).cloned();
        match evict_key {
            Some(key) => {
                cache.remove(&key);
            }
            None => break,
        }
    }
}

fn build_session_metadata(state: &DaemonState, session_id: &str) -> BTreeMap<String, String> {
    let mut meta = BTreeMap::new();
    meta.insert(
        "channel".to_string(),
        state.spec.channel.as_str().to_string(),
    );
    meta.insert("session_id".to_string(), session_id.to_string());
    meta
}

fn resolve_workspace_root(cwd: &str) -> Option<PathBuf> {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

pub async fn inject_prompt_for_session(
    state: &DaemonState,
    session_id: &str,
    cwd: &str,
    raw_prompt: &str,
    active_goal: Option<&str>,
) -> String {
    let known_prefix_hash = state
        .context_prefix_hashes
        .read()
        .await
        .get(session_id)
        .cloned();
    let opts = ContextInjectOptions {
        active_goal: active_goal
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(ToString::to_string),
        workspace_root: resolve_workspace_root(cwd),
        known_prefix_hash,
        extra_metadata: build_session_metadata(state, session_id),
        ..ContextInjectOptions::default()
    };
    let compiled = compile_phase_locked_context(state, opts).await;
    if compiled.prefix_unchanged || compiled.static_prefix_text.is_empty() {
        return raw_prompt.to_string();
    }
    store_session_prefix_hash(state, session_id, compiled.static_prefix_digest).await;
    format!("{}\n\n{raw_prompt}", compiled.static_prefix_text)
}

pub async fn build_session_start_inject_message(
    state: &DaemonState,
    sess: &SessionState,
    locus_suffix: &str,
) -> String {
    let header = format!(
        "[animus-session] channel={} provider={} session={} genui_mode={:?}{}",
        sess.channel, sess.provider, sess.session_id, sess.genui_mode, locus_suffix
    );
    let opts = ContextInjectOptions {
        workspace_root: resolve_workspace_root(&sess.cwd),
        extra_metadata: build_session_metadata(state, &sess.session_id),
        ..ContextInjectOptions::default()
    };
    let compiled = compile_phase_locked_context(state, opts).await;
    if compiled.static_prefix_text.is_empty() {
        return header;
    }
    store_session_prefix_hash(state, &sess.session_id, compiled.static_prefix_digest).await;
    format!("{header}\n{}", compiled.static_prefix_text)
}

pub async fn inject_prompt_for_api_turn(
    state: &DaemonState,
    session_id: &str,
    cwd: &str,
    provider: AcpProviderKind,
    raw_prompt: &str,
) -> String {
    let known_prefix_hash = state
        .context_prefix_hashes
        .read()
        .await
        .get(session_id)
        .cloned();
    let opts = ContextInjectOptions {
        workspace_root: resolve_workspace_root(cwd),
        known_prefix_hash,
        extra_metadata: build_session_metadata(state, session_id),
        ..ContextInjectOptions::default()
    };
    let compiled = compile_phase_locked_context(state, opts).await;
    if compiled.prefix_unchanged || compiled.static_prefix_text.is_empty() {
        return raw_prompt.to_string();
    }
    store_session_prefix_hash(state, session_id, compiled.static_prefix_digest).await;
    if provider == AcpProviderKind::Custom
        && !state.memory_router.has_primary()
        && compiled.skill_count == 0
    {
        return raw_prompt.to_string();
    }
    format!("{}\n\n{raw_prompt}", compiled.static_prefix_text)
}
