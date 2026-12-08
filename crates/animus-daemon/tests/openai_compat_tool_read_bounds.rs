use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use animus_daemon::openai_compat::tools::execute_workspace_tool;
use animus_protocol::AcpPermissionPolicy;
use tokio::sync::watch;

const OVER_LIMIT_BYTES: usize = 8 * 1024 * 1024 + 1;
static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    async fn new(label: &str) -> Result<Self, std::io::Error> {
        let seq = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "animus-tool-bounds-{label}-{}-{seq}",
            std::process::id()
        ));
        tokio::fs::create_dir_all(&root).await?;
        Ok(Self { root })
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn read_and_edit_reject_oversized_files() -> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("oversized").await?;
    let big_path = ws.root.join("big.txt");
    let file = tokio::fs::File::create(&big_path).await?;
    file.set_len(OVER_LIMIT_BYTES as u64).await?;
    drop(file);

    let (_tx, mut cancel_rx) = watch::channel(false);
    let read_out = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::FullAccess,
        "read_file",
        &serde_json::json!({ "path": "big.txt" }).to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(!read_out.ok);
    assert!(
        read_out.content.contains("error: file exceeds read limit"),
        "unexpected read_out: {}",
        read_out.content
    );

    let edit_out = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::FullAccess,
        "edit_file",
        &serde_json::json!({
            "path": "big.txt",
            "old_text": "a",
            "new_text": "b"
        })
        .to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(!edit_out.ok);
    assert!(
        edit_out.content.contains("error: file exceeds read limit"),
        "unexpected edit_out: {}",
        edit_out.content
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn read_and_edit_reject_symlinks() -> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("symlink").await?;
    let target = ws.root.join("real.txt");
    tokio::fs::write(&target, b"hello world\n").await?;
    let link = ws.root.join("link.txt");
    tokio::fs::symlink(&target, &link).await?;

    let (_tx, mut cancel_rx) = watch::channel(false);
    let read_out = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::FullAccess,
        "read_file",
        &serde_json::json!({ "path": "link.txt" }).to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(!read_out.ok);
    assert!(
        read_out.content.contains("symbolic link"),
        "unexpected read_out: {}",
        read_out.content
    );

    let edit_out = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::FullAccess,
        "edit_file",
        &serde_json::json!({
            "path": "link.txt",
            "old_text": "hello",
            "new_text": "goodbye"
        })
        .to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(!edit_out.ok);
    assert!(
        edit_out.content.contains("symbolic link"),
        "unexpected edit_out: {}",
        edit_out.content
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn read_and_edit_reject_fifo_without_blocking() -> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("fifo").await?;
    let fifo = ws.root.join("pipe.fifo");
    let status = tokio::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .await;
    let Ok(status) = status else {
        return Ok(());
    };
    if !status.success() {
        return Ok(());
    }

    let (_tx, mut cancel_rx) = watch::channel(false);
    let read_out = tokio::time::timeout(
        Duration::from_secs(2),
        execute_workspace_tool(
            &ws.root,
            AcpPermissionPolicy::FullAccess,
            "read_file",
            &serde_json::json!({ "path": "pipe.fifo" }).to_string(),
            &mut cancel_rx,
        ),
    )
    .await?;
    assert!(!read_out.ok);
    assert!(
        read_out.content.contains("non-regular file"),
        "unexpected read_out: {}",
        read_out.content
    );

    let edit_out = tokio::time::timeout(
        Duration::from_secs(2),
        execute_workspace_tool(
            &ws.root,
            AcpPermissionPolicy::FullAccess,
            "edit_file",
            &serde_json::json!({
                "path": "pipe.fifo",
                "old_text": "a",
                "new_text": "b"
            })
            .to_string(),
            &mut cancel_rx,
        ),
    )
    .await?;
    assert!(!edit_out.ok);
    assert!(
        edit_out.content.contains("non-regular file"),
        "unexpected edit_out: {}",
        edit_out.content
    );
    Ok(())
}

#[tokio::test]
async fn read_and_edit_preserve_normal_small_file_behavior(
) -> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("normal").await?;
    let sample = ws.root.join("note.txt");
    tokio::fs::write(&sample, "line1\nline2\nline3\n").await?;

    let (_tx, mut cancel_rx) = watch::channel(false);
    let read_out = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::ApprovalRequired,
        "read_file",
        &serde_json::json!({
            "path": "note.txt",
            "start_line": 2,
            "end_line": 3
        })
        .to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(read_out.ok);
    assert_eq!(read_out.content, "line2\nline3");

    let edit_out = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::AutoAcceptEdits,
        "edit_file",
        &serde_json::json!({
            "path": "note.txt",
            "old_text": "line2",
            "new_text": "line2-updated"
        })
        .to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(edit_out.ok);

    let reread = execute_workspace_tool(
        &ws.root,
        AcpPermissionPolicy::ApprovalRequired,
        "read_file",
        &serde_json::json!({ "path": "note.txt" }).to_string(),
        &mut cancel_rx,
    )
    .await;
    assert!(reread.ok);
    assert_eq!(reread.content, "line1\nline2-updated\nline3\n");
    Ok(())
}
