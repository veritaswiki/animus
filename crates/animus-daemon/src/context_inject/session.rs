use std::collections::BTreeMap;
use std::path::PathBuf;

use animus_core::context::{
    compile_skill_index, scan_trusted_skills, DirectoryTrustGate, SkillFrontMatter,
};
use animus_core::memory::{
    CompiledMemoryFrame, MemoryCompileInput, MemoryProvider, SessionFrameProvider,
};
use animus_protocol::{AcpProviderKind, AiMemoryFrame};
use chrono::Utc;

use super::{
    assemble_phase_locked_prefix, resolve_effective_memory_budget, ContextInjectOptions,
    PhaseLockedContext, MAX_SESSION_PREFIX_CACHE_ENTRIES,
};
use crate::state::{DaemonState, SessionState};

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
                ordered.insert(
                    (entry.name.clone(), path.clone()),
                    SkillFrontMatter {
                        name: entry.name,
                        description: entry.l0_summary,
                        triggers: entry.triggers,
                        tags: Vec::new(),
                        version: None,
                        path,
                    },
                );
            }
        }

        if let Ok(trust_gate) =
            DirectoryTrustGate::load(&profile_dir.join("trusted-skill-dirs.json"))
        {
            if let Ok(fs_skills) = scan_trusted_skills(&profile_dir.join("skills"), &trust_gate) {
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
        opts.max_memory_bytes.min(cfg_budget)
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
        other => {
            if let Ok(Err(err)) = other {
                tracing::warn!(error = %err, "memory_router compile_context failed; falling back to local SessionFrameProvider");
            } else {
                tracing::warn!(timeout_ms = u64::try_from(opts.compile_timeout.as_millis()).unwrap_or(u64::MAX), "memory_router compile_context timed out; falling back to local SessionFrameProvider");
            }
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
        let Some(key) = cache.keys().find(|k| k.as_str() != session_id).cloned() else {
            break;
        };
        cache.remove(&key);
    }
}

fn build_session_metadata(state: &DaemonState, session_id: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("channel".into(), state.spec.channel.as_str().into()),
        ("session_id".into(), session_id.into()),
    ])
}

pub(super) fn resolve_workspace_root(cwd: &str) -> Option<PathBuf> {
    let trimmed = cwd.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

async fn compile_session_prompt_prefix(
    state: &DaemonState,
    session_id: &str,
    cwd: &str,
    active_goal: Option<&str>,
    dedup_unchanged: bool,
) -> Option<PhaseLockedContext> {
    let known_prefix_hash = if dedup_unchanged {
        state
            .context_prefix_hashes
            .read()
            .await
            .get(session_id)
            .cloned()
    } else {
        None
    };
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
    if (dedup_unchanged && compiled.prefix_unchanged) || compiled.static_prefix_text.is_empty() {
        return None;
    }
    store_session_prefix_hash(state, session_id, compiled.static_prefix_digest.clone()).await;
    Some(compiled)
}

pub async fn inject_prompt_for_session(
    state: &DaemonState,
    session_id: &str,
    cwd: &str,
    raw_prompt: &str,
    active_goal: Option<&str>,
) -> String {
    match compile_session_prompt_prefix(state, session_id, cwd, active_goal, true).await {
        Some(compiled) => format!("{}\n\n{raw_prompt}", compiled.static_prefix_text),
        None => raw_prompt.to_string(),
    }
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
    match compile_session_prompt_prefix(state, &sess.session_id, &sess.cwd, None, false).await {
        Some(compiled) => format!("{header}\n{}", compiled.static_prefix_text),
        None => header,
    }
}

pub async fn inject_prompt_for_api_turn(
    state: &DaemonState,
    session_id: &str,
    cwd: &str,
    provider: AcpProviderKind,
    raw_prompt: &str,
) -> String {
    match compile_session_prompt_prefix(state, session_id, cwd, None, true).await {
        Some(compiled)
            if !(provider == AcpProviderKind::Custom
                && !state.memory_router.has_primary()
                && compiled.skill_count == 0) =>
        {
            format!("{}\n\n{raw_prompt}", compiled.static_prefix_text)
        }
        _ => raw_prompt.to_string(),
    }
}
