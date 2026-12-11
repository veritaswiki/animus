use crate::redaction::{redact_json_value, redact_text};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DENY_BANNED_MODEL: &str = "DENY_BANNED_MODEL";
pub const DENY_CACHE_PREFIX_DRIFT: &str = "DENY_CACHE_PREFIX_DRIFT";
pub const DENY_EFFORT_DRIFT: &str = "DENY_EFFORT_DRIFT";
pub const DENY_PROSE_COMMENT: &str = "DENY_PROSE_COMMENT";
pub const DENY_WRITE_DOMAIN_CONFLICT: &str = "DENY_WRITE_DOMAIN_CONFLICT";
pub const DENY_MALFORMED_REQUEST: &str = "DENY_MALFORMED_REQUEST";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteDomainLock {
    pub owner: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarPolicyConfig {
    pub banned_models: Vec<String>,
    pub expected_prefix_hash: Option<String>,
    pub expected_effort: Option<String>,
    pub enforce_zero_prose_comments: bool,
    pub write_locks: Vec<WriteDomainLock>,
}

impl Default for SidecarPolicyConfig {
    fn default() -> Self {
        Self {
            banned_models: vec!["gemini-4-carbon".into(), "carbon".into()],
            expected_prefix_hash: None,
            expected_effort: None,
            enforce_zero_prose_comments: true,
            write_locks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SidecarRequest {
    pub direction: Option<String>,
    pub model: Option<String>,
    pub prompt_prefix_hash: Option<String>,
    pub effort: Option<String>,
    pub worker_id: Option<String>,
    pub write_paths: Option<Vec<String>>,
    pub code_payload: Option<String>,
    pub payload: Option<Value>,
    pub write_locks: Option<Vec<WriteDomainLock>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarResponse {
    pub decision: String,
    pub reason: Option<String>,
    pub code: Option<String>,
    pub redacted: bool,
    pub redaction_hits: usize,
    pub sanitized_payload: Option<Value>,
}

impl SidecarResponse {
    pub fn allow(redacted: bool, redaction_hits: usize, sanitized_payload: Option<Value>) -> Self {
        Self {
            decision: "allow".into(),
            reason: None,
            code: None,
            redacted,
            redaction_hits,
            sanitized_payload,
        }
    }

    pub fn deny(code: &str, reason: impl Into<String>) -> Self {
        Self {
            decision: "deny".into(),
            reason: Some(reason.into()),
            code: Some(code.into()),
            redacted: false,
            redaction_hits: 0,
            sanitized_payload: None,
        }
    }
}

pub fn evaluate_sidecar_json(raw: &[u8], config: &SidecarPolicyConfig) -> SidecarResponse {
    let Ok(text) = std::str::from_utf8(raw).map(str::trim) else {
        return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "invalid utf-8");
    };
    if text.is_empty() {
        return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "empty sidecar request");
    }
    let Ok(req) = serde_json::from_str::<SidecarRequest>(text) else {
        return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "invalid sidecar request json");
    };
    evaluate_sidecar_request(req, config)
}

pub fn evaluate_sidecar_request(
    mut req: SidecarRequest,
    config: &SidecarPolicyConfig,
) -> SidecarResponse {
    if let Some(banned) = find_banned_model(&req, &config.banned_models) {
        return SidecarResponse::deny(DENY_BANNED_MODEL, format!("banned model: {banned}"));
    }
    if let Some(exp) = config.expected_prefix_hash.as_deref() {
        if req.prompt_prefix_hash.as_deref().map(str::trim) != Some(exp.trim()) {
            return SidecarResponse::deny(DENY_CACHE_PREFIX_DRIFT, "prompt prefix hash drifted");
        }
    }
    if let Some(exp) = config.expected_effort.as_deref() {
        let actual = req.effort.as_deref().map(|s| s.trim().to_ascii_lowercase());
        if actual.as_deref() != Some(exp.trim().to_ascii_lowercase().as_str()) {
            return SidecarResponse::deny(DENY_EFFORT_DRIFT, "effort level drifted");
        }
    }
    if config.enforce_zero_prose_comments && has_prose_comment(&req) {
        return SidecarResponse::deny(DENY_PROSE_COMMENT, "prose comment detected");
    }
    if let Some(reason) = check_write_domain_conflicts(&req, config) {
        return SidecarResponse::deny(DENY_WRITE_DOMAIN_CONFLICT, reason);
    }
    let (mut redacted, mut hits) = (false, 0usize);
    if let Some(payload) = req.payload.as_mut() {
        let rep = redact_json_value(payload);
        redacted |= rep.redacted;
        hits = hits.saturating_add(rep.total_hits());
    }
    if let Some(code) = req.code_payload.as_deref() {
        let (_, rep) = redact_text(code);
        redacted |= rep.redacted;
        hits = hits.saturating_add(rep.total_hits());
    }
    SidecarResponse::allow(redacted, hits, req.payload)
}

fn find_banned_model<'a>(req: &'a SidecarRequest, banned: &[String]) -> Option<&'a str> {
    if let Some(m) = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if is_banned(m, banned) {
            return Some(m);
        }
    }
    req.payload
        .as_ref()
        .and_then(|v| find_banned_in_val(v, banned))
}

fn find_banned_in_val<'a>(val: &'a Value, banned: &[String]) -> Option<&'a str> {
    match val {
        Value::Object(map) => map.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case("model") {
                let s = v.as_str().map(str::trim).filter(|s| !s.is_empty());
                if let Some(m) = s.filter(|m| is_banned(m, banned)) {
                    return Some(m);
                }
            }
            find_banned_in_val(v, banned)
        }),
        Value::Array(items) => items.iter().find_map(|v| find_banned_in_val(v, banned)),
        _ => None,
    }
}

fn is_banned(model: &str, banned: &[String]) -> bool {
    let norm = model.trim().to_ascii_lowercase();
    banned.iter().any(|b| {
        let bn = b.trim().to_ascii_lowercase();
        !bn.is_empty() && norm.contains(&bn)
    })
}

fn has_prose_comment(req: &SidecarRequest) -> bool {
    if req
        .code_payload
        .as_deref()
        .is_some_and(contains_prose_comment)
    {
        return true;
    }
    let Some(obj) = req.payload.as_ref().and_then(Value::as_object) else {
        return false;
    };
    ["code", "diff", "patch"].iter().any(|k| {
        obj.get(*k)
            .and_then(Value::as_str)
            .is_some_and(contains_prose_comment)
    })
}

fn is_allowed_hash(t: &str) -> bool {
    if t.starts_with("#[") || t.starts_with("#!") {
        return true;
    }
    let is_sep = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    [
        "#include", "#define", "#ifdef", "#ifndef", "#endif", "#pragma",
    ]
    .iter()
    .any(|d| {
        t.strip_prefix(d)
            .is_some_and(|r| r.is_empty() || r.starts_with(is_sep))
    })
}

fn contains_prose_comment(code: &str) -> bool {
    for line in code.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') && !is_allowed_hash(trimmed) {
            return true;
        }
        let (bytes, mut i, mut in_str) = (line.as_bytes(), 0usize, false);
        while let Some(&b) = bytes.get(i) {
            if in_str {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                in_str = b != b'"';
                i += 1;
                continue;
            }
            match b {
                b'"' => {
                    in_str = true;
                    i += 1;
                }
                b'\'' if bytes.get(i + 1) == Some(&b'\\') && bytes.get(i + 3) == Some(&b'\'') => {
                    i += 4;
                }
                b'\'' if bytes.get(i + 1) != Some(&b'\'') && bytes.get(i + 2) == Some(&b'\'') => {
                    i += 3;
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => return true,
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    let p = line.get(..i).unwrap_or("");
                    if p.ends_with("http:") || p.ends_with("https:") || p.ends_with("file:") {
                        i += 2;
                        continue;
                    }
                    let r = line.get(i..).unwrap_or("");
                    if r.starts_with("//nolint")
                        || r.starts_with("//go:")
                        || r.starts_with("// +build")
                    {
                        break;
                    }
                    return true;
                }
                _ => i += 1,
            }
        }
    }
    false
}

fn check_write_domain_conflicts(req: &SidecarRequest, cfg: &SidecarPolicyConfig) -> Option<String> {
    let paths = req.write_paths.as_deref().filter(|p| !p.is_empty())?;
    let mut norm_reqs = Vec::with_capacity(paths.len());
    for raw in paths {
        let Some(norm) = normalize_path(raw) else {
            return Some(format!("invalid write path: {raw}"));
        };
        norm_reqs.push(norm);
    }
    let worker = req.worker_id.as_deref().map(str::trim).unwrap_or("");
    for lock in cfg
        .write_locks
        .iter()
        .chain(req.write_locks.iter().flatten())
    {
        let owner = lock.owner.trim();
        if !worker.is_empty() && owner == worker {
            continue;
        }
        for nl in lock.paths.iter().filter_map(|p| normalize_path(p)) {
            if let Some(hit) = norm_reqs.iter().find(|r| paths_overlap(r, &nl)) {
                return Some(format!("write path '{hit}' conflicts with lock '{owner}'"));
            }
        }
    }
    None
}

fn normalize_path(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    let is_abs = t.starts_with('/');
    let mut parts = Vec::new();
    for seg in t.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return is_abs.then(|| "/".into());
    }
    Some(if is_abs {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    })
}

fn paths_overlap(a: &str, b: &str) -> bool {
    a == b
        || (a == "/" && b.starts_with('/'))
        || (b == "/" && a.starts_with('/'))
        || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'))
}
