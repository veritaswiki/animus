#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use animus_core::ai_memory::render_attention_frame_text;
use animus_core::context::CompiledSkillIndex;
use animus_core::memory::{
    CompiledMemoryFrame, MemoryRouter, MemoryRouterConfig, SessionFrameProvider,
    DEFAULT_SESSION_FRAME_MAX_BYTES,
};
use animus_core::CoreRuntime;
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use serde::{Deserialize, Serialize};

mod session;

#[cfg(test)]
mod tests;

pub use session::{
    build_session_start_inject_message, compile_phase_locked_context, inject_prompt_for_api_turn,
    inject_prompt_for_session,
};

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
    let mut raw = format!("[animus-context-prefix v={CONTEXT_INJECT_SCHEMA_VERSION}]\n");
    for (key, value) in metadata {
        let (clean_key, clean_val) = (
            sanitize_meta_token(key, true),
            sanitize_meta_token(value, false),
        );
        if !clean_key.is_empty() && !clean_val.is_empty() {
            raw.push_str(&format!("meta.{clean_key}={clean_val}\n"));
        }
    }
    let rendered_frame = render_attention_frame_text(&compiled_frame.frame);
    let frame_body = rendered_frame.trim_end();
    if !frame_body.is_empty() {
        raw.push_str(&format!("[session-frame]\n{frame_body}\n"));
    }
    if !skill_index.rendered.is_empty() {
        raw.push_str(&format!("[skill-index]\n{}\n", skill_index.rendered));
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

fn sanitize_meta_token(raw: &str, strip_equals: bool) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || (strip_equals && c == '=') {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned.trim().to_string()
}
