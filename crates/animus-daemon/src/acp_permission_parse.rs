//! Parsing & read-only safety classification helpers for ACP `session/request_permission`.

use std::path::Path;

/// High-risk shell command or tool markers that MUST escalate to HITL approval.
pub(crate) const HIGH_RISK_COMMAND_PATTERNS: &[&str] = &[
    "rm -rf",
    "rm -fr",
    "rm ",
    "sudo ",
    "su -",
    "chmod ",
    "chown ",
    "mkfs",
    "dd if=",
    "shutdown",
    "reboot",
    "kill -9",
    "killall",
    "pkill",
    "git push --force",
    "git push -f",
    "git reset --hard",
    "drop table",
    "drop database",
    "| sh",
    "| bash",
    "curl ",
    "wget ",
];

const SENSITIVE_SYSTEM_ROOTS: &[&str] = &[
    "etc", "usr", "bin", "sbin", "var", "root", "boot", "sys", "proc",
];

const SENSITIVE_PATH_SEGMENTS: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".config", ".env"];

const SENSITIVE_SEGMENT_SUBSTRINGS: &[&str] = &["id_rsa", "id_ed25519", "credentials", "secrets"];

/// Extracted ACP permission options from a `session/request_permission` RPC params object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PermissionOptions {
    pub allow_once: Option<String>,
    pub allow_always: Option<String>,
    pub reject_once: Option<String>,
    pub reject_always: Option<String>,
}

impl PermissionOptions {
    /// Returns the preferred allow `optionId` (`allow_once` preferred over `allow_always`).
    pub fn preferred_allow(&self) -> Option<String> {
        self.allow_once
            .clone()
            .or_else(|| self.allow_always.clone())
    }
}

/// Normalized summary of a `session/request_permission` payload for policy evaluation & auditing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPermissionRequest {
    pub acp_session_id: Option<String>,
    pub tool_name: String,
    pub tool_kind: String,
    pub target_paths: Vec<String>,
    pub command_text: Option<String>,
    pub options: PermissionOptions,
}

/// Parses an incoming ACP `session/request_permission` params payload into structured options
/// and tool metadata.
pub fn parse_permission_request(params: &serde_json::Value) -> ParsedPermissionRequest {
    let acp_session_id = params
        .get("sessionId")
        .or_else(|| params.get("session_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let tool_call = params.get("toolCall").or_else(|| params.get("tool_call"));
    let tool_name = extract_str_from(tool_call, &["name", "toolName", "tool_name", "title"])
        .or_else(|| extract_str_from(Some(params), &["toolName", "tool_name", "name", "title"]))
        .unwrap_or_else(|| "unknown_tool".to_string());
    let tool_kind = extract_str_from(tool_call, &["kind", "type"])
        .or_else(|| extract_str_from(Some(params), &["kind", "type"]))
        .unwrap_or_else(|| infer_tool_kind(&tool_name).to_string())
        .to_ascii_lowercase();

    let args_obj = tool_call
        .and_then(|tc| tc.get("args").or_else(|| tc.get("arguments")))
        .or_else(|| params.get("args"));
    let raw_input = tool_call
        .and_then(|tc| {
            tc.get("rawInput")
                .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
                .or_else(|| {
                    tc.get("raw_input")
                        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
                })
                .or_else(|| {
                    tc.get("input")
                        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
                })
                .or(args_obj)
                .or_else(|| tc.get("rawInput"))
                .or_else(|| tc.get("raw_input"))
                .or_else(|| tc.get("input"))
        })
        .or(args_obj)
        .or_else(|| params.get("rawInput"))
        .or_else(|| params.get("raw_input"))
        .or_else(|| params.get("input"));

    let mut target_paths = Vec::new();
    if let Some(locs) = tool_call
        .and_then(|tc| tc.get("locations"))
        .and_then(serde_json::Value::as_array)
    {
        for loc in locs {
            if let Some(p) = loc.get("path").and_then(serde_json::Value::as_str) {
                let trimmed = p.trim();
                if !trimmed.is_empty() {
                    target_paths.push(trimmed.to_string());
                }
            }
        }
    }
    for inp in [raw_input, args_obj].into_iter().flatten() {
        {
            for key in [
                "path",
                "Path",
                "file",
                "filePath",
                "file_path",
                "TargetFile",
                "target",
                "AbsolutePath",
                "DirectoryPath",
            ] {
                if let Some(p) = inp.get(key).and_then(serde_json::Value::as_str) {
                    let trimmed = p.trim();
                    if !trimmed.is_empty() && !target_paths.iter().any(|x| x == trimmed) {
                        target_paths.push(trimmed.to_string());
                    }
                }
            }
        }
    }

    let command_text = extract_str_from(raw_input, &["command", "CommandLine", "cmd", "script"])
        .or_else(|| extract_str_from(args_obj, &["command", "CommandLine", "cmd", "script"]))
        .or_else(|| extract_str_from(Some(params), &["command", "CommandLine"]));

    let options = parse_permission_options(params);

    ParsedPermissionRequest {
        acp_session_id,
        tool_name,
        tool_kind,
        target_paths,
        command_text,
        options,
    }
}

pub(crate) fn is_path_safe_without_workspace(raw_path: &str) -> bool {
    if raw_path.contains('\0') || raw_path.contains('\\') {
        return false;
    }
    let trimmed = raw_path.trim();
    if trimmed.starts_with('~') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with('/')
        && lower
            .split('/')
            .find(|seg| !seg.is_empty())
            .is_some_and(|first_seg| SENSITIVE_SYSTEM_ROOTS.contains(&first_seg))
    {
        return false;
    }
    for seg in lower.split('/') {
        if seg == ".."
            || SENSITIVE_PATH_SEGMENTS.contains(&seg)
            || seg.starts_with(".env.")
            || SENSITIVE_SEGMENT_SUBSTRINGS
                .iter()
                .any(|needle| seg.contains(needle))
        {
            return false;
        }
    }
    true
}

pub(crate) fn are_target_paths_safe(target_paths: &[String], workspace_cwd: Option<&str>) -> bool {
    let workspace_path = workspace_cwd
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .map(Path::new);
    for raw_path in target_paths {
        if !is_path_safe_without_workspace(raw_path) {
            return false;
        }
        if let Some(ws) = workspace_path {
            let p = Path::new(raw_path.trim());
            if p.is_absolute() && ws.is_absolute() && !p.starts_with(ws) {
                return false;
            }
        }
    }
    true
}

fn is_shell_token_path_safe(token: &str) -> bool {
    let unquoted = token.trim_matches(|c| c == '"' || c == '\'');
    if !is_path_safe_without_workspace(unquoted) {
        return false;
    }
    if let Some((_, rhs)) = unquoted.split_once('=') {
        let rhs_unquoted = rhs.trim_matches(|c| c == '"' || c == '\'');
        if !is_path_safe_without_workspace(rhs_unquoted) {
            return false;
        }
    }
    true
}

fn is_safe_git_branch_args(args: &[&str]) -> bool {
    args.iter().all(|arg| {
        if matches!(
            *arg,
            "--show-current"
                | "--list"
                | "--all"
                | "--remotes"
                | "--verbose"
                | "--no-color"
                | "--color"
        ) {
            return true;
        }
        if let Some(short) = arg.strip_prefix('-') {
            !short.is_empty()
                && !short.starts_with('-')
                && short.chars().all(|c| matches!(c, 'a' | 'r' | 'v'))
        } else {
            false
        }
    })
}

fn is_safe_rg_args(args: &[&str]) -> bool {
    !args.iter().any(|arg| {
        let lower = arg.to_ascii_lowercase();
        lower == "--pre"
            || lower.starts_with("--pre=")
            || lower == "--pre-glob"
            || lower.starts_with("--pre-glob=")
    })
}

fn is_safe_git_diff_or_log_args(args: &[&str]) -> bool {
    !args.iter().any(|arg| {
        let lower = arg.to_ascii_lowercase();
        lower == "--output"
            || lower.starts_with("--output=")
            || lower == "--ext-diff"
            || lower.starts_with("--ext-diff=")
            || lower == "--textconv"
            || lower.starts_with("--textconv=")
    })
}

fn is_safe_command_segment(seg: &str, allow_build_and_test: bool) -> bool {
    let tokens: Vec<&str> = seg.split_whitespace().collect();
    let Some((first, rest)) = tokens.split_first() else {
        return false;
    };
    if !tokens.iter().all(|tok| is_shell_token_path_safe(tok)) {
        return false;
    }
    let cmd = first.to_ascii_lowercase();
    match cmd.as_str() {
        "ls" | "pwd" | "uname" | "uptime" | "df" | "free" | "wc" | "stat" | "head" | "tail"
        | "cat" | "grep" => true,
        "rg" => is_safe_rg_args(rest),
        "git" => {
            let Some((sub, sub_args)) = rest.split_first() else {
                return false;
            };
            match sub.to_ascii_lowercase().as_str() {
                "status" | "rev-parse" => true,
                "diff" | "log" => is_safe_git_diff_or_log_args(sub_args),
                "branch" => is_safe_git_branch_args(sub_args),
                _ => false,
            }
        }
        "cargo" if allow_build_and_test => {
            let Some((sub, sub_args)) = rest.split_first() else {
                return false;
            };
            matches!(
                sub.to_ascii_lowercase().as_str(),
                "check" | "test" | "clippy" | "fmt" | "build" | "doc" | "metadata" | "tree"
            ) && !sub_args.iter().any(|arg| {
                let lower = arg.to_ascii_lowercase();
                lower == "--config" || lower.starts_with("--config=")
            })
        }
        "pytest" if allow_build_and_test => true,
        "npm" if allow_build_and_test => rest
            .first()
            .is_some_and(|sub| sub.eq_ignore_ascii_case("test")),
        "go" if allow_build_and_test => {
            let Some((sub, sub_args)) = rest.split_first() else {
                return false;
            };
            sub.eq_ignore_ascii_case("test")
                && !sub_args.iter().any(|arg| {
                    let lower = arg.to_ascii_lowercase();
                    lower == "-exec" || lower.starts_with("-exec=")
                })
        }
        _ => false,
    }
}

fn is_safe_shell_command(cmd: &str, allow_build_and_test: bool) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || trimmed.len() > 320 {
        return false;
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                ';' | '>' | '<' | '`' | '$' | '(' | ')' | '{' | '}' | '\\' | '~'
            )
    }) || trimmed.contains("||")
        || trimmed.contains("../")
    {
        return false;
    }
    let without_and = trimmed.replace("&&", " ");
    if without_and.contains('&') {
        return false;
    }
    let lower_all = trimmed.to_ascii_lowercase();
    if HIGH_RISK_COMMAND_PATTERNS
        .iter()
        .any(|pat| lower_all.contains(pat))
    {
        return false;
    }
    for and_part in trimmed.split("&&") {
        for pipe_part in and_part.split('|') {
            let seg = pipe_part.trim();
            if !is_safe_command_segment(seg, allow_build_and_test) {
                return false;
            }
        }
    }
    true
}

pub(crate) fn is_safe_readonly_shell_command(cmd: &str) -> bool {
    is_safe_shell_command(cmd, false)
}

pub(crate) fn is_safe_auto_accept_shell_command(cmd: &str) -> bool {
    is_safe_shell_command(cmd, true)
}

fn parse_permission_options(params: &serde_json::Value) -> PermissionOptions {
    let mut out = PermissionOptions::default();
    let Some(arr) = params.get("options").and_then(serde_json::Value::as_array) else {
        return out;
    };
    for opt in arr {
        let Some(opt_id) = opt
            .get("optionId")
            .or_else(|| opt.get("option_id"))
            .or_else(|| opt.get("id"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let kind = opt
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let id_lc = opt_id.to_ascii_lowercase();

        if kind == "allow_once" || (kind.is_empty() && id_lc.contains("allow_once")) {
            out.allow_once.get_or_insert_with(|| opt_id.to_string());
        } else if kind == "allow_always" || (kind.is_empty() && id_lc.contains("allow")) {
            out.allow_always.get_or_insert_with(|| opt_id.to_string());
        } else if kind == "reject_once" || (kind.is_empty() && id_lc.contains("reject_once")) {
            out.reject_once.get_or_insert_with(|| opt_id.to_string());
        } else if kind == "reject_always" || (kind.is_empty() && id_lc.contains("reject")) {
            out.reject_always.get_or_insert_with(|| opt_id.to_string());
        }
    }
    out
}

fn extract_str_from(val: Option<&serde_json::Value>, keys: &[&str]) -> Option<String> {
    let obj = val?.as_object()?;
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn infer_tool_kind(tool_name: &str) -> &'static str {
    let lower = tool_name.to_ascii_lowercase();
    if lower.contains("delete") || lower.contains("remove") {
        "delete"
    } else if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("replace")
    {
        "edit"
    } else if lower.contains("read") || lower.contains("view") || lower.contains("list") {
        "read"
    } else if lower.contains("search")
        || lower.contains("grep")
        || lower.contains("find")
        || lower.contains("glob")
    {
        "search"
    } else {
        "execute"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_paths_block_sensitive_relative_root_home_traversal_and_nul() {
        for safe in [
            "src/main.rs",
            "crates/animus-daemon/src/acp_permissions.rs",
            "config/app.toml",
            "/tmp/ws/src/main.rs",
            "/tmp/ws/src/env_loader.rs",
        ] {
            assert!(
                are_target_paths_safe(&[safe.to_string()], Some("/tmp/ws")),
                "expected safe path: {safe}"
            );
        }

        for unsafe_path in [
            ".env",
            ".env.local",
            "./.env",
            "sub/.env.prod",
            ".aws/config",
            ".ssh/config",
            ".gnupg/secring.gpg",
            ".kube/config",
            ".config/app/token",
            "keys/id_rsa",
            "keys/id_ed25519",
            "dir/credentials.json",
            "dir/secrets.yaml",
            "/etc",
            "/etc/",
            "/etc/passwd",
            "//etc/passwd",
            "/root",
            "/usr",
            "/bin",
            "/sbin",
            "/var",
            "/boot",
            "/sys",
            "/proc",
            "~",
            "~/.ssh",
            "~/.ssh/id_rsa",
            "~root/.bashrc",
            "..\\..\\etc\\passwd",
            ".aws\\config",
            "src/main.rs\0.txt",
            "../outside.rs",
            "src/../../etc/passwd",
            "/tmp/other/main.rs",
            "/tmp/ws_other/main.rs",
        ] {
            assert!(
                !are_target_paths_safe(&[unsafe_path.to_string()], Some("/tmp/ws")),
                "expected blocked path: {unsafe_path}"
            );
        }
    }

    #[test]
    fn readonly_shell_command_blocks_destructive_git_rce_flags_and_sensitive_paths() {
        for safe_cmd in [
            "ls",
            "ls -la src",
            "cat README.md",
            "rg pattern crates/animus-daemon/src",
            "git status",
            "git status --short",
            "git diff src/main.rs",
            "git log -n 5",
            "git branch",
            "git branch --show-current",
            "git branch --list",
            "git branch -a",
            "git branch -r",
            "git branch -v",
            "git branch -av",
            "git rev-parse HEAD",
            "ls -la | head -n 10",
            "git status && git diff --stat",
        ] {
            assert!(
                is_safe_readonly_shell_command(safe_cmd),
                "expected safe readonly cmd: {safe_cmd}"
            );
        }

        for blocked_cmd in [
            "git branch -D main",
            "git branch -d feat",
            "git branch -m old new",
            "git branch -M old new",
            "git branch -f main",
            "git branch --delete main",
            "git branch --move a b",
            "git branch --force main",
            "git branch --copy a b",
            "git branch -c a b",
            "git branch -C a b",
            "git branch new-branch",
            "rg --pre sh foo",
            "rg --pre=sh foo",
            "rg --pre-glob *.rs foo",
            "rg --pre-glob=*.rs foo",
            "git diff --output /tmp/out",
            "git diff --output=/tmp/out",
            "git diff --ext-diff",
            "git diff --textconv",
            "git log --output=/tmp/out",
            "git log --ext-diff",
            "git log --textconv",
            "ls (id)",
            "{ ls }",
            "ls \\",
            "ls \0",
            "ls ~",
            "cat ~/.ssh/id_rsa",
            "cat .env",
            "cat .env.local",
            "cat .aws/config",
            "cat .ssh/config",
            "ls /etc",
            "ls /root",
            "cat --file=/etc/passwd",
        ] {
            assert!(
                !is_safe_readonly_shell_command(blocked_cmd),
                "expected blocked readonly cmd: {blocked_cmd}"
            );
        }
    }
}
