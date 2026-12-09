use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_core::context::{compile_skill_index, DirectoryTrustGate, SkillFrontMatter};
use animus_core::memory::{MemoryRouterConfig, DEFAULT_SESSION_FRAME_MAX_BYTES};
use animus_core::profile::init_profile;
use animus_core::CoreRuntime;
use animus_daemon::context_inject::{
    assemble_phase_locked_prefix, build_memory_router_with_config, compile_phase_locked_context,
    inject_prompt_for_session, resolve_effective_memory_budget, ContextInjectOptions,
    CONTEXT_INJECT_SCHEMA_VERSION,
};
use animus_daemon::{execute_autonomous_goal, DaemonState};
use animus_protocol::{
    AcpProviderKind, Channel, ChannelSpec, GoalRunRequest, MemoryProviderConfig,
    MemoryProviderKind, ProfileConfig,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn make_skill(name: &str, desc: &str, path: &str) -> SkillFrontMatter {
    SkillFrontMatter {
        name: name.to_string(),
        description: desc.to_string(),
        triggers: vec!["trigger".to_string()],
        tags: vec!["tag".to_string()],
        version: Some("1.0.0".to_string()),
        path: PathBuf::from(path),
    }
}

fn boot_test_state(tmp: &tempfile::TempDir, cfg: ProfileConfig) -> Arc<DaemonState> {
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
    init_profile(&spec, true).unwrap();
    DaemonState::new(spec, cfg, None).unwrap()
}

#[tokio::test]
async fn static_prefix_digest_is_byte_identical_across_reordered_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let state = boot_test_state(&tmp, ProfileConfig::default());

    let skills_root = state.spec.profile_dir.join("skills");
    let skill_a_dir = skills_root.join("alpha");
    let skill_b_dir = skills_root.join("beta");
    tokio::fs::create_dir_all(&skill_a_dir).await.unwrap();
    tokio::fs::create_dir_all(&skill_b_dir).await.unwrap();
    tokio::fs::write(
        skill_a_dir.join("SKILL.md"),
        "---\nname: alpha-skill\ndescription: First deterministic skill\n---\n# Usage\n",
    )
    .await
    .unwrap();
    tokio::fs::write(
        skill_b_dir.join("SKILL.md"),
        "---\nname: beta-skill\ndescription: Second deterministic skill\n---\n# Usage\n",
    )
    .await
    .unwrap();

    let trust_path = state.spec.profile_dir.join("trusted-skill-dirs.json");
    let mut gate = DirectoryTrustGate::load(&trust_path).unwrap();
    gate.trust(&skills_root).unwrap();

    let mut meta_a = BTreeMap::new();
    meta_a.insert("z_key".to_string(), "last".to_string());
    meta_a.insert("a_key".to_string(), "first".to_string());

    let mut meta_b = BTreeMap::new();
    meta_b.insert("a_key".to_string(), "first".to_string());
    meta_b.insert("z_key".to_string(), "last".to_string());

    let first = compile_phase_locked_context(
        &state,
        ContextInjectOptions {
            active_goal: Some("Verify deterministic prefix".to_string()),
            extra_metadata: meta_a,
            ..ContextInjectOptions::default()
        },
    )
    .await;

    let second = compile_phase_locked_context(
        &state,
        ContextInjectOptions {
            active_goal: Some("Verify deterministic prefix".to_string()),
            known_prefix_hash: Some(first.static_prefix_digest.clone()),
            extra_metadata: meta_b,
            ..ContextInjectOptions::default()
        },
    )
    .await;

    assert_eq!(first.schema_version, CONTEXT_INJECT_SCHEMA_VERSION);
    assert_eq!(first.static_prefix_text, second.static_prefix_text);
    assert_eq!(first.static_prefix_digest, second.static_prefix_digest);
    assert_eq!(first.skill_index_digest, second.skill_index_digest);
    assert_eq!(first.skill_count, 2);
    assert!(!first.prefix_unchanged);
    assert!(second.prefix_unchanged);
    let alpha_pos = first.static_prefix_text.find("alpha-skill").unwrap();
    let beta_pos = first.static_prefix_text.find("beta-skill").unwrap();
    assert!(alpha_pos < beta_pos);
    let a_meta_pos = first.static_prefix_text.find("meta.a_key=first").unwrap();
    let z_meta_pos = first.static_prefix_text.find("meta.z_key=last").unwrap();
    assert!(a_meta_pos < z_meta_pos);
}

#[tokio::test]
async fn empty_skill_set_produces_clean_deterministic_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let state = boot_test_state(&tmp, ProfileConfig::default());

    let compiled_1 = compile_phase_locked_context(&state, ContextInjectOptions::default()).await;
    let compiled_2 = compile_phase_locked_context(&state, ContextInjectOptions::default()).await;

    assert_eq!(compiled_1.skill_count, 0);
    assert!(!compiled_1.static_prefix_text.contains("[skill-index]"));
    assert!(compiled_1.static_prefix_text.contains("[session-frame]"));
    assert_eq!(
        compiled_1.static_prefix_digest,
        compiled_2.static_prefix_digest
    );
    assert_eq!(compiled_1.skill_index_digest, compiled_2.skill_index_digest);
    assert_eq!(compiled_1.byte_len, compiled_1.static_prefix_text.len());
}

#[tokio::test]
async fn oversized_memory_and_multibyte_utf8_truncate_strictly_on_char_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let state = boot_test_state(&tmp, ProfileConfig::default());
    let ws = tmp.path().join("workspace");
    let animus_dir = ws.join(".animus");
    tokio::fs::create_dir_all(&animus_dir).await.unwrap();

    let multibyte_payload = "你好🦀Animus世界—".repeat(8000);
    tokio::fs::write(animus_dir.join("working_context.md"), &multibyte_payload)
        .await
        .unwrap();

    let skills_a = vec![
        make_skill("zeta-🚀", &"描述🦀".repeat(40), "/skills/zeta/SKILL.md"),
        make_skill("alpha-你", &"说明世界".repeat(40), "/skills/alpha/SKILL.md"),
    ];
    let skills_b = vec![skills_a[1].clone(), skills_a[0].clone()];

    for skill_cap in [0usize, 1, 7, 19, 43, 97, 211] {
        let idx_a = compile_skill_index(&skills_a, skill_cap);
        let idx_b = compile_skill_index(&skills_b, skill_cap);
        assert_eq!(idx_a.rendered, idx_b.rendered);
        assert_eq!(idx_a.digest_sha256, idx_b.digest_sha256);
        assert!(idx_a.byte_len <= skill_cap);
        assert_eq!(idx_a.byte_len, idx_a.rendered.len());
        assert!(idx_a.rendered.is_char_boundary(idx_a.byte_len));
    }

    let base_compiled = compile_phase_locked_context(
        &state,
        ContextInjectOptions {
            active_goal: Some("多字节目标🦀测试".repeat(30)),
            workspace_root: Some(ws.clone()),
            max_total_bytes: 4096,
            ..ContextInjectOptions::default()
        },
    )
    .await;
    assert!(base_compiled.byte_len <= 4096);

    for cap in (0usize..=600).step_by(7) {
        let compiled = compile_phase_locked_context(
            &state,
            ContextInjectOptions {
                active_goal: Some("多字节目标🦀测试".repeat(20)),
                workspace_root: Some(ws.clone()),
                max_total_bytes: cap,
                ..ContextInjectOptions::default()
            },
        )
        .await;
        assert!(compiled.byte_len <= cap);
        assert_eq!(compiled.byte_len, compiled.static_prefix_text.len());
        assert!(compiled
            .static_prefix_text
            .is_char_boundary(compiled.byte_len));
        if cap < base_compiled.byte_len {
            assert!(compiled.truncated);
        }
    }

    let frame = state
        .memory_router
        .compile_context(&animus_core::memory::MemoryCompileInput {
            active_goal: Some("边界测试🦀".to_string()),
            workspace_root: Some(ws),
            ..Default::default()
        })
        .await
        .unwrap();
    let idx = compile_skill_index(&skills_a, 120);
    let assembled = assemble_phase_locked_prefix(&frame, &idx, &BTreeMap::new(), 55, None, false);
    assert!(assembled.byte_len <= 55);
    assert!(assembled.truncated);
    assert!(assembled
        .static_prefix_text
        .is_char_boundary(assembled.byte_len));
}

#[tokio::test]
async fn external_http_provider_timeout_and_500_fail_open_to_local_memory() {
    let stall_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stall_addr = stall_listener.local_addr().unwrap();
    let stall_server = tokio::spawn(async move {
        if let Ok((mut sock, _)) = stall_listener.accept().await {
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let tmp_stall = tempfile::tempdir().unwrap();
    let mut cfg_stall = ProfileConfig::default();
    let mut extra = BTreeMap::new();
    extra.insert("op_timeout_ms".to_string(), serde_json::json!(120));
    cfg_stall.memory.providers = vec![MemoryProviderConfig {
        id: "slow-http-mem".to_string(),
        kind: MemoryProviderKind::HttpMemory,
        endpoint: format!("http://{stall_addr}"),
        max_active_rules: Some(10),
        session_start_max_bytes: Some(2048),
        read_only: true,
        extra,
    }];
    let state_stall = boot_test_state(&tmp_stall, cfg_stall);
    assert!(state_stall.memory_router.has_primary());
    assert_eq!(
        state_stall.memory_router.op_timeout(),
        Duration::from_millis(120)
    );

    let started = Instant::now();
    let compiled_stall = compile_phase_locked_context(
        &state_stall,
        ContextInjectOptions {
            active_goal: Some("Survive slow HTTP provider".to_string()),
            compile_timeout: Duration::from_millis(250),
            ..ContextInjectOptions::default()
        },
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(compiled_stall.degraded_to_fallback);
    assert_eq!(compiled_stall.provider_id, "session-frame-fallback");
    assert!(compiled_stall
        .static_prefix_text
        .contains("Survive slow HTTP provider"));
    stall_server.abort();

    let err_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let err_addr = err_listener.local_addr().unwrap();
    let err_server = tokio::spawn(async move {
        if let Ok((mut sock, _)) = err_listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail",
                )
                .await;
        }
    });

    let tmp_err = tempfile::tempdir().unwrap();
    let mut cfg_err = ProfileConfig::default();
    cfg_err.memory.providers = vec![MemoryProviderConfig {
        id: "broken-http-mem".to_string(),
        kind: MemoryProviderKind::HttpMemory,
        endpoint: format!("http://{err_addr}"),
        max_active_rules: None,
        session_start_max_bytes: None,
        read_only: true,
        extra: BTreeMap::new(),
    }];
    let state_err = boot_test_state(&tmp_err, cfg_err);
    assert!(state_err.memory_router.has_primary());

    let compiled_err = compile_phase_locked_context(
        &state_err,
        ContextInjectOptions {
            active_goal: Some("Survive 500 HTTP provider".to_string()),
            compile_timeout: Duration::from_millis(500),
            ..ContextInjectOptions::default()
        },
    )
    .await;
    assert!(compiled_err.degraded_to_fallback);
    assert_eq!(compiled_err.provider_id, "session-frame-fallback");
    assert!(compiled_err
        .static_prefix_text
        .contains("Survive 500 HTTP provider"));
    err_server.abort();
}

#[tokio::test]
async fn mixed_version_config_defaults_bootstrap_and_clamp_cleanly() {
    assert_eq!(
        resolve_effective_memory_budget(0),
        DEFAULT_SESSION_FRAME_MAX_BYTES
    );
    assert_eq!(
        resolve_effective_memory_budget(DEFAULT_SESSION_FRAME_MAX_BYTES * 10),
        DEFAULT_SESSION_FRAME_MAX_BYTES
    );

    let tmp = tempfile::tempdir().unwrap();
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
    init_profile(&spec, true).unwrap();

    let mut legacy_cfg = ProfileConfig::default();
    legacy_cfg.memory.always_on_max_bytes = 0;
    legacy_cfg.memory.providers = vec![MemoryProviderConfig {
        id: "legacy-v0-custom".to_string(),
        kind: MemoryProviderKind::Custom("legacy-v0".to_string()),
        endpoint: "http://127.0.0.1:19999".to_string(),
        max_active_rules: None,
        session_start_max_bytes: None,
        read_only: true,
        extra: BTreeMap::new(),
    }];
    let runtime = CoreRuntime::from_parts(spec.clone(), legacy_cfg.clone()).unwrap();
    let router = build_memory_router_with_config(&runtime, None, MemoryRouterConfig::default());
    assert!(!router.has_primary());
    assert_eq!(router.active_provider_id(), "session-frame-fallback");

    let mut invalid_provider_cfg = ProfileConfig::default();
    invalid_provider_cfg.memory.providers = vec![MemoryProviderConfig {
        id: "bad-url-mem".to_string(),
        kind: MemoryProviderKind::HttpMemory,
        endpoint: "ftp://invalid.example/mem".to_string(),
        max_active_rules: None,
        session_start_max_bytes: None,
        read_only: true,
        extra: BTreeMap::new(),
    }];
    let state = DaemonState::new(spec, invalid_provider_cfg, None).unwrap();
    assert!(!state.memory_router.has_primary());
    let compiled = compile_phase_locked_context(
        &state,
        ContextInjectOptions {
            max_memory_bytes: 0,
            ..ContextInjectOptions::default()
        },
    )
    .await;
    assert!(!compiled.static_prefix_text.is_empty());
    assert!(!compiled.degraded_to_fallback);
}

#[tokio::test]
async fn daemon_session_prompt_and_goal_loop_inject_phase_locked_prefix_once() {
    let tmp = tempfile::tempdir().unwrap();
    let capture_path = tmp.path().join("captured-prompts.log");
    let script_path = tmp.path().join("echo-provider.sh");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n---END---\\n' \"$1\" >> '{}'\nprintf 'OK_DONE'\n",
        capture_path.display()
    );
    tokio::fs::write(&script_path, script).await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .await
            .unwrap();
    }

    let mut cfg = ProfileConfig::default();
    cfg.acp.custom_providers =
        BTreeMap::from([("custom".to_string(), script_path.display().to_string())]);
    let state = boot_test_state(&tmp, cfg);

    let sess = state
        .create_session_with_provider(
            Some("sess-inject-phase-lock".to_string()),
            None,
            Some(tmp.path().display().to_string()),
            None,
            None,
            Some(AcpProviderKind::Custom),
        )
        .await;

    let turn1 =
        inject_prompt_for_session(&state, &sess.session_id, &sess.cwd, "First user turn", None)
            .await;
    assert!(turn1.starts_with("[animus-context-prefix v=k2.v1]"));
    assert!(turn1.ends_with("\n\nFirst user turn"));

    let turn2 = inject_prompt_for_session(
        &state,
        &sess.session_id,
        &sess.cwd,
        "Second user turn",
        None,
    )
    .await;
    assert_eq!(turn2, "Second user turn");

    let goal_sess = state
        .create_session_with_provider(
            Some("sess-goal-inject".to_string()),
            None,
            Some(tmp.path().display().to_string()),
            None,
            None,
            Some(AcpProviderKind::Custom),
        )
        .await;
    let goal_res = execute_autonomous_goal(
        &state,
        &goal_sess.session_id,
        GoalRunRequest {
            goal: "Verify goal loop context injection".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: Some(tmp.path().display().to_string()),
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(goal_res.status, "completed");

    let captured = tokio::fs::read_to_string(&capture_path).await.unwrap();
    assert!(captured.contains("[animus-context-prefix v=k2.v1]"));
    assert!(captured.contains("Verify goal loop context injection"));
}
