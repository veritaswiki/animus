//! L1 static-hygiene & UTF-8 / boundary-length CLI invariants for the `animus` binary.

use std::path::Path;
use std::process::{Command, Output};

fn run_animus(home: &Path, profile_dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_animus"))
        .env("HOME", home)
        .arg("--channel")
        .arg("dev")
        .arg("--profile-dir")
        .arg(profile_dir)
        .args(args)
        .output()
        .expect("failed to execute animus CLI binary")
}

fn assert_no_panic(output: &Output, context: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("byte index"),
        "{context}: CLI panicked!\nstatus={:?}\nstderr={stderr}",
        output.status
    );
}

#[test]
fn doctor_json_on_isolated_temp_profile_succeeds_without_panicking() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-l1-doc-")
        .tempdir()
        .expect("create temp dir");
    let profile_dir = tmp.path().join("profile-dev");

    // Initialize isolated profile first so config.toml exists and is read via tokio::fs.
    let init_out = run_animus(tmp.path(), &profile_dir, &["init-profile", "--json"]);
    assert_no_panic(&init_out, "init-profile --json");
    assert!(
        init_out.status.success(),
        "init-profile --json failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    let doctor_out = run_animus(tmp.path(), &profile_dir, &["doctor", "--json"]);
    assert_no_panic(&doctor_out, "doctor --json");
    assert!(
        doctor_out.status.success(),
        "doctor --json failed: {}",
        String::from_utf8_lossy(&doctor_out.stderr)
    );

    let report: serde_json::Value = serde_json::from_slice(&doctor_out.stdout)
        .expect("doctor --json stdout must be valid JSON");
    assert_eq!(report["failed"], 0, "unexpected doctor failures: {report}");
    assert!(
        report["checks"].is_array() && !report["checks"].as_array().unwrap().is_empty(),
        "doctor report must include checks: {report}"
    );
}

#[test]
fn multibyte_utf8_and_boundary_length_cli_args_never_panic() {
    let tmp = tempfile::Builder::new()
        .prefix("animus-l1-utf8-")
        .tempdir()
        .expect("create temp dir");
    let profile_dir = tmp.path().join("profile-dev");

    let init_out = run_animus(tmp.path(), &profile_dir, &["init-profile"]);
    assert_no_panic(&init_out, "init-profile");
    assert!(
        init_out.status.success(),
        "init-profile failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    // Boundary max-bytes values with multi-byte CJK and emoji strings.
    for max_bytes in ["0", "1", "7", "16", "256"] {
        let out = run_animus(
            tmp.path(),
            &profile_dir,
            &[
                "memory",
                "frame",
                "--max-bytes",
                max_bytes,
                "--goal",
                "修复🚀多字节UTF-8边界测试",
                "--task-hint",
                "中文与Emoji🦀境界",
            ],
        );
        assert_no_panic(&out, &format!("memory frame --max-bytes {max_bytes}"));
        assert!(
            out.status.success(),
            "memory frame --max-bytes {max_bytes} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Recall and skills with multi-byte UTF-8 queries and zero/small limits.
    let recall_out = run_animus(
        tmp.path(),
        &profile_dir,
        &["memory", "recall", "🚀中文查询边界测试", "--limit", "0"],
    );
    assert_no_panic(&recall_out, "memory recall utf8 limit 0");
    assert!(
        recall_out.status.success(),
        "memory recall failed: {}",
        String::from_utf8_lossy(&recall_out.stderr)
    );

    let skills_out = run_animus(
        tmp.path(),
        &profile_dir,
        &["memory", "skills", "--query", "技能🦀触发", "--limit", "0"],
    );
    assert_no_panic(&skills_out, "memory skills utf8 limit 0");
    assert!(
        skills_out.status.success(),
        "memory skills failed: {}",
        String::from_utf8_lossy(&skills_out.stderr)
    );

    // Short multi-byte UTF-8 target hash on rollback must return a clean error rather than panicking.
    let rollback_out = run_animus(
        tmp.path(),
        &profile_dir,
        &["rollback", "--target", "短🦀", "--genes-only"],
    );
    assert_no_panic(&rollback_out, "rollback with short utf8 target");
}
