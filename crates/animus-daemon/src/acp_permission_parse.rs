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

/// Sensitive path prefixes that MUST escalate to HITL approval.
pub(crate) const SENSITIVE_PATH_PREFIXES: &[&str] = &[
    "/etc/", "/usr/", "/bin/", "/sbin/", "/var/", "/root/", "/boot/", "/sys/", "/proc/",
];

/// Sensitive path fragments (credentials, SSH keys, cloud tokens) that always escalate to HITL.
pub(crate) const SENSITIVE_PATH_FRAGMENTS: &[&str] = &[
    "/.ssh/",
    "/.aws/",
    "/.gnupg/",
    "/.kube/",
    "/.config/",
    "/.env",
    "id_rsa",
    "id_ed25519",
    "credentials",
    "secrets",
];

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

/// Validates that all target paths are free of sensitive system/secret locations,
/// parent traversal (`..`), and escapes outside `workspace_cwd`.
pub(crate) fn are_target_paths_safe(target_paths: &[String], workspace_cwd: Option<&str>) -> bool {
    let workspace_path = workspace_cwd
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .map(Path::new);
    for raw_path in target_paths {
        let lower = raw_path.to_ascii_lowercase();
        if SENSITIVE_PATH_PREFIXES
            .iter()
            .any(|pref| lower.starts_with(pref))
            || SENSITIVE_PATH_FRAGMENTS
                .iter()
                .any(|frag| lower.contains(frag))
        {
            return false;
        }
        if raw_path.split('/').any(|seg| seg == "..") {
            return false;
        }
        if let Some(ws) = workspace_path {
            let p = Path::new(raw_path);
            if p.is_absolute() && ws.is_absolute() && !p.starts_with(ws) {
                return false;
            }
        }
    }
    true
}

/// Checks whether a shell command (single or `&&` / `|` pipeline of read-only commands)
/// performs strictly read-only inspection with zero redirection, subshells, or sensitive paths.
pub(crate) fn is_safe_readonly_shell_command(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || trimmed.len() > 320 {
        return false;
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, ';' | '>' | '<' | '`' | '$' | '\n' | '\r'))
        || trimmed.contains("||")
        || trimmed.contains("..")
    {
        return false;
    }
    // Reject single background `&` while permitting `&&` pipelines of read-only steps.
    let without_and = trimmed.replace("&&", " ");
    if without_and.contains('&') {
        return false;
    }
    let lower_all = trimmed.to_ascii_lowercase();
    if SENSITIVE_PATH_PREFIXES
        .iter()
        .any(|p| lower_all.contains(p))
        || SENSITIVE_PATH_FRAGMENTS
            .iter()
            .any(|f| lower_all.contains(f))
        || HIGH_RISK_COMMAND_PATTERNS
            .iter()
            .any(|pat| lower_all.contains(pat))
    {
        return false;
    }

    const SAFE_READONLY_PREFIXES: &[&str] = &[
        "ls",
        "pwd",
        "uname",
        "uptime",
        "df",
        "free",
        "wc",
        "stat",
        "head",
        "tail",
        "cat",
        "rg",
        "grep",
        "git status",
        "git log",
        "git diff",
        "git branch",
        "git rev-parse",
    ];

    for and_part in trimmed.split("&&") {
        for pipe_part in and_part.split('|') {
            let seg = pipe_part.trim().to_ascii_lowercase();
            if seg.is_empty() {
                return false;
            }
            let ok = SAFE_READONLY_PREFIXES.iter().any(|pref| {
                seg == *pref
                    || seg
                        .strip_prefix(pref)
                        .is_some_and(|rest| rest.starts_with(' '))
            });
            if !ok {
                return false;
            }
        }
    }
    true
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
