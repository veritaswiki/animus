use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, SystemTime};

use animus_protocol::hook::{HookEvent, HookOutput};
use animus_protocol::kguard::{
    evaluate_policy_envelope_v2, PolicyEnvelopeV2, PolicyEvaluationRequest, DENY_MALFORMED_INPUT,
};

pub const MAX_POLICY_ENVELOPE_BYTES: usize = 256 * 1024;

#[derive(Clone)]
struct CachedPolicyEnvelope {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    envelope: PolicyEnvelopeV2,
}

static POLICY_ENVELOPE_CACHE: OnceLock<RwLock<Option<CachedPolicyEnvelope>>> = OnceLock::new();

fn cache_lock() -> &'static RwLock<Option<CachedPolicyEnvelope>> {
    POLICY_ENVELOPE_CACHE.get_or_init(|| RwLock::new(None))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HookLifecyclePhase {
    BeforeStart,
    PreToolCall,
    PostToolResult,
    PreSettle,
}

impl HookLifecyclePhase {
    pub const fn as_hook_event(self) -> HookEvent {
        match self {
            Self::BeforeStart => HookEvent::SessionStart,
            Self::PreToolCall => HookEvent::PreToolUse,
            Self::PostToolResult => HookEvent::PostToolUse,
            Self::PreSettle => HookEvent::Stop,
        }
    }
}

pub fn clear_policy_envelope_cache() {
    if let Ok(mut guard) = cache_lock().write() {
        *guard = None;
    }
}

fn inspect_regular_policy_file(path: &Path) -> Result<(u64, Option<SystemTime>), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| {
        format!(
            "failed to inspect policy envelope '{}': {e}",
            path.display()
        )
    })?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Err(format!(
            "refusing to load symlink policy envelope '{}'",
            path.display()
        ));
    }
    if !file_type.is_file() {
        return Err(format!(
            "refusing to load non-regular policy envelope '{}'",
            path.display()
        ));
    }
    if meta.len() > MAX_POLICY_ENVELOPE_BYTES as u64 {
        return Err(format!(
            "policy envelope '{}' exceeded maximum allowed size of {MAX_POLICY_ENVELOPE_BYTES} bytes",
            path.display()
        ));
    }
    Ok((meta.len(), meta.modified().ok()))
}

pub fn load_policy_envelope_bounded(path: &Path) -> Result<PolicyEnvelopeV2, String> {
    let _ = inspect_regular_policy_file(path)?;
    let file = fs::File::open(path)
        .map_err(|e| format!("failed to open policy envelope '{}': {e}", path.display()))?;
    let max_bytes = (MAX_POLICY_ENVELOPE_BYTES as u64)
        .checked_add(1)
        .ok_or_else(|| "policy envelope size limit overflow".to_string())?;
    let mut raw = Vec::new();
    file.take(max_bytes)
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read policy envelope '{}': {e}", path.display()))?;
    if raw.len() > MAX_POLICY_ENVELOPE_BYTES {
        return Err(format!(
            "policy envelope '{}' exceeded maximum allowed size of {MAX_POLICY_ENVELOPE_BYTES} bytes",
            path.display()
        ));
    }
    let text = String::from_utf8(raw).map_err(|e| {
        format!(
            "policy envelope '{}' is not valid UTF-8: {e}",
            path.display()
        )
    })?;
    serde_json::from_str::<PolicyEnvelopeV2>(&text)
        .map_err(|e| format!("failed to parse policy envelope '{}': {e}", path.display()))
}

pub fn load_policy_envelope_cached(path: &Path) -> Result<PolicyEnvelopeV2, String> {
    let (len, modified) = inspect_regular_policy_file(path)?;

    {
        let guard = cache_lock()
            .read()
            .map_err(|_| "policy envelope cache read lock poisoned".to_string())?;
        if let Some(entry) = guard.as_ref() {
            if entry.path == path && entry.len == len && entry.modified == modified {
                return Ok(entry.envelope.clone());
            }
        }
    }

    let loaded = load_policy_envelope_bounded(path)?;
    let mut guard = cache_lock()
        .write()
        .map_err(|_| "policy envelope cache write lock poisoned".to_string())?;
    *guard = Some(CachedPolicyEnvelope {
        path: path.to_path_buf(),
        len,
        modified,
        envelope: loaded.clone(),
    });
    Ok(loaded)
}

pub fn dispatch_lifecycle_phase(
    phase: HookLifecyclePhase,
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
    envelope_path: Option<&Path>,
    eval_req: Option<&PolicyEvaluationRequest>,
    hmac_key: Option<&[u8]>,
) -> serde_json::Value {
    if let Some(path) = envelope_path {
        let envelope = match load_policy_envelope_cached(path) {
            Ok(env) => env,
            Err(err) => {
                return HookOutput::deny(format!("{DENY_MALFORMED_INPUT}: {err}")).to_json_value();
            }
        };
        if let Some(max_bytes) = envelope.max_stdin_bytes {
            if stdin_json.len() > max_bytes {
                return HookOutput::deny(format!(
                    "{}: stdin exceeded policy envelope cap of {max_bytes} bytes",
                    animus_protocol::kguard::DENY_OVERSIZED_INPUT
                ))
                .to_json_value();
            }
        }
        if let Some(req) = eval_req {
            let verdict = evaluate_policy_envelope_v2(&envelope, req, hmac_key);
            if !verdict.is_allow() {
                return verdict.to_hook_output().to_json_value();
            }
        }
    }

    crate::dispatch_hook(phase.as_hook_event(), socket_path, timeout, stdin_json)
}

pub fn dispatch_before_start(
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
    envelope_path: Option<&Path>,
    eval_req: Option<&PolicyEvaluationRequest>,
    hmac_key: Option<&[u8]>,
) -> serde_json::Value {
    dispatch_lifecycle_phase(
        HookLifecyclePhase::BeforeStart,
        socket_path,
        timeout,
        stdin_json,
        envelope_path,
        eval_req,
        hmac_key,
    )
}

pub fn dispatch_pre_tool_call(
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
    envelope_path: Option<&Path>,
    eval_req: Option<&PolicyEvaluationRequest>,
    hmac_key: Option<&[u8]>,
) -> serde_json::Value {
    dispatch_lifecycle_phase(
        HookLifecyclePhase::PreToolCall,
        socket_path,
        timeout,
        stdin_json,
        envelope_path,
        eval_req,
        hmac_key,
    )
}

pub fn dispatch_post_tool_result(
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
    envelope_path: Option<&Path>,
    eval_req: Option<&PolicyEvaluationRequest>,
    hmac_key: Option<&[u8]>,
) -> serde_json::Value {
    dispatch_lifecycle_phase(
        HookLifecyclePhase::PostToolResult,
        socket_path,
        timeout,
        stdin_json,
        envelope_path,
        eval_req,
        hmac_key,
    )
}

pub fn dispatch_pre_settle(
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
    envelope_path: Option<&Path>,
    eval_req: Option<&PolicyEvaluationRequest>,
    hmac_key: Option<&[u8]>,
) -> serde_json::Value {
    dispatch_lifecycle_phase(
        HookLifecyclePhase::PreSettle,
        socket_path,
        timeout,
        stdin_json,
        envelope_path,
        eval_req,
        hmac_key,
    )
}
