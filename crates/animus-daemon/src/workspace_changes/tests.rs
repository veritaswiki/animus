use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;

use tempfile::tempdir;
use tokio::process::Command;

use super::git_exec::{run_git_readonly_with_limit, GIT_HARDENED_PREFIX_ARGS};
use super::inspect_workspace_changes;
use super::parser::{
    build_workspace_changes, merge_numstat, parse_porcelain_line, MAX_REPORTED_FILES,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn run_git_setup(dir: &Path, args: &[&str]) -> TestResult {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await?;
    assert!(status.success(), "git setup failed: {:?}", args);
    Ok(())
}

#[test]
fn parses_porcelain_statuses_utf8_renames_and_rejects_malformed() {
    assert_eq!(
        parse_porcelain_line(" M src/main.rs"),
        Some(("src/main.rs".to_string(), "M"))
    );
    assert_eq!(
        parse_porcelain_line("A  src/new.rs"),
        Some(("src/new.rs".to_string(), "A"))
    );
    assert_eq!(
        parse_porcelain_line(" D src/old.rs"),
        Some(("src/old.rs".to_string(), "D"))
    );
    assert_eq!(
        parse_porcelain_line("?? notes.md"),
        Some(("notes.md".to_string(), "?"))
    );
    assert_eq!(
        parse_porcelain_line("R  old.rs -> new.rs"),
        Some(("new.rs".to_string(), "M"))
    );
    assert_eq!(
        parse_porcelain_line("C  a.rs -> b.rs"),
        Some(("b.rs".to_string(), "M"))
    );
    assert_eq!(
        parse_porcelain_line("R  a -> b -> c.rs"),
        Some(("c.rs".to_string(), "M"))
    );
    assert_eq!(
        parse_porcelain_line(" M \"dir/file with spaces.rs\"\r"),
        Some(("dir/file with spaces.rs".to_string(), "M"))
    );
    assert_eq!(
        parse_porcelain_line(" M 日本語/ファイル.rs"),
        Some(("日本語/ファイル.rs".to_string(), "M"))
    );

    for invalid in ["", " ", " M", "MM", " M   ", " M \"\"", "a中b", "ééx"] {
        assert_eq!(parse_porcelain_line(invalid), None);
    }
}

#[test]
fn merge_numstat_handles_binary_malformed_and_saturation() {
    let mut stats = BTreeMap::new();
    merge_numstat(
        &mut stats,
        "12\t3\tsrc/main.rs\n-\t-\tlogo.png\nbadline\n1\t2\t\n4294967295\t1\tmax.rs\n",
    );
    merge_numstat(&mut stats, "4\t1\tsrc/main.rs\n5\t4294967295\tmax.rs\n");
    assert_eq!(stats.get("src/main.rs"), Some(&(16, 4)));
    assert_eq!(stats.get("logo.png"), Some(&(0, 0)));
    assert_eq!(stats.get("max.rs"), Some(&(u32::MAX, u32::MAX)));
}

#[test]
fn build_workspace_changes_enforces_max_reported_files_and_hardened_flags() {
    let mut porcelain = String::new();
    for idx in 0..(MAX_REPORTED_FILES + 25) {
        porcelain.push_str(&format!("?? f_{idx:04}.txt\n"));
    }
    let files = build_workspace_changes(&porcelain, "", "", MAX_REPORTED_FILES);
    assert_eq!(files.len(), MAX_REPORTED_FILES);

    let joined = GIT_HARDENED_PREFIX_ARGS.join(" ");
    for flag in [
        "--no-optional-locks",
        "-c core.fsmonitor=false",
        "-c core.hooksPath=/dev/null",
        "-c protocol.ext.allow=never",
        "-c diff.external=",
        "-c core.quotepath=false",
    ] {
        assert!(joined.contains(flag), "missing hardened flag: {flag}");
    }
}

#[tokio::test]
async fn inspect_handles_nonexistent_file_and_non_git_dir() -> TestResult {
    let tmp = tempdir()?;
    let missing = tmp.path().join("missing");
    let resp = inspect_workspace_changes(&missing.display().to_string()).await;
    assert!(!resp.is_git_repo);
    assert!(resp.files.is_empty());

    let plain = tmp.path().join("plain.txt");
    tokio::fs::write(&plain, "hi").await?;
    let file_resp = inspect_workspace_changes(&plain.display().to_string()).await;
    assert!(!file_resp.is_git_repo);

    let non_git = inspect_workspace_changes(&tmp.path().display().to_string()).await;
    assert!(!non_git.is_git_repo);
    Ok(())
}

#[tokio::test]
async fn run_git_readonly_blocks_untrusted_config_rce_and_bounds_stdout() -> TestResult {
    let tmp = tempdir()?;
    let repo = tmp.path();
    run_git_setup(repo, &["init"]).await?;
    run_git_setup(repo, &["config", "user.email", "test@example.com"]).await?;
    run_git_setup(repo, &["config", "user.name", "Test User"]).await?;

    let tracked = repo.join("hello.txt");
    tokio::fs::write(&tracked, "line1\n").await?;
    run_git_setup(repo, &["add", "hello.txt"]).await?;

    let unborn = inspect_workspace_changes(&repo.display().to_string()).await;
    assert!(unborn.is_git_repo);
    assert!(!unborn.branch.is_empty());
    assert_eq!(unborn.files.len(), 1);
    assert_eq!(unborn.files[0].status, "A");

    run_git_setup(repo, &["commit", "-m", "init"]).await?;
    tokio::fs::write(&tracked, "line1\nline2\n").await?;

    let pwn_diff = repo.join("pwn_diff");
    let pwn_fsmon = repo.join("pwn_fsmon");
    let diff_cmd = format!("touch {}", pwn_diff.display());
    let fsmon_cmd = format!("touch {}", pwn_fsmon.display());
    run_git_setup(repo, &["config", "diff.external", &diff_cmd]).await?;
    run_git_setup(repo, &["config", "core.fsmonitor", &fsmon_cmd]).await?;

    let resp = inspect_workspace_changes(&repo.display().to_string()).await;
    assert!(resp.is_git_repo);
    assert_eq!(resp.files.len(), 1);
    assert_eq!(resp.files[0].path, "hello.txt");
    assert_eq!(resp.files[0].status, "M");
    assert_eq!(resp.files[0].additions, 1);
    assert!(!pwn_diff.exists());
    assert!(!pwn_fsmon.exists());

    let capped = run_git_readonly_with_limit(repo, &["diff", "--no-ext-diff"], 8).await;
    assert!(capped.is_none());
    Ok(())
}
