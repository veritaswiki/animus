use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use super::{
    DENY_CACHE_PREFIX_DRIFT, DENY_EFFORT_DRIFT, DENY_MODEL_DRIFT, DENY_PREFIX_RATIO_BREACH,
    DENY_TOOL_DRIFT,
};

pub const DEFAULT_MIN_PREFIX_CACHE_RATIO: f64 = 0.95;
pub const MAX_TRACKED_PREFIX_SESSIONS: usize = 4096;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrefixFingerprint {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub tool_set_hash: Option<String>,
    #[serde(default)]
    pub prompt_prefix_hash: Option<String>,
}

impl PrefixFingerprint {
    pub fn is_empty(&self) -> bool {
        is_blank(&self.model)
            && is_blank(&self.effort)
            && is_blank(&self.tool_set_hash)
            && is_blank(&self.prompt_prefix_hash)
    }

    pub fn normalized(&self) -> Self {
        Self {
            model: norm_field(&self.model, true),
            effort: norm_field(&self.effort, true),
            tool_set_hash: norm_field(&self.tool_set_hash, false),
            prompt_prefix_hash: norm_field(&self.prompt_prefix_hash, false),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrefixDriftKind {
    ModelDrift,
    EffortDrift,
    ToolSetDrift,
    PrefixHashDrift,
    RatioBreach,
}

impl PrefixDriftKind {
    pub const fn deny_code(self) -> &'static str {
        match self {
            Self::ModelDrift => DENY_MODEL_DRIFT,
            Self::EffortDrift => DENY_EFFORT_DRIFT,
            Self::ToolSetDrift => DENY_TOOL_DRIFT,
            Self::PrefixHashDrift => DENY_CACHE_PREFIX_DRIFT,
            Self::RatioBreach => DENY_PREFIX_RATIO_BREACH,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefixGuardStatus {
    pub session_id: String,
    pub pinned: bool,
    pub total_turns: u64,
    pub stable_turns: u64,
    pub drifted_turns: u64,
    pub cache_hit_ratio: f64,
    pub threshold: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<PrefixDriftKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<PrefixFingerprint>,
}

#[derive(Debug, Clone)]
struct SessionPrefixState {
    baseline: PrefixFingerprint,
    total_turns: u64,
    stable_turns: u64,
    drifted_turns: u64,
    threshold: f64,
}

#[derive(Debug, Clone, Default)]
pub struct PrefixStabilityGuard {
    sessions: BTreeMap<String, SessionPrefixState>,
    order: VecDeque<String>,
}

impl PrefixStabilityGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pin(
        &mut self,
        session_id: &str,
        fp: PrefixFingerprint,
        threshold: f64,
    ) -> PrefixGuardStatus {
        let baseline = fp.normalized();
        let threshold = sanitize_threshold(threshold);
        if baseline.is_empty() {
            return unpinned_status(session_id, threshold);
        }
        let key = session_id.to_string();
        let is_new = !self.sessions.contains_key(&key);
        self.evict_if_needed(&key);
        let state = SessionPrefixState {
            baseline,
            total_turns: 0,
            stable_turns: 0,
            drifted_turns: 0,
            threshold,
        };
        let status = build_status(session_id, &state, state.threshold, None);
        self.sessions.insert(key.clone(), state);
        if is_new {
            self.order.push_back(key);
        }
        status
    }

    pub fn evaluate_turn(
        &mut self,
        session_id: &str,
        observed: &PrefixFingerprint,
        min_ratio: f64,
    ) -> Result<PrefixGuardStatus, Box<(PrefixDriftKind, String, PrefixGuardStatus)>> {
        let obs = observed.normalized();
        let threshold = sanitize_threshold(min_ratio);

        if let Some(state) = self.sessions.get_mut(session_id) {
            state.threshold = threshold;
            if let Some((kind, reason)) = detect_field_drift(&state.baseline, &obs) {
                state.total_turns = state.total_turns.saturating_add(1);
                state.drifted_turns = state.drifted_turns.saturating_add(1);
                let status = build_status(session_id, state, threshold, Some(kind));
                return Err(Box::new((kind, reason, status)));
            }
            state.total_turns = state.total_turns.saturating_add(1);
            state.stable_turns = state.stable_turns.saturating_add(1);
            let ratio = compute_ratio(state.stable_turns, state.total_turns);
            if ratio < threshold {
                let kind = PrefixDriftKind::RatioBreach;
                let reason = format!(
                    "prefix cache hit ratio {:.4} below threshold {:.4}",
                    ratio, threshold
                );
                let status = build_status(session_id, state, threshold, Some(kind));
                return Err(Box::new((kind, reason, status)));
            }
            return Ok(build_status(session_id, state, threshold, None));
        }

        if obs.is_empty() {
            return Ok(unpinned_status(session_id, threshold));
        }

        let key = session_id.to_string();
        self.evict_if_needed(&key);
        let state = SessionPrefixState {
            baseline: obs,
            total_turns: 1,
            stable_turns: 1,
            drifted_turns: 0,
            threshold,
        };
        let status = build_status(session_id, &state, threshold, None);
        self.sessions.insert(key.clone(), state);
        self.order.push_back(key);
        Ok(status)
    }

    pub fn stats(&self, session_id: &str, min_ratio: f64) -> PrefixGuardStatus {
        let threshold = sanitize_threshold(min_ratio);
        match self.sessions.get(session_id) {
            Some(state) => {
                let ratio = compute_ratio(state.stable_turns, state.total_turns);
                let drift = if state.total_turns > 0 && ratio < threshold {
                    Some(PrefixDriftKind::RatioBreach)
                } else {
                    None
                };
                build_status(session_id, state, threshold, drift)
            }
            None => unpinned_status(session_id, threshold),
        }
    }

    pub fn all_statuses(&self, min_ratio: f64) -> Vec<PrefixGuardStatus> {
        let threshold = sanitize_threshold(min_ratio);
        self.sessions
            .iter()
            .map(|(sid, state)| {
                let ratio = compute_ratio(state.stable_turns, state.total_turns);
                let drift = if state.total_turns > 0 && ratio < threshold {
                    Some(PrefixDriftKind::RatioBreach)
                } else {
                    None
                };
                build_status(sid, state, threshold, drift)
            })
            .collect()
    }

    fn evict_if_needed(&mut self, incoming_key: &str) {
        if self.sessions.contains_key(incoming_key) {
            return;
        }
        while self.sessions.len() >= MAX_TRACKED_PREFIX_SESSIONS {
            match self.order.pop_front() {
                Some(oldest) => {
                    self.sessions.remove(&oldest);
                }
                None => break,
            }
        }
    }
}

fn is_blank(val: &Option<String>) -> bool {
    match val {
        Some(s) => s.trim().is_empty(),
        None => true,
    }
}

fn norm_field(val: &Option<String>, lowercase: bool) -> Option<String> {
    match val {
        Some(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if lowercase {
                Some(trimmed.to_ascii_lowercase())
            } else {
                Some(trimmed.to_string())
            }
        }
        None => None,
    }
}

fn sanitize_threshold(threshold: f64) -> f64 {
    if threshold.is_finite() {
        threshold.clamp(0.0, 1.0)
    } else {
        DEFAULT_MIN_PREFIX_CACHE_RATIO
    }
}

fn compute_ratio(stable_turns: u64, total_turns: u64) -> f64 {
    if total_turns == 0 {
        1.0
    } else {
        stable_turns as f64 / total_turns as f64
    }
}

fn detect_field_drift(
    baseline: &PrefixFingerprint,
    observed: &PrefixFingerprint,
) -> Option<(PrefixDriftKind, String)> {
    let checks = [
        (
            "model",
            &baseline.model,
            &observed.model,
            PrefixDriftKind::ModelDrift,
        ),
        (
            "effort",
            &baseline.effort,
            &observed.effort,
            PrefixDriftKind::EffortDrift,
        ),
        (
            "tool_set_hash",
            &baseline.tool_set_hash,
            &observed.tool_set_hash,
            PrefixDriftKind::ToolSetDrift,
        ),
        (
            "prompt_prefix_hash",
            &baseline.prompt_prefix_hash,
            &observed.prompt_prefix_hash,
            PrefixDriftKind::PrefixHashDrift,
        ),
    ];
    for (name, expected_opt, observed_opt, kind) in checks {
        if let Some(expected) = expected_opt {
            if observed_opt.as_deref() != Some(expected.as_str()) {
                let got = observed_opt.as_deref().unwrap_or("<none>");
                return Some((
                    kind,
                    format!("prefix {name} drift: expected '{expected}', observed '{got}'"),
                ));
            }
        }
    }
    None
}

fn build_status(
    session_id: &str,
    state: &SessionPrefixState,
    threshold: f64,
    drift: Option<PrefixDriftKind>,
) -> PrefixGuardStatus {
    PrefixGuardStatus {
        session_id: session_id.to_string(),
        pinned: true,
        total_turns: state.total_turns,
        stable_turns: state.stable_turns,
        drifted_turns: state.drifted_turns,
        cache_hit_ratio: compute_ratio(state.stable_turns, state.total_turns),
        threshold,
        drift,
        baseline: Some(state.baseline.clone()),
    }
}

fn unpinned_status(session_id: &str, threshold: f64) -> PrefixGuardStatus {
    PrefixGuardStatus {
        session_id: session_id.to_string(),
        pinned: false,
        total_turns: 0,
        stable_turns: 0,
        drifted_turns: 0,
        cache_hit_ratio: 1.0,
        threshold,
        drift: None,
        baseline: None,
    }
}
