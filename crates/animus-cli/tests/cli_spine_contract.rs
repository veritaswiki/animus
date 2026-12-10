use std::path::Path;
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use serde_json::Value;

fn run_animus(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_animus"))
        .env("HOME", home)
        .env_remove("ANIMUS_CHANNEL")
        .env_remove("ANIMUS_PROFILE_DIR")
        .args(args)
        .output()
        .expect("failed to execute animus CLI binary")
}

fn assert_no_panic(output: &Output, context: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("byte index"),
        "{context}: CLI panicked\nstatus={:?}\nstderr={stderr}",
        output.status
    );
}

fn assert_success_json(output: &Output, context: &str) -> Value {
    assert_no_panic(output, context);
    assert!(
        output.status.success(),
        "{context} failed: status={:?}\nstdout={}\nstderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "{context}: invalid JSON stdout: {err}\nstdout={}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn subcommands_slice(node: &Value) -> &[Value] {
    node.get("subcommands")
        .or_else(|| node.get("command").and_then(|c| c.get("subcommands")))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn resolved_command_name(node: &Value) -> Option<&str> {
    node.get("name")
        .or_else(|| node.get("command").and_then(|c| c.get("name")))
        .and_then(Value::as_str)
}

fn search_entries(value: &Value) -> &[Value] {
    value
        .get("matches")
        .or_else(|| value.get("results"))
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn entry_matches_path(entry: &Value, expected_tokens: &[&str]) -> bool {
    let candidate = entry
        .get("full_command")
        .or_else(|| entry.get("path"))
        .or_else(|| entry.get("command"))
        .or_else(|| entry.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    expected_tokens.iter().all(|tok| candidate.contains(tok))
}

fn task_field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value
        .get(key)
        .or_else(|| value.get("task").and_then(|task| task.get(key)))
}

fn list_count(value: &Value, key: &str) -> Option<u64> {
    value
        .get(key)
        .or_else(|| value.get("summary").and_then(|s| s.get(key)))
        .or_else(|| value.get("counts").and_then(|c| c.get(key)))
        .and_then(Value::as_u64)
}

#[test]
fn schema_and_search_emit_deterministic_live_clap_json() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-spine-schema-")
        .tempdir()
        .expect("tempdir");

    let out1 = run_animus(tmp.path(), &["schema", "--json"]);
    let schema = assert_success_json(&out1, "schema --json");
    assert_eq!(schema["schema_version"], "1");
    assert_eq!(schema["binary"], "animus");

    let subcmds = subcommands_slice(&schema);
    let names: Vec<&str> = subcmds
        .iter()
        .filter_map(|c| c.get("name").and_then(Value::as_str))
        .collect();
    for expected in [
        "schema", "search", "task", "gate", "memory", "channel", "doctor", "rollback",
    ] {
        assert!(
            names.contains(&expected),
            "schema --json missing '{expected}': {names:?}"
        );
    }

    let memory_cmd = subcmds
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some("memory"))
        .expect("memory subcommand present");
    let aliases: Vec<&str> = memory_cmd
        .get("aliases")
        .and_then(Value::as_array)
        .expect("memory aliases array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        aliases.contains(&"mem"),
        "memory aliases missing 'mem': {aliases:?}"
    );

    let out2 = run_animus(tmp.path(), &["schema", "--json"]);
    assert_no_panic(&out2, "schema --json repeat");
    assert!(out2.status.success());
    assert_eq!(
        out1.stdout, out2.stdout,
        "schema --json must be byte-identical"
    );

    for query in ["memory", "mem"] {
        let doc = assert_success_json(
            &run_animus(tmp.path(), &["schema", query, "--json"]),
            &format!("schema {query} --json"),
        );
        assert_eq!(
            resolved_command_name(&doc),
            Some("memory"),
            "schema {query}: {doc}"
        );
        let mem_subcmds: Vec<&str> = subcommands_slice(&doc)
            .iter()
            .filter_map(|c| c.get("name").and_then(Value::as_str))
            .collect();
        for expected in ["frame", "graph", "recall", "decay", "skills"] {
            assert!(
                mem_subcmds.contains(&expected),
                "schema {query} missing '{expected}': {mem_subcmds:?}"
            );
        }
    }

    let missing_out = run_animus(tmp.path(), &["schema", "nonexistent", "--json"]);
    assert_no_panic(&missing_out, "schema nonexistent --json");
    assert!(
        !missing_out.status.success(),
        "schema nonexistent --json must fail cleanly"
    );

    let task_search = assert_success_json(
        &run_animus(tmp.path(), &["search", "--json", "task"]),
        "search --json task",
    );
    let task_matches = search_entries(&task_search);
    for sub in ["claim", "report", "status", "list"] {
        assert!(
            task_matches
                .iter()
                .any(|e| entry_matches_path(e, &["task", sub])),
            "search task missing 'task {sub}': {task_search}"
        );
    }

    let gate_search = assert_success_json(
        &run_animus(tmp.path(), &["search", "--json", "gate"]),
        "search --json gate",
    );
    let gate_matches = search_entries(&gate_search);
    assert!(
        gate_matches
            .iter()
            .any(|e| entry_matches_path(e, &["gate", "check"])),
        "search gate missing 'gate check': {gate_search}"
    );
}

#[test]
fn mem_visible_alias_matches_memory_subcommand() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-spine-mem-")
        .tempdir()
        .expect("tempdir");

    let _ = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "init-profile", "--json"]),
        "init-profile dev",
    );

    let mem_frame = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "mem", "frame", "--json"]),
        "mem frame --json",
    );
    let memory_frame = assert_success_json(
        &run_animus(
            tmp.path(),
            &["--channel", "dev", "memory", "frame", "--json"],
        ),
        "memory frame --json",
    );

    assert!(mem_frame.is_object() && memory_frame.is_object());
    let max_key = if mem_frame.get("maxBytes").is_some() {
        "maxBytes"
    } else {
        "max_bytes"
    };
    let used_key = if mem_frame.get("usedBytes").is_some() {
        "usedBytes"
    } else {
        "used_bytes"
    };
    let prefix_key = if mem_frame.get("prefixHash").is_some() {
        "prefixHash"
    } else {
        "prefix_hash"
    };
    assert!(
        mem_frame.get(max_key).is_some() && mem_frame.get(used_key).is_some(),
        "mem_frame={mem_frame}"
    );
    assert_eq!(mem_frame[max_key], memory_frame[max_key]);
    assert_eq!(mem_frame[prefix_key], memory_frame[prefix_key]);
}

#[test]
fn task_ledger_claim_report_status_list_idempotency_permissions_and_stall_takeover() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-spine-task-")
        .tempdir()
        .expect("tempdir");

    let _ = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "init-profile", "--json"]),
        "init-profile dev",
    );

    let claim1 = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "claim",
                "--task-id",
                "t-1",
                "--owner",
                "agent-a",
                "--title",
                "Stage 0",
                "--lease-secs",
                "60",
                "--idempotency-key",
                "k1",
                "--json",
            ],
        ),
        "task claim t-1",
    );
    assert_eq!(
        task_field(&claim1, "deduplicated"),
        Some(&Value::Bool(false))
    );
    assert_eq!(task_field(&claim1, "attempt_count"), Some(&Value::from(1)));

    #[cfg(unix)]
    {
        let tasks_dir = tmp.path().join(".animus-dev").join("tasks");
        let ledger_file = tasks_dir.join("ledger.json");
        let dir_mode = std::fs::metadata(&tasks_dir)
            .expect("tasks dir")
            .permissions()
            .mode()
            & 0o777;
        let file_mode = std::fs::metadata(&ledger_file)
            .expect("ledger.json")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700, "tasks dir must be 0700, got {dir_mode:#o}");
        assert_eq!(
            file_mode, 0o600,
            "tasks/ledger.json must be 0600, got {file_mode:#o}"
        );
    }

    let claim1_dup = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "claim",
                "--task-id",
                "t-1",
                "--owner",
                "agent-a",
                "--title",
                "Stage 0",
                "--lease-secs",
                "60",
                "--idempotency-key",
                "k1",
                "--json",
            ],
        ),
        "task claim t-1 idempotent retry",
    );
    assert_eq!(
        task_field(&claim1_dup, "deduplicated"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        task_field(&claim1_dup, "attempt_count"),
        Some(&Value::from(1))
    );

    let competing = run_animus(
        tmp.path(),
        &[
            "--channel",
            "dev",
            "task",
            "claim",
            "--task-id",
            "t-1",
            "--owner",
            "agent-b",
            "--title",
            "Stage 0",
            "--lease-secs",
            "60",
            "--json",
        ],
    );
    assert_no_panic(&competing, "competing task claim before lease expiry");
    assert!(
        !competing.status.success(),
        "competing claim before lease expiry must fail"
    );

    let _ = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "claim",
                "--task-id",
                "t-stall",
                "--owner",
                "agent-a",
                "--title",
                "Stall Check",
                "--lease-secs",
                "1",
                "--json",
            ],
        ),
        "task claim t-stall",
    );

    thread::sleep(Duration::from_millis(1100));

    let stall_status = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "status",
                "--task-id",
                "t-stall",
                "--json",
            ],
        ),
        "task status t-stall",
    );
    assert_eq!(
        task_field(&stall_status, "is_stalled"),
        Some(&Value::Bool(true))
    );

    let takeover = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "claim",
                "--task-id",
                "t-stall",
                "--owner",
                "agent-b",
                "--title",
                "Stall Check",
                "--lease-secs",
                "60",
                "--json",
            ],
        ),
        "task claim t-stall takeover",
    );
    assert_eq!(
        task_field(&takeover, "stalled_takeover"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        task_field(&takeover, "attempt_count"),
        Some(&Value::from(2))
    );
    assert_eq!(task_field(&takeover, "stall_count"), Some(&Value::from(1)));

    let report = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "report",
                "--task-id",
                "t-1",
                "--owner",
                "agent-a",
                "--status",
                "completed",
                "--artifact",
                "out.json",
                "--json",
            ],
        ),
        "task report t-1 completed",
    );
    assert!(report.is_object());

    let listed = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "task", "list", "--json"]),
        "task list --json",
    );
    assert_eq!(list_count(&listed, "total"), Some(2), "list: {listed}");
    assert_eq!(list_count(&listed, "completed"), Some(1), "list: {listed}");
    assert_eq!(list_count(&listed, "active"), Some(1), "list: {listed}");
}

#[test]
fn gate_check_emits_deterministic_json_and_fails_closed_on_permission_violation() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-spine-gate-")
        .tempdir()
        .expect("tempdir");

    let _ = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "init-profile", "--json"]),
        "init-profile dev",
    );

    let pass_report = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "gate", "check", "--json"]),
        "gate check --json",
    );
    assert_eq!(pass_report["passed"], Value::Bool(true));
    assert_eq!(pass_report["summary"]["fail"], Value::from(0));

    #[cfg(unix)]
    {
        let config_path = tmp.path().join(".animus-dev").join("config.toml");
        std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o644))
            .expect("chmod config.toml 0644");

        let fail_out = run_animus(tmp.path(), &["--channel", "dev", "gate", "check", "--json"]);
        assert_no_panic(&fail_out, "gate check after chmod 0644");
        assert!(
            !fail_out.status.success(),
            "gate check must exit non-zero on 0644 config.toml"
        );

        let fail_report: Value =
            serde_json::from_slice(&fail_out.stdout).expect("gate failure JSON");
        assert_eq!(fail_report["passed"], Value::Bool(false));
        let checks = fail_report["checks"].as_array().expect("checks array");
        let perm_failed = checks.iter().any(|check| {
            let id = check
                .get("id")
                .or_else(|| check.get("name"))
                .and_then(Value::as_str);
            let status = check.get("status").and_then(Value::as_str);
            id == Some("profile_permissions") && status == Some("FAIL")
        });
        assert!(
            perm_failed,
            "expected profile_permissions FAIL: {fail_report}"
        );
    }
}

#[test]
fn stable_and_dev_dual_track_isolation_and_fail_closed_rollback() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-spine-dual-")
        .tempdir()
        .expect("tempdir");

    let _ = assert_success_json(
        &run_animus(
            tmp.path(),
            &["--channel", "stable", "init-profile", "--json"],
        ),
        "init-profile stable",
    );
    let _ = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "init-profile", "--json"]),
        "init-profile dev",
    );

    let stable_ch = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "stable", "channel", "--json"]),
        "channel stable --json",
    );
    let dev_ch = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "channel", "--json"]),
        "channel dev --json",
    );

    let stable_dir = stable_ch["profile_dir"]
        .as_str()
        .expect("stable profile_dir");
    let dev_dir = dev_ch["profile_dir"].as_str().expect("dev profile_dir");
    assert_ne!(stable_dir, dev_dir);
    assert!(stable_dir.ends_with(".animus"), "stable_dir={stable_dir}");
    assert!(dev_dir.ends_with(".animus-dev"), "dev_dir={dev_dir}");
    assert_eq!(stable_ch["http_port"], Value::from(17420));
    assert_eq!(dev_ch["http_port"], Value::from(17421));
    assert_ne!(stable_ch["macos_bundle_id"], dev_ch["macos_bundle_id"]);
    assert_ne!(stable_ch["systemd_service"], dev_ch["systemd_service"]);

    let _ = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "stable",
                "task",
                "claim",
                "--task-id",
                "stable-only",
                "--owner",
                "agent-stable",
                "--title",
                "Stable Track Task",
                "--lease-secs",
                "60",
                "--json",
            ],
        ),
        "task claim stable-only",
    );
    let _ = assert_success_json(
        &run_animus(
            tmp.path(),
            &[
                "--channel",
                "dev",
                "task",
                "claim",
                "--task-id",
                "dev-only",
                "--owner",
                "agent-dev",
                "--title",
                "Dev Track Task",
                "--lease-secs",
                "60",
                "--json",
            ],
        ),
        "task claim dev-only",
    );

    let stable_list = assert_success_json(
        &run_animus(
            tmp.path(),
            &["--channel", "stable", "task", "list", "--json"],
        ),
        "task list stable",
    );
    let dev_list = assert_success_json(
        &run_animus(tmp.path(), &["--channel", "dev", "task", "list", "--json"]),
        "task list dev",
    );

    let stable_tasks = stable_list["tasks"].as_array().expect("stable tasks array");
    let dev_tasks = dev_list["tasks"].as_array().expect("dev tasks array");
    assert_eq!(stable_tasks.len(), 1);
    assert_eq!(stable_tasks[0]["task_id"], "stable-only");
    assert_eq!(dev_tasks.len(), 1);
    assert_eq!(dev_tasks[0]["task_id"], "dev-only");

    let stable_profile_path = tmp.path().join(".animus");
    let stable_profile_str = stable_profile_path.to_str().expect("stable profile utf8");
    let cross_channel = run_animus(
        tmp.path(),
        &[
            "--channel",
            "dev",
            "--profile-dir",
            stable_profile_str,
            "channel",
        ],
    );
    assert_no_panic(&cross_channel, "cross-channel dev -> .animus");
    assert!(
        !cross_channel.status.success(),
        "cross-channel access must fail closed"
    );

    let stable_config_path = stable_profile_path.join("config.toml");
    let stable_config_before = std::fs::read(&stable_config_path).expect("read stable config");

    let rollback_out = run_animus(tmp.path(), &["--channel", "dev", "rollback", "--json"]);
    assert_no_panic(&rollback_out, "dev rollback with no backups");
    assert!(
        !rollback_out.status.success(),
        "rollback with no backups must fail closed"
    );

    let stable_config_after = std::fs::read(&stable_config_path).expect("read stable config after");
    assert_eq!(
        stable_config_before, stable_config_after,
        "failed dev rollback must not mutate stable"
    );
}
