//! End-to-end integration tests invoking the compiled `animus` CLI binary.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;

use animus_core::evolution::{EvolutionEngine, ProposalDraft, ShadowReplayComparison};
use animus_core::gene_store::{GeneAsset, GeneCommitPolicy, GeneStore};
#[cfg(unix)]
use animus_core::mcp_gateway::McpUdsServer;
use animus_core::mcp_gateway::{
    McpGatewayRegistry, ScriptMcpBackend, ScriptServerConfig, ScriptToolSpec,
};
use animus_core::profile::{backup_config, evolution_dir_for, write_private_file};
use animus_protocol::{Channel, EvolutionConfig, GeneComponent};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn animus_bin() -> &'static str {
    env!("CARGO_BIN_EXE_animus")
}

fn run_cli(home: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(animus_bin());
    cmd.env("HOME", home)
        .env_remove("ANIMUS_CHANNEL")
        .env_remove("ANIMUS_PROFILE_DIR")
        .args(args);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.output().expect("execute animus binary")
}

#[test]
fn cli_channel_and_init_profile_enforce_dual_channel_and_repo_isolation() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    // 1. `animus channel --json` defaults to stable (17420, ~/.animus, wiki.veritas.animus).
    let out_stable = run_cli(&home, &["channel", "--json"], &[]);
    assert!(
        out_stable.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_stable.stderr)
    );
    let stable_json: serde_json::Value = serde_json::from_slice(&out_stable.stdout).unwrap();
    assert_eq!(stable_json["channel"], "stable");
    assert_eq!(stable_json["http_port"], 17420);
    assert_eq!(stable_json["macos_bundle_id"], "wiki.veritas.animus");

    // 2. `ANIMUS_CHANNEL=dev animus channel --json` isolates dev (17421, ~/.animus-dev).
    let out_dev = run_cli(&home, &["channel", "--json"], &[("ANIMUS_CHANNEL", "dev")]);
    assert!(out_dev.status.success());
    let dev_json: serde_json::Value = serde_json::from_slice(&out_dev.stdout).unwrap();
    assert_eq!(dev_json["channel"], "dev");
    assert_eq!(dev_json["http_port"], 17421);
    assert_eq!(dev_json["macos_bundle_id"], "wiki.veritas.animus.dev");

    // 3. Cross-channel profile dir must be rejected.
    let cross = run_cli(
        &home,
        &["--channel", "dev", "channel"],
        &[("ANIMUS_PROFILE_DIR", home.join(".animus").to_str().unwrap())],
    );
    assert!(!cross.status.success());

    // 4. `animus init-profile --channel dev --json` creates isolated 0700/0600 profile.
    let init = run_cli(&home, &["init-profile", "--channel", "dev", "--json"], &[]);
    assert!(
        init.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let init_json: serde_json::Value = serde_json::from_slice(&init.stdout).unwrap();
    assert_eq!(init_json["channel"], "dev");
    assert_eq!(init_json["created_config"], true);
    assert!(home.join(".animus-dev/config.toml").exists());

    // 5. Refuses initializing profile inside a git repo.
    let fake_repo = tmp.path().join("repo");
    fs::create_dir_all(fake_repo.join(".git")).unwrap();
    let in_repo = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--profile-dir",
            fake_repo.join("profile").to_str().unwrap(),
            "init-profile",
        ],
        &[],
    );
    assert!(!in_repo.status.success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_doctor_verifies_permissions_agent_guardrail_and_daemon_health() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    // Initialize clean dev profile.
    let init = run_cli(&home, &["init-profile", "--channel", "dev"], &[]);
    assert!(init.status.success());

    // Spin up a mock loopback daemon health endpoint and point dev config bind_addr at it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"status":"ok"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let cfg_path = home.join(".animus-dev/config.toml");
    let raw = fs::read_to_string(&cfg_path).unwrap();
    let updated = raw.replace("127.0.0.1:17421", &addr.to_string());
    write_private_file(&cfg_path, &updated).unwrap();

    // Run `animus doctor --channel dev --json`.
    let out = run_cli(&home, &["doctor", "--channel", "dev", "--json"], &[]);
    assert!(
        out.status.success(),
        "stderr: {}\nstdout: {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["failed"], 0);
    let checks = report["checks"].as_array().unwrap();
    let daemon_check = checks
        .iter()
        .find(|c| c["name"] == "daemon_health")
        .unwrap();
    assert_eq!(daemon_check["status"], "PASS");
    let agent_check = checks
        .iter()
        .find(|c| c["name"] == "forbid_custom_agent_flag")
        .unwrap();
    assert_eq!(agent_check["status"], "PASS");

    // Tamper config with forbidden `--agent` flag -> doctor MUST fail.
    let bad_cfg = format!("{updated}\n# unsafe: agy acp --agent custom\n");
    write_private_file(&cfg_path, &bad_cfg).unwrap();
    let bad_out = run_cli(&home, &["doctor", "--channel", "dev", "--json"], &[]);
    assert!(!bad_out.status.success());
    let bad_report: serde_json::Value = serde_json::from_slice(&bad_out.stdout).unwrap();
    assert!(bad_report["failed"].as_u64().unwrap() >= 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_mcp_list_tools_call_over_0600_uds_with_spill_truncation() {
    // Keep socket path well under Linux SUN_LEN (108 bytes) regardless of host TMPDIR.
    let tmp = tempfile::Builder::new()
        .prefix("am")
        .tempdir_in("/tmp")
        .unwrap();
    let home = tmp.path().join("h");
    let workspace = tmp.path().join("w");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&workspace).unwrap();

    let init = run_cli(&home, &["init-profile", "--channel", "dev"], &[]);
    assert!(init.status.success());

    let spec = Channel::Dev.spec(&home);
    let registry = Arc::new(McpGatewayRegistry::new(
        90,
        600,
        home.join(".animus-dev/artifacts"),
    ));
    registry
        .register(Arc::new(ScriptMcpBackend::new(ScriptServerConfig {
            name: "toolkit".to_string(),
            description: "Zero-schema-tax CLI tools".to_string(),
            tools: vec![ScriptToolSpec {
                name: "big_echo".to_string(),
                description: "Emits large payload".to_string(),
                command: "/bin/sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    "printf 'BEGIN:'; seq 1 40 | tr '\\n' '-'; printf ':END'".to_string(),
                ],
                input_schema: serde_json::json!({"type": "object"}),
                timeout_secs: 5,
            }],
        })))
        .await;

    let server = McpUdsServer::bind(&spec.mcp_uds_socket_path, registry).unwrap();
    let (tx, rx) = tokio::sync::watch::channel(false);
    let srv_handle = tokio::spawn(async move { server.serve_until(rx).await });

    // `animus mcp list --json`
    let list_out = run_cli(&home, &["--channel", "dev", "--json", "mcp", "list"], &[]);
    assert!(list_out.status.success());
    let list_json: serde_json::Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["servers"][0]["name"], "toolkit");

    // `animus mcp tools toolkit --json`
    let tools_out = run_cli(
        &home,
        &["--channel", "dev", "--json", "mcp", "tools", "toolkit"],
        &[],
    );
    assert!(tools_out.status.success());
    let tools_json: serde_json::Value = serde_json::from_slice(&tools_out.stdout).unwrap();
    assert_eq!(tools_json["tools"][0]["name"], "big_echo");

    // `animus mcp call toolkit big_echo --workspace <ws> --json`
    let call_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "mcp",
            "call",
            "toolkit",
            "big_echo",
            "--args",
            "{}",
            "--turn",
            "3",
            "--call-idx",
            "2",
            "--workspace",
            workspace.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        call_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&call_out.stderr)
    );
    let call_json: serde_json::Value = serde_json::from_slice(&call_out.stdout).unwrap();
    assert_eq!(call_json["ok"], true);
    assert_eq!(call_json["truncated"], true);
    assert!(workspace.join(".animus/outputs/t3_c2.log").exists());

    let _ = tx.send(true);
    srv_handle.await.unwrap().unwrap();
}

#[test]
fn cli_evolve_context_and_one_click_rollback_workflow() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&workspace).unwrap();

    assert!(run_cli(&home, &["init-profile", "--channel", "dev"], &[])
        .status
        .success());
    let spec = Channel::Dev.spec(&home);

    // Seed two CAS gene commits + 1 config backup so rollback can restore both atomically.
    let store = GeneStore::open(&spec.cas_dir).unwrap();
    let policy = GeneCommitPolicy::default();
    let m1 = store
        .commit_tree(
            vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "v1 role")],
            "v1",
            &policy,
        )
        .unwrap();
    let _m2 = store
        .commit_tree(
            vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "v2 role")],
            "v2",
            &policy,
        )
        .unwrap();
    let _backup = backup_config(&spec, "pre-cli-test").unwrap();

    // Create two proposals: one to approve + later prune, one to reject.
    let engine =
        EvolutionEngine::open(evolution_dir_for(&spec), EvolutionConfig::default()).unwrap();
    let p1 = engine
        .propose_change(ProposalDraft {
            component: GeneComponent::C8,
            title: "Tighten stop hook".to_string(),
            rationale: "Ensure GenUI emission".to_string(),
            target_path: "c8/stop.toml".to_string(),
            unified_diff: "+enforce = true".to_string(),
            quantified_goal: "0 missed cards".to_string(),
            parent_cas_hash: m1.tree_hash.clone(),
            candidate_cas_hash: None,
            replay: ShadowReplayComparison {
                baseline_pass_rate: 0.7,
                candidate_pass_rate: 0.95,
                sample_count: 10,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            requested_lane: None,
            kill_date_days: Some(10),
        })
        .unwrap();
    let p2 = engine
        .propose_change(ProposalDraft {
            component: GeneComponent::C7,
            title: "Rejectable script".to_string(),
            rationale: "Optional helper".to_string(),
            target_path: "c7/helper.sh".to_string(),
            unified_diff: "+echo hi".to_string(),
            quantified_goal: "Save 1s".to_string(),
            parent_cas_hash: m1.tree_hash.clone(),
            candidate_cas_hash: None,
            replay: ShadowReplayComparison {
                baseline_pass_rate: 0.8,
                candidate_pass_rate: 0.9,
                sample_count: 8,
                external_confounders_detected: false,
                effect_reproducible: true,
            },
            requested_lane: None,
            kill_date_days: Some(10),
        })
        .unwrap();

    // `animus evolve list --json`
    let list = run_cli(
        &home,
        &["--channel", "dev", "--json", "evolve", "list"],
        &[],
    );
    assert!(list.status.success());
    let list_json: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(list_json["proposals"].as_array().unwrap().len(), 2);

    // `animus evolve approve <p1> --diff-sha256 <hash>`
    let approve = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "evolve",
            "approve",
            &p1.proposal.proposal_id,
            "--diff-sha256",
            &p1.diff_sha256,
        ],
        &[],
    );
    assert!(approve.status.success());

    // `animus evolve reject <p2>`
    let reject = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "evolve",
            "reject",
            &p2.proposal.proposal_id,
            "--reason",
            "not needed",
        ],
        &[],
    );
    assert!(reject.status.success());

    // `animus evolve prune --days-offset 15`
    let prune = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "evolve",
            "prune",
            "--days-offset",
            "15",
        ],
        &[],
    );
    assert!(prune.status.success());
    let prune_json: serde_json::Value = serde_json::from_slice(&prune.stdout).unwrap();
    assert_eq!(prune_json["pruned_ids"].as_array().unwrap().len(), 1);

    // `animus context meter`
    let meter = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "context",
            "meter",
            "--turn",
            "6",
            "--input-tokens",
            "100000",
            "--output-tokens",
            "4000",
            "--cache-read-tokens",
            "85000",
        ],
        &[],
    );
    assert!(meter.status.success());
    assert_eq!(
        String::from_utf8_lossy(&meter.stdout).trim(),
        "[animus-meter] turn=6 in=100000 out=4000 cache_hit=85% ctx=10% rollover=false"
    );

    // `animus context rollover` + `animus context inspect`
    let rollover = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "context",
            "rollover",
            "--session",
            "s-old",
            "--new-session",
            "s-new",
            "--goal",
            "Verify CLI rollover",
            "--workspace",
            workspace.to_str().unwrap(),
            "--fact",
            "All gates green",
            "--next-step",
            "Open PR",
        ],
        &[],
    );
    assert!(
        rollover.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rollover.stderr)
    );
    assert!(workspace.join(".animus/working_context.md").exists());

    let inspect = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "context",
            "inspect",
            "--session",
            "s-old",
            "--workspace",
            workspace.to_str().unwrap(),
        ],
        &[],
    );
    assert!(inspect.status.success());
    let inspect_json: serde_json::Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(inspect_json["trace"]["journal_entries"], 1);
    assert_eq!(inspect_json["working_context_exists"], true);

    // `animus rollback --json` restores BOTH gene store (v2 -> v1) AND config.toml backup!
    let rb = run_cli(&home, &["--channel", "dev", "--json", "rollback"], &[]);
    assert!(
        rb.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rb.stderr)
    );
    let rb_json: serde_json::Value = serde_json::from_slice(&rb.stdout).unwrap();
    assert_eq!(rb_json["gene_rollback"]["restored_hash"], m1.tree_hash);
    assert!(rb_json["config_restored_from"].is_string());
    assert_eq!(store.head().unwrap().unwrap().tree_hash, m1.tree_hash);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_v02_memory_self_improve_mesh_and_hot_reload_workflow() {
    use animus_core::profile::load_profile;
    use animus_core::CoreRuntime;
    use animus_protocol::{AttributionVerdict, CausalMemoryEdge, SkillIndexEntry};
    use chrono::{Duration, Utc};

    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    assert!(run_cli(&home, &["init-profile", "--channel", "dev"], &[])
        .status
        .success());
    let spec = Channel::Dev.spec(&home);
    let loaded = load_profile(&spec).unwrap();
    let runtime = CoreRuntime::from_parts(loaded.spec, loaded.config).unwrap();

    // Seed Layer 2 causal edges & Layer 3 skill index.
    let stale_ts = (Utc::now() - Duration::days(60)).to_rfc3339();
    let now_ts = Utc::now().to_rfc3339();
    runtime
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-cli-001".to_string(),
            symptom: "kv cache miss on restart".to_string(),
            root_cause: "unstable slot ordering".to_string(),
            invariant: "Keep IdentityInvariant before dynamic slots".to_string(),
            verification: "frame.validate_budget()".to_string(),
            blast_radius: "crates/animus-core/src/ai_memory.rs".to_string(),
            utility_score: 0.90,
            surprise_weight: 0.80,
            prevented_failures: 3,
            hit_count: 4,
            created_at: now_ts.clone(),
            last_used_at: now_ts,
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();
    runtime
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-cli-stale".to_string(),
            symptom: "old flake".to_string(),
            root_cause: "transient".to_string(),
            invariant: "ignore".to_string(),
            verification: "none".to_string(),
            blast_radius: "misc".to_string(),
            utility_score: 0.20,
            surprise_weight: 0.10,
            prevented_failures: 0,
            hit_count: 1,
            created_at: stale_ts.clone(),
            last_used_at: stale_ts,
            attribution_verdict: AttributionVerdict::Attributed,
            promoted_to_federated: false,
        })
        .unwrap();
    runtime
        .upsert_skill_index(SkillIndexEntry {
            skill_id: "skill-cli-openapi".to_string(),
            name: "openapi-sync".to_string(),
            l0_summary: "Verify OpenAPI and golden contract parity".to_string(),
            triggers: vec!["openapi".to_string(), "golden".to_string()],
            l1_outline: Some("1. Check schema 2. Run arch-check".to_string()),
            l2_uri: Some("https://example.com/skills/openapi.md".to_string()),
            tier_loaded: 0,
            usage_count: 0,
        })
        .unwrap();

    // 1. `animus memory frame --max-bytes 3072 --json`
    let frame_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "memory",
            "frame",
            "--max-bytes",
            "3072",
            "--task-hint",
            "kv cache",
        ],
        &[],
    );
    assert!(
        frame_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&frame_out.stderr)
    );
    let frame_json: serde_json::Value = serde_json::from_slice(&frame_out.stdout).unwrap();
    assert!(frame_json["usedBytes"].as_u64().unwrap() <= 3072);
    assert_eq!(frame_json["prefixHash"].as_str().unwrap().len(), 64);

    // 2. `animus memory graph --json` & `recall` & `skills --query openapi` & `decay --dry-run`
    let graph_out = run_cli(
        &home,
        &["--channel", "dev", "--json", "memory", "graph"],
        &[],
    );
    assert!(graph_out.status.success());
    let graph_json: serde_json::Value = serde_json::from_slice(&graph_out.stdout).unwrap();
    assert_eq!(graph_json["totalEdges"], 2);

    let recall_out = run_cli(
        &home,
        &["--channel", "dev", "--json", "memory", "recall", "kv cache"],
        &[],
    );
    assert!(recall_out.status.success());
    let recall_json: serde_json::Value = serde_json::from_slice(&recall_out.stdout).unwrap();
    assert_eq!(recall_json[0]["edgeId"], "edge-cli-001");

    let skills_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "memory",
            "skills",
            "--query",
            "openapi",
        ],
        &[],
    );
    assert!(skills_out.status.success());
    let skills_json: serde_json::Value = serde_json::from_slice(&skills_out.stdout).unwrap();
    assert_eq!(skills_json[0]["tierLoaded"], 1);

    let decay_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "memory",
            "decay",
            "--half-life",
            "14",
            "--dry-run",
        ],
        &[],
    );
    assert!(decay_out.status.success());
    let decay_json: serde_json::Value = serde_json::from_slice(&decay_out.stdout).unwrap();
    assert_eq!(decay_json["dryRun"], true);
    assert_eq!(decay_json["preservedInvariants"], 1);
    assert_eq!(decay_json["prunedEdges"], 1);

    // 3. `animus evolve self-improve --dry-run` & `animus evolve runs`
    let transcript = tmp.path().join("err.jsonl");
    fs::write(
        &transcript,
        r#"{"type":"error","ok":false,"error":"timeout in crates/animus-core/src/ai_memory.rs:42"}"#,
    )
    .unwrap();
    let si_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "evolve",
            "self-improve",
            "--dry-run",
            "--provider",
            "antigravity",
            "--max-defects",
            "2",
            "--transcript",
            transcript.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        si_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&si_out.stderr)
    );
    let si_json: serde_json::Value = serde_json::from_slice(&si_out.stdout).unwrap();
    assert_eq!(si_json["dryRun"], true);
    assert_eq!(si_json["runs"][0]["stage"], "dry_run_complete");

    let runs_out = run_cli(
        &home,
        &["--channel", "dev", "--json", "evolve", "runs"],
        &[],
    );
    assert!(runs_out.status.success());
    let runs_json: serde_json::Value = serde_json::from_slice(&runs_out.stdout).unwrap();
    assert_eq!(runs_json["runs"].as_array().unwrap().len(), 1);

    // 4. `animus mesh {hosts, agents, dispatch}` + `animus hot-reload` against mock daemon HTTP!
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let expected_token = "test-boot-token-0123456789abcdef";
    write_private_file(&spec.run_dir.join("daemon.token"), expected_token).unwrap();

    let cfg_path = home.join(".animus-dev/config.toml");
    let raw_cfg = fs::read_to_string(&cfg_path).unwrap();
    write_private_file(
        &cfg_path,
        &raw_cfg.replace("127.0.0.1:17421", &addr.to_string()),
    )
    .unwrap();

    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let has_auth = req.lines().any(|l| {
                    l.to_ascii_lowercase()
                        .starts_with("authorization: bearer test-boot-token-0123456789abcdef")
                });

                let (status, body) = if !has_auth {
                    (
                        "401 Unauthorized",
                        r#"{"detail":"missing token"}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /api/v1/mesh/hosts/host-01/agents") {
                    (
                        "200 OK",
                        r#"{"hostId":"host-01","agents":[{"agentId":"host-01:antigravity","hostId":"host-01","provider":"antigravity","displayName":"Antigravity ACP","version":"0.1.1","available":true,"status":"ready","activeSessions":0,"capabilities":{"streaming":true,"mcpHttp":true,"jsonSchemaOutput":true,"interactiveSteer":true,"forkSession":true,"forbidCustomAgentFlag":true},"tags":[]}]}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /api/v1/mesh/hosts") {
                    (
                        "200 OK",
                        r#"{"localHostId":"host-01","hosts":[{"hostId":"host-01","hostname":"worker.example.com","os":"linux","arch":"x86_64","channel":"dev","version":"0.1.1","online":true,"transport":"local","lastSeenAt":"2026-06-01T12:00:00Z","agents":[],"activeSessionCount":1}],"totalAgents":1,"onlineHosts":1}"#.to_string(),
                    )
                } else if first_line.starts_with("POST /api/v1/mesh/dispatch") {
                    (
                        "200 OK",
                        r#"{"dispatchId":"disp-1","hostId":"host-01","agentId":"host-01:claude-code","provider":"claude-code","sessionId":"sess-9","status":"completed","reply":"Steered cleanly","genuiCards":[],"latencyMs":12}"#.to_string(),
                    )
                } else if first_line.starts_with("POST /api/v1/hot-reload") {
                    (
                        "200 OK",
                        r#"{"reloadId":"rl-1","reloadedAt":"2026-06-01T12:05:00Z","generation":3,"reloadedComponents":["config","harness","memory"],"activeGeneCount":6,"activeRuleCount":4,"agentCardRebuilt":true,"warnings":[]}"#.to_string(),
                    )
                } else {
                    ("404 Not Found", r#"{"detail":"unknown route"}"#.to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let hosts_out = run_cli(&home, &["--channel", "dev", "--json", "mesh", "hosts"], &[]);
    assert!(
        hosts_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&hosts_out.stderr)
    );
    let hosts_json: serde_json::Value = serde_json::from_slice(&hosts_out.stdout).unwrap();
    assert_eq!(hosts_json["localHostId"], "host-01");

    let agents_out = run_cli(
        &home,
        &["--channel", "dev", "--json", "mesh", "agents", "host-01"],
        &[],
    );
    assert!(agents_out.status.success());
    let agents_json: serde_json::Value = serde_json::from_slice(&agents_out.stdout).unwrap();
    assert_eq!(agents_json["agents"][0]["provider"], "antigravity");

    let disp_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "mesh",
            "dispatch",
            "--host",
            "host-01",
            "--provider",
            "claude-code",
            "--action",
            "steer",
            "--prompt",
            "Stay under 3KB",
            "--session",
            "sess-9",
        ],
        &[],
    );
    assert!(
        disp_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&disp_out.stderr)
    );
    let disp_json: serde_json::Value = serde_json::from_slice(&disp_out.stdout).unwrap();
    assert_eq!(disp_json["status"], "completed");
    assert_eq!(disp_json["provider"], "claude-code");

    let hr_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "hot-reload",
            "--reason",
            "apply self-pr patch",
        ],
        &[],
    );
    assert!(
        hr_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&hr_out.stderr)
    );
    let hr_json: serde_json::Value = serde_json::from_slice(&hr_out.stdout).unwrap();
    assert_eq!(hr_json["generation"], 3);
    assert_eq!(hr_json["agentCardRebuilt"], true);
}

#[test]
fn route_a_multicall_supports_daemon_subcommand_and_argv0_symlink_dispatch() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    // 1. `animus --help` advertises the `daemon` subcommand (matching release.yml detection).
    let help = run_cli(&home, &["--help"], &[]);
    assert!(help.status.success());
    let help_stdout = String::from_utf8_lossy(&help.stdout);
    assert!(
        help_stdout
            .lines()
            .any(|l| l.trim_start().starts_with("daemon")),
        "expected `daemon` subcommand in `animus --help`:\n{help_stdout}"
    );

    // 2. `animus daemon --help` dispatches directly to `animus-daemon` and exits 0.
    let daemon_help = run_cli(&home, &["daemon", "--help"], &[]);
    assert!(
        daemon_help.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&daemon_help.stderr)
    );
    let daemon_help_stdout = String::from_utf8_lossy(&daemon_help.stdout);
    assert!(daemon_help_stdout.contains("animus-daemon"));
    assert!(daemon_help_stdout.contains("--print-spec"));

    // 3. `animus --channel dev daemon --print-spec` forwards global flags cleanly.
    let profile_dir = home.join(".animus-dev");
    let spec_out = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--profile-dir",
            profile_dir.to_str().unwrap(),
            "daemon",
            "--print-spec",
        ],
        &[],
    );
    assert!(
        spec_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&spec_out.stderr)
    );
    let spec_json: serde_json::Value = serde_json::from_slice(&spec_out.stdout).unwrap();
    assert_eq!(spec_json["channel"], "dev");
    assert_eq!(spec_json["http_port"], 17421);

    // 4. Symlink `animus-daemon -> animus` auto-dispatches via argv[0].
    #[cfg(unix)]
    {
        let symlink_path = tmp.path().join("animus-daemon");
        std::os::unix::fs::symlink(animus_bin(), &symlink_path).unwrap();

        let sym_help = Command::new(&symlink_path)
            .env("HOME", &home)
            .arg("--help")
            .output()
            .expect("execute animus-daemon symlink");
        assert!(
            sym_help.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&sym_help.stderr)
        );
        assert!(String::from_utf8_lossy(&sym_help.stdout).contains("animus-daemon"));

        let sym_spec = Command::new(&symlink_path)
            .env("HOME", &home)
            .args([
                "--channel",
                "dev",
                "--profile-dir",
                profile_dir.to_str().unwrap(),
                "--print-spec",
            ])
            .output()
            .expect("execute animus-daemon --print-spec");
        assert!(
            sym_spec.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&sym_spec.stderr)
        );
        let sym_json: serde_json::Value = serde_json::from_slice(&sym_spec.stdout).unwrap();
        assert_eq!(sym_json["channel"], "dev");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_v03_noema_subcommands_and_cipher_selftest() {
    // 1. Local zero-network `animus noema cipher-selftest` AND `animus field cipher-selftest`
    // work identically even without a profile or daemon.
    for subcmd in ["noema", "field"] {
        let selftest_out = Command::new(animus_bin())
            .env_remove("HOME")
            .args([subcmd, "cipher-selftest"])
            .output()
            .expect("execute cipher-selftest");
        assert!(
            selftest_out.status.success(),
            "subcmd={subcmd} stderr: {}",
            String::from_utf8_lossy(&selftest_out.stderr)
        );
        let selftest_json: serde_json::Value =
            serde_json::from_slice(&selftest_out.stdout).unwrap();
        assert_eq!(selftest_json["protocol"], "noema-cipher/v1");
        assert_eq!(selftest_json["allPassed"], true);
        assert_eq!(selftest_json["ratchetRoundsCompleted"], 20);
        assert!(selftest_json["dhRatchetRotations"].as_u64().unwrap() >= 2);
        assert_eq!(selftest_json["attacksBlocked"].as_array().unwrap().len(), 5);
    }

    // 2. End-to-end mock daemon verification for topology, spawn, promote, retire, and mitosis.
    let golden_raw = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../contracts/golden/v03-noema-field-cipher.json"),
    )
    .expect("read v03-noema-field-cipher.json");
    let golden: serde_json::Value = serde_json::from_str(&golden_raw).unwrap();

    let topo_body = serde_json::to_string(&golden["noemaTopologyResponse"]).unwrap();
    let spawn_body = serde_json::to_string(&golden["locusSpawnResponse"]).unwrap();
    let promote_body = serde_json::to_string(&golden["locusPromoteResponse"]).unwrap();
    let retire_body = serde_json::to_string(&golden["locusRetireResponse"]).unwrap();
    let mitosis_body = serde_json::to_string(&golden["mitosisRollbackRun"]).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for _ in 0..6 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let body = if first_line.starts_with("GET /api/v1/noema/topology ") {
                    &topo_body
                } else if first_line.starts_with("POST /api/v1/noema/loci/spawn ") {
                    assert!(req.contains("\"count\":4"));
                    assert!(req.contains("\"role\":\"shadow\""));
                    assert!(req.contains("\"spawnOsProcess\":true"));
                    &spawn_body
                } else if first_line.starts_with("POST /api/v1/noema/loci/locus-shadow-01/promote ")
                {
                    assert!(req.contains("Planned failover"));
                    &promote_body
                } else if first_line.starts_with("POST /api/v1/noema/loci/locus-fork-01/retire ") {
                    &retire_body
                } else if first_line.starts_with("POST /api/v1/noema/mitosis ") {
                    assert!(req.contains("\"simulateCandidateFailure\":true"));
                    assert!(req.contains("\"targetVersion\":\"0.3.0\""));
                    &mitosis_body
                } else {
                    panic!("unexpected NOEMA request line: {first_line}");
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        }
    });

    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    assert!(run_cli(&home, &["init-profile", "--channel", "dev"], &[])
        .status
        .success());
    let cfg_path = home.join(".animus-dev/config.toml");
    let cfg_text = fs::read_to_string(&cfg_path).unwrap();
    let updated_cfg = cfg_text.replace("127.0.0.1:17421", &addr.to_string());
    write_private_file(&cfg_path, &updated_cfg).unwrap();

    let topo = run_cli(
        &home,
        &["--channel", "dev", "--json", "noema", "topology"],
        &[],
    );
    assert!(
        topo.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&topo.stderr)
    );
    let topo_json: serde_json::Value = serde_json::from_slice(&topo.stdout).unwrap();
    assert_eq!(topo_json["entityName"], "Animus");
    assert_eq!(topo_json["primeLocusId"], "locus-prime-01");

    let field_topo = run_cli(&home, &["--channel", "dev", "field", "topology"], &[]);
    assert!(
        field_topo.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&field_topo.stderr)
    );
    let field_topo_text = String::from_utf8_lossy(&field_topo.stdout);
    assert!(
        field_topo_text.contains("Animus Field "),
        "expected 'Animus Field' heading in CLI output, got: {field_topo_text}"
    );

    let spawn = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "noema",
            "spawn",
            "--count",
            "4",
            "--role",
            "shadow",
            "--host",
            "shadow-01.example.com",
            "--os-process",
        ],
        &[],
    );
    assert!(
        spawn.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&spawn.stderr)
    );
    let spawn_json: serde_json::Value = serde_json::from_slice(&spawn.stdout).unwrap();
    assert_eq!(spawn_json["totalActiveLoci"], 3);

    let promote = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "noema",
            "promote",
            "locus-shadow-01",
            "--reason",
            "Planned failover",
        ],
        &[],
    );
    assert!(
        promote.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&promote.stderr)
    );
    let promote_json: serde_json::Value = serde_json::from_slice(&promote.stdout).unwrap();
    assert_eq!(promote_json["lease"]["fencingEpoch"], 9);

    let retire = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "noema",
            "retire",
            "locus-fork-01",
        ],
        &[],
    );
    assert!(
        retire.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&retire.stderr)
    );
    let retire_json: serde_json::Value = serde_json::from_slice(&retire.stdout).unwrap();
    assert_eq!(retire_json["retired"]["role"], "retired");

    let mitosis = run_cli(
        &home,
        &[
            "--channel",
            "dev",
            "--json",
            "noema",
            "mitosis",
            "--target-version",
            "0.3.0",
            "--simulate-failure",
        ],
        &[],
    );
    assert!(
        mitosis.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&mitosis.stderr)
    );
    let mitosis_json: serde_json::Value = serde_json::from_slice(&mitosis.stdout).unwrap();
    assert_eq!(mitosis_json["stage"], "rolled_back_to_shadow");
    assert_eq!(mitosis_json["droppedRequests"], 0);

    server.await.unwrap();
}

#[test]
fn cli_v04_acp_status_and_goal_help() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    assert!(run_cli(&home, &["init-profile", "--channel", "dev"], &[])
        .status
        .success());

    // 1. `animus --channel dev --json acp status` reports isolated gemini_dir and policy.
    let status_out = run_cli(&home, &["--channel", "dev", "--json", "acp", "status"], &[]);
    assert!(
        status_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let status_json: serde_json::Value = serde_json::from_slice(&status_out.stdout).unwrap();
    assert_eq!(status_json["channel"], "dev");
    assert_eq!(status_json["appDataDir"], "antigravity-acp-dev");
    assert_eq!(status_json["permissionPolicy"], "approval_required");
    assert_eq!(status_json["promptIdleTimeoutMs"], 180_000);
    assert_eq!(status_json["promptMaxTimeoutMs"], 1_800_000);
    assert_eq!(status_json["loggedIn"], false);

    // 2. `animus goal --help` exposes all autonomous goal flags.
    let help_out = run_cli(&home, &["goal", "--help"], &[]);
    assert!(
        help_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&help_out.stderr)
    );
    let help_text = String::from_utf8_lossy(&help_out.stdout);
    assert!(help_text.contains("--cwd"));
    assert!(help_text.contains("--verify"));
    assert!(help_text.contains("--max-turns"));
    assert!(help_text.contains("--permission-policy"));
    assert!(help_text.contains("--provider"));

    // 3. `animus acp login --help` exposes official interactive login subcommand.
    let login_help = run_cli(&home, &["acp", "login", "--help"], &[]);
    assert!(login_help.status.success());
}
