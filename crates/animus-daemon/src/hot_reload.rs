//! Zero-downtime hot-reload engine (`POST /api/v1/hot-reload`).
//!
//! Atomically reloads out-of-repo `ProfileConfig`, Harness² `c1..c8` gene trees,
//! rules/skills inventories, local discovered ACP providers, and cognitive memory
//! views while incrementing a monotonic `generation` counter and atomically
//! invalidating + rebuilding the zero-copy signed A2A `AgentCard` cache.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use animus_core::profile::load_profile_or_default;
use animus_protocol::security::sha256_hex;
use animus_protocol::{GeneComponent, HotReloadReport, HotReloadRequest};
use axum::extract::State;
use axum::Json;
use chrono::Utc;

use crate::a2a::build_agent_card;
use crate::error::DaemonError;
use crate::state::{CachedAgentCard, DaemonState, OpsAuditEntry};

/// `POST /api/v1/hot-reload` — live-reload configuration, Harness² genes/rules,
/// discovered ACP providers, memory indexes, and signed `AgentCard` cache without
/// restarting active sessions.
pub async fn post_hot_reload(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<HotReloadRequest>>,
) -> Result<Json<HotReloadReport>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let report = execute_hot_reload(&state, req).await?;
    Ok(Json(report))
}

/// Executes an atomic zero-restart hot reload against `state`.
pub async fn execute_hot_reload(
    state: &Arc<DaemonState>,
    req: HotReloadRequest,
) -> Result<HotReloadReport, DaemonError> {
    let mut reloaded_components = Vec::new();
    let mut warnings = Vec::new();

    // 1. Validate & atomically swap live ProfileConfig from disk (fail-closed on bad TOML).
    if req.reload_config {
        let loaded = load_profile_or_default(&state.spec).map_err(|err| {
            DaemonError::BadRequest(format!("hot-reload config validation failed: {err}"))
        })?;
        if !loaded.config_loaded_from_disk {
            warnings.push(
                "config.toml not present on disk; kept validated channel defaults".to_string(),
            );
        }
        state.replace_live_config(loaded.config);
        reloaded_components.push("config".to_string());
    }

    let active_cfg = state.current_config();

    // 2. Reload Harness² c1..c8 gene tree, local rules/skills, and discovered ACP providers.
    let (active_gene_count, active_rule_count) = inspect_harness_counts(state, &mut warnings)?;
    if req.reload_harness {
        let _ = state
            .mesh
            .refresh_local_agents(
                &active_cfg.acp,
                &state.spec.gemini_dir,
                state.has_mock_acp_pool(),
            )
            .await;
        reloaded_components.push("harness".to_string());
        reloaded_components.push("acp_providers".to_string());
    }

    // 3. Synchronize Harness² progressive skills into CoreRuntime cognitive memory index.
    if req.reload_memory {
        let _mem_guard = state.memory_store_lock.lock().await;
        let _ = state
            .live_core_runtime()
            .compile_ai_memory_frame(None, None, None)?;
        reloaded_components.push("memory".to_string());
    }

    // 4. Advance monotonic hot-reload generation BEFORE rebuilding signed AgentCard cache.
    let generation = state.hot_reload_generation.fetch_add(1, Ordering::SeqCst) + 1;

    // 5. Atomically invalidate and rebuild zero-copy AgentCard cache.
    let agent_card_rebuilt = rebuild_agent_card_cache(state).await?;
    if agent_card_rebuilt {
        reloaded_components.push("agent_card".to_string());
    }

    let reload_id = format!("reload-{}", uuid::Uuid::new_v4().simple());
    let reloaded_at = Utc::now().to_rfc3339();
    let detail = format!(
        "generation={generation} components=[{}] genes={active_gene_count} rules={active_rule_count}{}",
        reloaded_components.join(","),
        req.reason
            .as_deref()
            .filter(|r| !r.trim().is_empty())
            .map(|r| format!(" reason={r}"))
            .unwrap_or_default()
    );
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "hot_reload".to_string(),
            accepted: true,
            detail,
        })
        .await;

    Ok(HotReloadReport {
        reload_id,
        reloaded_at,
        generation,
        reloaded_components,
        active_gene_count,
        active_rule_count,
        agent_card_rebuilt,
        warnings,
    })
}

fn inspect_harness_counts(
    state: &DaemonState,
    warnings: &mut Vec<String>,
) -> Result<(usize, usize), DaemonError> {
    let manifest = state.gene_store.head()?;
    let (gene_count, gene_rule_count) = match manifest {
        Some(m) => {
            let total = m.entries.len();
            let rules = m
                .entries
                .values()
                .filter(|e| {
                    e.component.is_always_on()
                        || matches!(e.component, GeneComponent::C6 | GeneComponent::C8)
                })
                .count();
            (total, rules)
        }
        None => {
            warnings.push("no committed Harness² gene tree found in CAS store".to_string());
            (0, 0)
        }
    };

    let fs_rules = count_profile_files(&state.spec.profile_dir.join("rules"))
        + count_profile_files(&state.spec.profile_dir.join("skills"));

    Ok((gene_count, gene_rule_count + fs_rules))
}

fn count_profile_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| matches!(ext, "md" | "toml" | "json" | "yaml" | "yml"))
        })
        .count()
}

/// Atomically invalidates all cached `AgentCard` entries and pre-warms freshly signed
/// entries (preserving all previously cached `(base_url, extended)` keys plus the
/// canonical local base URL).
pub async fn rebuild_agent_card_cache(state: &Arc<DaemonState>) -> Result<bool, DaemonError> {
    let existing_keys: Vec<(String, bool)> = {
        let guard = state.agent_card_cache.read().await;
        guard.keys().cloned().collect()
    };

    let mut targets = existing_keys;
    let default_key = (format!("http://{}", state.bind_addr), false);
    if !targets.contains(&default_key) {
        targets.push(default_key);
    }

    let mut rebuilt = HashMap::with_capacity(targets.len());
    for (base_url, extended) in targets {
        let card = build_agent_card(state, &base_url, extended).map_err(|e| {
            DaemonError::Internal(format!("AgentCard rebuild failed: {}", e.message))
        })?;
        let body_str = serde_json::to_string(&card)?;
        let digest = sha256_hex(body_str.as_bytes());
        let etag = format!("\"{}\"", digest.get(..16).unwrap_or(digest.as_str()));
        rebuilt.insert(
            (base_url, extended),
            CachedAgentCard {
                body: axum::body::Bytes::from(body_str),
                etag,
            },
        );
    }

    let mut guard = state.agent_card_cache.write().await;
    *guard = rebuilt;
    Ok(true)
}
