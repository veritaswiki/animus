use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use animus_protocol::security::{scrub_env, truncate_utf8_bytes};
use animus_protocol::AcpPermissionPolicy;
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::watch;

use crate::acp_permission_parse::is_safe_auto_accept_shell_command;
use crate::openai_compat::mcp_bridge::{
    is_mcp_call_mutating, mcp_call_tool_definition, MCP_CALL_TOOL_NAME,
};

const MAX_READ_FILE_BYTES: usize = 256 * 1024;
const MAX_TOOL_READ_BYTES: usize = 8 * 1024 * 1024;
const MAX_COMMAND_OUTPUT_BYTES: usize = 64 * 1024;
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 60;
const MAX_COMMAND_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone)]
pub struct ToolExecutionOutput {
    pub ok: bool,
    pub content: String,
    pub summary: String,
}

pub fn workspace_tool_definitions() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read a UTF-8 text file inside the workspace directory.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative or workspace-scoped file path." },
                        "start_line": { "type": "integer", "description": "Optional 1-based start line." },
                        "end_line": { "type": "integer", "description": "Optional 1-based inclusive end line." }
                    },
                    "required": ["path"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Create or overwrite a UTF-8 text file inside the workspace directory.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative or workspace-scoped file path." },
                        "content": { "type": "string", "description": "Full file contents to write." }
                    },
                    "required": ["path", "content"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "edit_file",
                "description": "Replace a unique exact text snippet in an existing workspace file.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative or workspace-scoped file path." },
                        "old_text": { "type": "string", "description": "Exact existing text to replace." },
                        "new_text": { "type": "string", "description": "Replacement text." }
                    },
                    "required": ["path", "old_text", "new_text"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Execute a shell command inside the workspace directory.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "Shell command executed via sh -c." },
                        "timeout_secs": { "type": "integer", "description": "Optional timeout in seconds (1..=120)." }
                    },
                    "required": ["command"]
                }
            }
        }),
        mcp_call_tool_definition(),
    ]
}

pub fn tool_requires_approval(
    policy: AcpPermissionPolicy,
    tool_name: &str,
    raw_arguments: &str,
) -> bool {
    match policy {
        AcpPermissionPolicy::FullAccess => false,
        AcpPermissionPolicy::ApprovalRequired => match tool_name {
            "read_file" => false,
            "write_file" | "edit_file" | "run_command" => true,
            MCP_CALL_TOOL_NAME => is_mcp_call_mutating(raw_arguments),
            _ => false,
        },
        AcpPermissionPolicy::AutoAcceptEdits => match tool_name {
            "run_command" => serde_json::from_str::<RunCommandArgs>(raw_arguments)
                .ok()
                .map(|args| {
                    let cmd = args.command.trim();
                    !cmd.is_empty() && !is_safe_auto_accept_shell_command(cmd)
                })
                .unwrap_or(false),
            _ => false,
        },
    }
}

pub async fn resolve_workspace_path(
    cwd: &Path,
    raw_path: &str,
    allow_missing_leaf: bool,
) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("path cannot be empty".to_string());
    }
    if trimmed.contains('\0') {
        return Err("path contains forbidden NUL byte".to_string());
    }

    let canon_cwd = tokio::fs::canonicalize(cwd)
        .await
        .map_err(|err| format!("failed to canonicalize workspace cwd: {err}"))?;

    let input = Path::new(trimmed);
    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        canon_cwd.join(input)
    };

    if let Ok(meta) = tokio::fs::symlink_metadata(&candidate).await {
        if meta.file_type().is_symlink() {
            return Err(format!("path '{trimmed}' must not be a symbolic link"));
        }
    }
    if let Ok(rel) = candidate.strip_prefix(&canon_cwd) {
        let mut walk = canon_cwd.clone();
        for comp in rel.components() {
            if let Component::Normal(part) = comp {
                walk.push(part);
                if let Ok(meta) = tokio::fs::symlink_metadata(&walk).await {
                    if meta.file_type().is_symlink() {
                        return Err(format!("path '{trimmed}' traverses a symbolic link"));
                    }
                }
            }
        }
    }

    if tokio::fs::try_exists(&candidate).await.unwrap_or(false) {
        let resolved = tokio::fs::canonicalize(&candidate)
            .await
            .map_err(|err| format!("failed to resolve path '{trimmed}': {err}"))?;
        if !resolved.starts_with(&canon_cwd) {
            return Err(format!("path '{trimmed}' escapes workspace boundary"));
        }
        return Ok(resolved);
    }

    if !allow_missing_leaf {
        let mut probe = candidate.as_path();
        while let Some(parent) = probe.parent() {
            if tokio::fs::try_exists(parent).await.unwrap_or(false) {
                let canon_parent = tokio::fs::canonicalize(parent)
                    .await
                    .map_err(|err| format!("failed to resolve path '{trimmed}': {err}"))?;
                if !canon_parent.starts_with(&canon_cwd) {
                    return Err(format!("path '{trimmed}' escapes workspace boundary"));
                }
                break;
            }
            probe = parent;
        }
        return Err(format!("file not found: '{trimmed}'"));
    }

    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = candidate.as_path();
    let existing_ancestor = loop {
        if tokio::fs::try_exists(cursor).await.unwrap_or(false) {
            break cursor.to_path_buf();
        }
        let Some(name) = cursor.file_name() else {
            return Err(format!("path '{trimmed}' escapes workspace boundary"));
        };
        missing_tail.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return Err(format!("path '{trimmed}' escapes workspace boundary"));
        };
        cursor = parent;
    };

    for comp in candidate.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(format!("path '{trimmed}' escapes workspace boundary"));
        }
    }

    let canon_ancestor = tokio::fs::canonicalize(&existing_ancestor)
        .await
        .map_err(|err| format!("failed to resolve ancestor for '{trimmed}': {err}"))?;
    if !canon_ancestor.starts_with(&canon_cwd) {
        return Err(format!("path '{trimmed}' escapes workspace boundary"));
    }

    let mut final_path = canon_ancestor;
    for part in missing_tail.into_iter().rev() {
        final_path.push(part);
    }
    if !final_path.starts_with(&canon_cwd) {
        return Err(format!("path '{trimmed}' escapes workspace boundary"));
    }
    Ok(final_path)
}

async fn read_bounded_regular_file(path: &Path, display_path: &str) -> Result<Vec<u8>, String> {
    let pre_meta = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|err| format!("failed to inspect '{display_path}': {err}"))?;
    if pre_meta.file_type().is_symlink() {
        return Err(format!("refusing to read symbolic link '{display_path}'"));
    }
    if !pre_meta.is_file() {
        return Err(format!(
            "refusing to read non-regular file '{display_path}'"
        ));
    }
    if pre_meta.len() > MAX_TOOL_READ_BYTES as u64 {
        return Err(format!(
            "file exceeds read limit ({MAX_TOOL_READ_BYTES} bytes): '{display_path}'"
        ));
    }

    let file = tokio::fs::File::open(path)
        .await
        .map_err(|err| format!("failed to open '{display_path}': {err}"))?;
    let handle_meta = file
        .metadata()
        .await
        .map_err(|err| format!("failed to stat open handle for '{display_path}': {err}"))?;
    if !handle_meta.is_file() {
        return Err(format!(
            "refusing to read non-regular file '{display_path}'"
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if pre_meta.dev() != handle_meta.dev() || pre_meta.ino() != handle_meta.ino() {
            return Err(format!(
                "file identity changed during open for '{display_path}'"
            ));
        }
    }
    if handle_meta.len() > MAX_TOOL_READ_BYTES as u64 {
        return Err(format!(
            "file exceeds read limit ({MAX_TOOL_READ_BYTES} bytes): '{display_path}'"
        ));
    }

    let mut buf = Vec::new();
    let mut limited = file.take(MAX_TOOL_READ_BYTES as u64 + 1);
    limited
        .read_to_end(&mut buf)
        .await
        .map_err(|err| format!("failed to read '{display_path}': {err}"))?;
    if buf.len() > MAX_TOOL_READ_BYTES {
        return Err(format!(
            "file exceeds read limit ({MAX_TOOL_READ_BYTES} bytes): '{display_path}'"
        ));
    }
    Ok(buf)
}

pub fn check_tool_permission(
    policy: AcpPermissionPolicy,
    tool_name: &str,
    command_text: Option<&str>,
) -> Result<(), String> {
    match policy {
        AcpPermissionPolicy::FullAccess => Ok(()),
        AcpPermissionPolicy::ApprovalRequired => match tool_name {
            "read_file" => Ok(()),
            _ => Err(format!(
                "permission denied under approval_required policy: tool '{tool_name}' requires explicit authorization"
            )),
        },
        AcpPermissionPolicy::AutoAcceptEdits => match tool_name {
            "read_file" | "write_file" | "edit_file" | MCP_CALL_TOOL_NAME => Ok(()),
            "run_command" => {
                let cmd = command_text.unwrap_or("").trim();
                if !cmd.is_empty() && is_safe_auto_accept_shell_command(cmd) {
                    Ok(())
                } else {
                    Err(format!(
                        "permission denied under auto_accept_edits policy: command '{cmd}' requires full_access"
                    ))
                }
            }
            _ => Err(format!("unknown tool '{tool_name}'")),
        },
    }
}

#[derive(Deserialize)]
struct ReadFileArgs {
    path: String,
    start_line: Option<usize>,
    end_line: Option<usize>,
}

#[derive(Deserialize)]
struct WriteFileArgs {
    path: String,
    content: String,
}

#[derive(Deserialize)]
struct EditFileArgs {
    path: String,
    old_text: String,
    new_text: String,
}

#[derive(Deserialize)]
struct RunCommandArgs {
    command: String,
    timeout_secs: Option<u64>,
}

pub async fn execute_workspace_tool(
    cwd: &Path,
    policy: AcpPermissionPolicy,
    tool_name: &str,
    raw_arguments: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> ToolExecutionOutput {
    match tool_name {
        "read_file" => execute_read_file(cwd, policy, raw_arguments).await,
        "write_file" => execute_write_file(cwd, policy, raw_arguments).await,
        "edit_file" => execute_edit_file(cwd, policy, raw_arguments).await,
        "run_command" => execute_run_command(cwd, policy, raw_arguments, cancel_rx).await,
        other => ToolExecutionOutput {
            ok: false,
            content: format!("error: unsupported tool '{other}'"),
            summary: format!("unsupported tool {other}"),
        },
    }
}

async fn execute_read_file(
    cwd: &Path,
    policy: AcpPermissionPolicy,
    raw_arguments: &str,
) -> ToolExecutionOutput {
    if let Err(err) = check_tool_permission(policy, "read_file", None) {
        return denied_output("read_file", err);
    }
    let args: ReadFileArgs = match serde_json::from_str(raw_arguments) {
        Ok(v) => v,
        Err(err) => return invalid_args_output("read_file", err),
    };
    let resolved = match resolve_workspace_path(cwd, &args.path, false).await {
        Ok(p) => p,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: {err}"),
                summary: format!("read_file denied: {}", args.path),
            };
        }
    };
    let bytes = match read_bounded_regular_file(&resolved, &args.path).await {
        Ok(b) => b,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: {err}"),
                summary: format!("read_file failed: {}", args.path),
            };
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    let sliced = if args.start_line.is_some() || args.end_line.is_some() {
        let start = args.start_line.unwrap_or(1).max(1);
        let end = args.end_line.unwrap_or(usize::MAX);
        text.lines()
            .enumerate()
            .filter_map(|(idx, line)| {
                let line_no = idx + 1;
                (line_no >= start && line_no <= end).then_some(line)
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        text.into_owned()
    };
    let bounded = truncate_utf8_bytes(&sliced, MAX_READ_FILE_BYTES).to_string();
    let len = bounded.len();
    ToolExecutionOutput {
        ok: true,
        content: bounded,
        summary: format!("read {} ({len} bytes)", args.path),
    }
}

async fn execute_write_file(
    cwd: &Path,
    policy: AcpPermissionPolicy,
    raw_arguments: &str,
) -> ToolExecutionOutput {
    if let Err(err) = check_tool_permission(policy, "write_file", None) {
        return denied_output("write_file", err);
    }
    let args: WriteFileArgs = match serde_json::from_str(raw_arguments) {
        Ok(v) => v,
        Err(err) => return invalid_args_output("write_file", err),
    };
    let resolved = match resolve_workspace_path(cwd, &args.path, true).await {
        Ok(p) => p,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: {err}"),
                summary: format!("write_file denied: {}", args.path),
            };
        }
    };
    if let Some(parent) = resolved.parent() {
        if let Err(err) = tokio::fs::create_dir_all(parent).await {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: failed to create parent directories: {err}"),
                summary: format!("write_file failed: {}", args.path),
            };
        }
    }
    if let Err(err) = tokio::fs::write(&resolved, args.content.as_bytes()).await {
        return ToolExecutionOutput {
            ok: false,
            content: format!("error: failed to write '{}': {err}", args.path),
            summary: format!("write_file failed: {}", args.path),
        };
    }
    let bytes = args.content.len();
    ToolExecutionOutput {
        ok: true,
        content: format!("ok: wrote {bytes} bytes to {}", args.path),
        summary: format!("wrote {} ({bytes} bytes)", args.path),
    }
}

async fn execute_edit_file(
    cwd: &Path,
    policy: AcpPermissionPolicy,
    raw_arguments: &str,
) -> ToolExecutionOutput {
    if let Err(err) = check_tool_permission(policy, "edit_file", None) {
        return denied_output("edit_file", err);
    }
    let args: EditFileArgs = match serde_json::from_str(raw_arguments) {
        Ok(v) => v,
        Err(err) => return invalid_args_output("edit_file", err),
    };
    if args.old_text.is_empty() {
        return ToolExecutionOutput {
            ok: false,
            content: "error: old_text cannot be empty".to_string(),
            summary: format!("edit_file invalid args: {}", args.path),
        };
    }
    let resolved = match resolve_workspace_path(cwd, &args.path, false).await {
        Ok(p) => p,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: {err}"),
                summary: format!("edit_file denied: {}", args.path),
            };
        }
    };
    let bytes = match read_bounded_regular_file(&resolved, &args.path).await {
        Ok(b) => b,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: {err}"),
                summary: format!("edit_file failed: {}", args.path),
            };
        }
    };
    let original = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: failed to read '{}': {err}", args.path),
                summary: format!("edit_file failed: {}", args.path),
            };
        }
    };
    let matches = original.matches(&args.old_text).count();
    if matches == 0 {
        return ToolExecutionOutput {
            ok: false,
            content: format!("error: old_text not found in '{}'", args.path),
            summary: format!("edit_file miss: {}", args.path),
        };
    }
    if matches > 1 {
        return ToolExecutionOutput {
            ok: false,
            content: format!(
                "error: old_text matched {matches} times in '{}'; provide more surrounding context",
                args.path
            ),
            summary: format!("edit_file ambiguous: {}", args.path),
        };
    }
    let updated = original.replacen(&args.old_text, &args.new_text, 1);
    if let Err(err) = tokio::fs::write(&resolved, updated.as_bytes()).await {
        return ToolExecutionOutput {
            ok: false,
            content: format!("error: failed to write '{}': {err}", args.path),
            summary: format!("edit_file failed: {}", args.path),
        };
    }
    ToolExecutionOutput {
        ok: true,
        content: format!("ok: edited {}", args.path),
        summary: format!("edited {}", args.path),
    }
}

async fn execute_run_command(
    cwd: &Path,
    policy: AcpPermissionPolicy,
    raw_arguments: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> ToolExecutionOutput {
    let args: RunCommandArgs = match serde_json::from_str(raw_arguments) {
        Ok(v) => v,
        Err(err) => return invalid_args_output("run_command", err),
    };
    let cmd_str = args.command.trim();
    if cmd_str.is_empty() {
        return ToolExecutionOutput {
            ok: false,
            content: "error: command cannot be empty".to_string(),
            summary: "run_command empty".to_string(),
        };
    }
    if let Err(err) = check_tool_permission(policy, "run_command", Some(cmd_str)) {
        return denied_output("run_command", err);
    }

    let canon_cwd = match tokio::fs::canonicalize(cwd).await {
        Ok(p) => p,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: invalid workspace cwd: {err}"),
                summary: "run_command invalid cwd".to_string(),
            };
        }
    };

    let timeout_secs = args
        .timeout_secs
        .unwrap_or(DEFAULT_COMMAND_TIMEOUT_SECS)
        .clamp(1, MAX_COMMAND_TIMEOUT_SECS);
    let env_map = scrub_env(std::env::vars(), &[] as &[&str], &BTreeMap::new());

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(cmd_str)
        .current_dir(&canon_cwd)
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: failed to spawn command: {err}"),
                summary: "run_command spawn failed".to_string(),
            };
        }
    };

    let stdout_task = child.stdout.take().map(read_bounded_pipe);
    let stderr_task = child.stderr.take().map(read_bounded_pipe);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    let wait_outcome = tokio::select! {
        biased;
        _ = cancel_rx.changed() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err("command cancelled".to_string())
        }
        _ = tokio::time::sleep_until(deadline) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!("command timed out after {timeout_secs}s"))
        }
        status = child.wait() => {
            status.map_err(|err| format!("command wait failed: {err}"))
        }
    };

    let stdout_bytes = match stdout_task {
        Some(handle) => handle.await.unwrap_or_default(),
        None => Vec::new(),
    };
    let stderr_bytes = match stderr_task {
        Some(handle) => handle.await.unwrap_or_default(),
        None => Vec::new(),
    };

    let stdout_str = truncate_utf8_bytes(
        &String::from_utf8_lossy(&stdout_bytes),
        MAX_COMMAND_OUTPUT_BYTES,
    )
    .to_string();
    let stderr_str = truncate_utf8_bytes(
        &String::from_utf8_lossy(&stderr_bytes),
        MAX_COMMAND_OUTPUT_BYTES,
    )
    .to_string();

    match wait_outcome {
        Ok(status) => {
            let code = status.code().unwrap_or(-1);
            let combined =
                format!("exit_code: {code}\nstdout:\n{stdout_str}\nstderr:\n{stderr_str}");
            ToolExecutionOutput {
                ok: status.success(),
                content: combined,
                summary: format!("exit {code}: {}", truncate_utf8_bytes(cmd_str, 48)),
            }
        }
        Err(reason) => ToolExecutionOutput {
            ok: false,
            content: format!("error: {reason}\nstdout:\n{stdout_str}\nstderr:\n{stderr_str}"),
            summary: reason,
        },
    }
}

fn read_bounded_pipe<R>(mut reader: R) -> tokio::task::JoinHandle<Vec<u8>>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let remaining = MAX_COMMAND_OUTPUT_BYTES.saturating_sub(out.len());
            if remaining == 0 {
                continue;
            }
            let take = n.min(remaining);
            if let Some(slice) = buf.get(..take) {
                out.extend_from_slice(slice);
            }
        }
        out
    })
}

fn denied_output(tool_name: &str, reason: String) -> ToolExecutionOutput {
    ToolExecutionOutput {
        ok: false,
        content: format!("error: {reason}"),
        summary: format!("{tool_name} permission denied"),
    }
}

fn invalid_args_output(tool_name: &str, err: serde_json::Error) -> ToolExecutionOutput {
    ToolExecutionOutput {
        ok: false,
        content: format!("error: invalid arguments for {tool_name}: {err}"),
        summary: format!("{tool_name} invalid arguments"),
    }
}
