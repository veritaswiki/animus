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

const MAX_PROFILE_SCAN_ENTRIES: usize = 2048;
const MAX_HOT_RELOAD_REASON_BYTES: usize = 256;

pub async fn post_hot_reload(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<HotReloadRequest>>,
) -> Result<Json<HotReloadReport>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let report = execute_hot_reload(&state, req).await?;
    Ok(Json(report))
}

pub async fn execute_hot_reload(
    state: &Arc<DaemonState>,
    req: HotReloadRequest,
) -> Result<HotReloadReport, DaemonError> {
    let mut reloaded_components = Vec::new();
    let mut warnings = Vec::new();

    if req.reload_config {
        let state_for_config = Arc::clone(state);
        let loaded =
            tokio::task::spawn_blocking(move || load_profile_or_default(&state_for_config.spec))
                .await
                .map_err(|err| {
                    DaemonError::Internal(format!("hot-reload config task join failed: {err}"))
                })?
                .map_err(|err| {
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

    let state_for_inspect = Arc::clone(state);
    let (active_gene_count, active_rule_count, inspect_warnings) =
        tokio::task::spawn_blocking(move || inspect_harness_counts(&state_for_inspect))
            .await
            .map_err(|err| {
                DaemonError::Internal(format!(
                    "hot-reload harness inspection task join failed: {err}"
                ))
            })??;
    warnings.extend(inspect_warnings);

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

    if req.reload_memory {
        let _mem_guard = state.memory_store_lock.lock().await;
        let _ = state
            .live_core_runtime()
            .compile_ai_memory_frame(None, None, None)?;
        reloaded_components.push("memory".to_string());
    }

    let generation = state.hot_reload_generation.fetch_add(1, Ordering::SeqCst) + 1;

    let agent_card_rebuilt = rebuild_agent_card_cache(state).await?;
    if agent_card_rebuilt {
        reloaded_components.push("agent_card".to_string());
    }

    let reload_id = format!("reload-{}", uuid::Uuid::new_v4().simple());
    let reloaded_at = Utc::now().to_rfc3339();
    let sanitized_reason = req
        .reason
        .as_deref()
        .map(sanitize_hot_reload_reason)
        .filter(|r| !r.is_empty());
    let detail = format!(
        "generation={generation} components=[{}] genes={active_gene_count} rules={active_rule_count}{}",
        reloaded_components.join(","),
        sanitized_reason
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

fn sanitize_hot_reload_reason(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        if out.is_empty() && ch.is_whitespace() {
            continue;
        }
        if out.len() + ch.len_utf8() > MAX_HOT_RELOAD_REASON_BYTES {
            break;
        }
        out.push(ch);
    }
    let trimmed_len = out.trim_end().len();
    out.truncate(trimmed_len);
    out
}

fn inspect_harness_counts(state: &DaemonState) -> Result<(usize, usize, Vec<String>), DaemonError> {
    let mut warnings = Vec::new();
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

    Ok((gene_count, gene_rule_count + fs_rules, warnings))
}

fn count_profile_files(dir: &Path) -> usize {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    let dir_type = meta.file_type();
    if dir_type.is_symlink() || !dir_type.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .take(MAX_PROFILE_SCAN_ENTRIES)
        .flatten()
        .filter(|entry| {
            let Ok(file_type) = entry.file_type() else {
                return false;
            };
            if file_type.is_symlink() || !file_type.is_file() {
                return false;
            }
            entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext, "md" | "toml" | "json" | "yaml" | "yml"))
        })
        .count()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_profile_files_counts_allowed_regular_files_and_ignores_others() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let root = dir.path();

        for name in [
            "a.md",
            "b.toml",
            "c.json",
            "d.yaml",
            "e.yml",
            "ignore.txt",
            "ignore.rs",
            "noext",
        ] {
            fs::write(root.join(name), "content").expect("write test file");
        }
        fs::create_dir(root.join("subdir.md")).expect("create subdir");

        assert_eq!(count_profile_files(root), 5);
        assert_eq!(count_profile_files(&root.join("missing")), 0);
        assert_eq!(count_profile_files(&root.join("a.md")), 0);
    }

    #[cfg(unix)]
    #[test]
    fn count_profile_files_skips_symlinked_root_and_symlinked_entries() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("create tempdir");
        let real_dir = dir.path().join("real");
        let outside_file = dir.path().join("outside.md");
        fs::create_dir(&real_dir).expect("create real dir");
        fs::write(&outside_file, "outside").expect("write outside file");
        fs::write(real_dir.join("valid.md"), "valid").expect("write valid file");
        symlink(&outside_file, real_dir.join("linked.md")).expect("symlink file");

        let linked_root = dir.path().join("linked_root");
        symlink(&real_dir, &linked_root).expect("symlink root dir");

        assert_eq!(count_profile_files(&real_dir), 1);
        assert_eq!(count_profile_files(&linked_root), 0);
    }

    #[test]
    fn sanitize_hot_reload_reason_strips_controls_and_respects_utf8_bounds() {
        assert_eq!(
            sanitize_hot_reload_reason("  deploy\nfix\r\t\x00\x1bnow  "),
            "deployfixnow"
        );
        assert_eq!(sanitize_hot_reload_reason(" \r\n\t\x00 "), "");

        let exact_multi = "🚀".repeat(100);
        let sanitized_exact = sanitize_hot_reload_reason(&exact_multi);
        assert_eq!(sanitized_exact.len(), MAX_HOT_RELOAD_REASON_BYTES);
        assert!(sanitized_exact.is_char_boundary(sanitized_exact.len()));

        let offset_multi = format!("a{}", "🚀".repeat(100));
        let sanitized_offset = sanitize_hot_reload_reason(&offset_multi);
        assert_eq!(sanitized_offset.len(), 253);
        assert!(sanitized_offset.len() <= MAX_HOT_RELOAD_REASON_BYTES);
        assert!(sanitized_offset.starts_with('a'));
    }
}
