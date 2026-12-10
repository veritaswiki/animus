use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::ToolActivityStep;

use super::MAX_THINKING_SUMMARY_BYTES;

pub fn classify_tool_category(tool_name: &str) -> &'static str {
    let lower = tool_name.trim().to_ascii_lowercase();
    if lower.contains("mesh")
        || lower.contains("a2a")
        || lower.contains("noema")
        || lower.contains("dispatch")
        || lower.contains("locus")
        || lower.contains("mitosis")
        || lower.contains("relay")
    {
        "mesh"
    } else if lower.contains("test")
        || lower.contains("clippy")
        || lower.contains("lint")
        || lower.contains("verify")
        || lower.contains("check")
    {
        "test"
    } else if lower.contains("search")
        || lower.contains("grep")
        || lower.contains("find")
        || lower.contains("glob")
        || lower.contains("query")
        || lower.contains("recall")
    {
        "search"
    } else if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("apply")
        || lower.contains("replace")
        || lower.contains("create")
        || lower.contains("delete")
    {
        "edit"
    } else if lower.contains("read")
        || lower.contains("view")
        || lower.contains("open")
        || lower.contains("inspect")
        || lower.contains("list")
        || lower.contains("cat")
    {
        "read"
    } else {
        "exec"
    }
}

pub fn normalize_tool_status(raw: Option<&str>) -> &'static str {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "running";
    };
    let lower = val.to_ascii_lowercase();
    if lower.contains("fail") || lower.contains("error") || lower.contains("cancel") {
        "failed"
    } else if lower.contains("approval") || lower.contains("input_required") {
        "awaiting_approval"
    } else if lower.contains("complete")
        || lower.contains("done")
        || lower.contains("succeed")
        || lower == "ok"
    {
        "completed"
    } else {
        "running"
    }
}

pub fn summarize_thinking_text(raw: &str) -> String {
    let mut out = String::with_capacity(MAX_THINKING_SUMMARY_BYTES + 4);
    let mut truncated = false;
    for word in raw.split_whitespace() {
        let sep = if out.is_empty() { 0 } else { 1 };
        if out.len().saturating_add(sep).saturating_add(word.len()) > MAX_THINKING_SUMMARY_BYTES {
            if out.len().saturating_add(sep) < MAX_THINKING_SUMMARY_BYTES {
                if sep == 1 {
                    out.push(' ');
                }
                let rem = MAX_THINKING_SUMMARY_BYTES.saturating_sub(out.len());
                out.push_str(truncate_utf8_bytes(word, rem));
            }
            truncated = true;
            break;
        }
        if sep == 1 {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.is_empty() {
        return "Completed reasoning".to_string();
    }
    if truncated {
        let trimmed_len = out.trim_end().len();
        out.truncate(trimmed_len);
        out.push_str("...");
    }
    out
}

pub fn build_tool_group_label(steps: &[ToolActivityStep]) -> String {
    if steps.is_empty() {
        return "No tool steps".to_string();
    }
    let mut read_n = 0u32;
    let mut edit_n = 0u32;
    let mut exec_n = 0u32;
    let mut test_n = 0u32;
    let mut search_n = 0u32;
    let mut mesh_n = 0u32;

    for step in steps {
        match step.category.as_str() {
            "read" => read_n = read_n.saturating_add(1),
            "edit" => edit_n = edit_n.saturating_add(1),
            "test" => test_n = test_n.saturating_add(1),
            "search" => search_n = search_n.saturating_add(1),
            "mesh" => mesh_n = mesh_n.saturating_add(1),
            _ => exec_n = exec_n.saturating_add(1),
        }
    }

    let mut parts = Vec::new();
    if read_n > 0 {
        parts.push(pluralize(read_n, "Read", "file", "files"));
    }
    if search_n > 0 {
        parts.push(pluralize(search_n, "Searched", "query", "queries"));
    }
    if edit_n > 0 {
        parts.push(pluralize(edit_n, "Edited", "file", "files"));
    }
    if test_n > 0 {
        parts.push(pluralize(test_n, "Ran", "check", "checks"));
    }
    if mesh_n > 0 {
        parts.push(pluralize(
            mesh_n,
            "Dispatched",
            "mesh action",
            "mesh actions",
        ));
    }
    if exec_n > 0 {
        parts.push(pluralize(exec_n, "Ran", "command", "commands"));
    }
    parts.join(", ")
}

fn pluralize(count: u32, verb: &str, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{verb} {count} {noun}")
}

pub(super) fn extract_target_hint(raw_input: Option<&serde_json::Value>) -> Option<String> {
    let obj = raw_input?.as_object()?;
    for key in [
        "path", "file", "filePath", "target", "command", "cmd", "query", "hostId",
    ] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(truncate_utf8_bytes(trimmed, 120).to_string());
            }
        }
    }
    None
}

pub(super) fn extract_exit_code(raw_output: Option<&serde_json::Value>) -> Option<i32> {
    let obj = raw_output?.as_object()?;
    for key in ["exitCode", "exit_code", "code"] {
        if let Some(narrow) = obj
            .get(key)
            .and_then(|v| v.as_i64())
            .and_then(|code| i32::try_from(code).ok())
        {
            return Some(narrow);
        }
    }
    None
}

pub(super) fn summarize_diff_value(diff: Option<&serde_json::Value>) -> Option<String> {
    let val = diff?;
    if let Some(s) = val.as_str() {
        let mut adds = 0u32;
        let mut dels = 0u32;
        for line in s.lines() {
            if line.starts_with('+') && !line.starts_with("+++") {
                adds = adds.saturating_add(1);
            } else if line.starts_with('-') && !line.starts_with("---") {
                dels = dels.saturating_add(1);
            }
        }
        if adds > 0 || dels > 0 {
            return Some(format!("+{adds} -{dels}"));
        }
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(truncate_utf8_bytes(trimmed, 80).to_string());
        }
    }
    if let Some(obj) = val.as_object() {
        let adds = obj.get("additions").and_then(|v| v.as_u64());
        let dels = obj.get("deletions").and_then(|v| v.as_u64());
        if let (Some(a), Some(d)) = (adds, dels) {
            return Some(format!("+{a} -{d}"));
        }
    }
    None
}
