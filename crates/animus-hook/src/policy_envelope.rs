use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, SystemTime};

use animus_protocol::hook::{HookEvent, HookOutput};
use animus_protocol::kguard::{
    evaluate_policy_envelope_v2, PolicyEnvelopeV2, PolicyEvaluationRequest, DENY_MALFORMED_INPUT,
    DENY_OVERSIZED_INPUT,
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

fn inspect_policy_file(path: &Path) -> Result<(u64, Option<SystemTime>), String> {
    let p = path.display();
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("failed to inspect policy envelope '{p}': {e}"))?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        return Err(format!("refusing to load symlink policy envelope '{p}'"));
    }
    if !ft.is_file() {
        return Err(format!(
            "refusing to load non-regular policy envelope '{p}'"
        ));
    }
    if meta.len() > MAX_POLICY_ENVELOPE_BYTES as u64 {
        return Err(format!(
            "policy envelope '{p}' exceeded maximum allowed size of {MAX_POLICY_ENVELOPE_BYTES} bytes"
        ));
    }
    Ok((meta.len(), meta.modified().ok()))
}

pub fn load_policy_envelope_bounded(path: &Path) -> Result<PolicyEnvelopeV2, String> {
    let _ = inspect_policy_file(path)?;
    let text =
        crate::read_regular_utf8_bounded(path, MAX_POLICY_ENVELOPE_BYTES, "policy envelope")?;
    serde_json::from_str::<PolicyEnvelopeV2>(&text)
        .map_err(|e| format!("failed to parse policy envelope '{}': {e}", path.display()))
}

pub fn load_policy_envelope_cached(path: &Path) -> Result<PolicyEnvelopeV2, String> {
    let (len, modified) = inspect_policy_file(path)?;
    {
        let guard = cache_lock()
            .read()
            .map_err(|_| "policy envelope cache read lock poisoned")?;
        if let Some(e) = guard.as_ref() {
            if e.path == path && e.len == len && e.modified == modified {
                return Ok(e.envelope.clone());
            }
        }
    }
    let loaded = load_policy_envelope_bounded(path)?;
    let mut guard = cache_lock()
        .write()
        .map_err(|_| "policy envelope cache write lock poisoned")?;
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
                    "{DENY_OVERSIZED_INPUT}: stdin exceeded policy envelope cap of {max_bytes} bytes"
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

macro_rules! phase_dispatch {
    ($name:ident, $phase:expr) => {
        pub fn $name(
            socket_path: &Path,
            timeout: Duration,
            stdin_json: &str,
            envelope_path: Option<&Path>,
            eval_req: Option<&PolicyEvaluationRequest>,
            hmac_key: Option<&[u8]>,
        ) -> serde_json::Value {
            dispatch_lifecycle_phase(
                $phase,
                socket_path,
                timeout,
                stdin_json,
                envelope_path,
                eval_req,
                hmac_key,
            )
        }
    };
}

phase_dispatch!(dispatch_before_start, HookLifecyclePhase::BeforeStart);
phase_dispatch!(dispatch_pre_tool_call, HookLifecyclePhase::PreToolCall);
phase_dispatch!(
    dispatch_post_tool_result,
    HookLifecyclePhase::PostToolResult
);
phase_dispatch!(dispatch_pre_settle, HookLifecyclePhase::PreSettle);
