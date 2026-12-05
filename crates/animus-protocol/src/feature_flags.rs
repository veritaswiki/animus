//! Typed runtime feature flags with channel scoping, kill-date expiry, and emergency kill-switch.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::channel::Channel;

/// Strongly typed feature flag keys governed by [`FeatureEvaluator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FeatureKey {
    ControlPlaneMcp,
    A2aRelay,
    FastLoopTrace,
    SlowLoopShadowReplay,
    VarlockSecretProxy,
    AdaptiveRateLimit,
    AuditHashChainV2,
    HybridPqKem,
    UiGameFeelFx,
    OfflineSyncOutbox,
}

impl FeatureKey {
    /// Returns all canonical feature keys in deterministic order.
    pub const fn all() -> &'static [Self] {
        &[
            Self::ControlPlaneMcp,
            Self::A2aRelay,
            Self::FastLoopTrace,
            Self::SlowLoopShadowReplay,
            Self::VarlockSecretProxy,
            Self::AdaptiveRateLimit,
            Self::AuditHashChainV2,
            Self::HybridPqKem,
            Self::UiGameFeelFx,
            Self::OfflineSyncOutbox,
        ]
    }
}

/// Declarative rule governing a single [`FeatureKey`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureFlagRule {
    pub enabled: bool,
    #[serde(default)]
    pub channels: Vec<Channel>,
    #[serde(default)]
    pub allow_harnesses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_date: Option<DateTime<Utc>>,
    #[serde(default)]
    pub kill_switch: bool,
}

impl FeatureFlagRule {
    /// Creates an enabled rule active across all channels and harnesses.
    pub const fn enabled_all() -> Self {
        Self {
            enabled: true,
            channels: Vec::new(),
            allow_harnesses: Vec::new(),
            kill_date: None,
            kill_switch: false,
        }
    }

    /// Creates a disabled rule.
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            channels: Vec::new(),
            allow_harnesses: Vec::new(),
            kill_date: None,
            kill_switch: false,
        }
    }
}

/// Evaluation context for deterministic feature flag resolution.
#[derive(Debug, Clone)]
pub struct FeatureEvalContext<'a> {
    pub channel: Channel,
    pub harness_id: &'a str,
    pub now: DateTime<Utc>,
}

/// Pure, deterministic feature flag registry and evaluator.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureEvaluator {
    pub rules: BTreeMap<FeatureKey, FeatureFlagRule>,
}

impl FeatureEvaluator {
    /// Constructs default baseline feature rules aligned with Animus production defaults.
    pub fn with_defaults() -> Self {
        let mut rules = BTreeMap::new();
        for &key in FeatureKey::all() {
            let rule = match key {
                FeatureKey::ControlPlaneMcp
                | FeatureKey::FastLoopTrace
                | FeatureKey::VarlockSecretProxy
                | FeatureKey::AdaptiveRateLimit
                | FeatureKey::AuditHashChainV2
                | FeatureKey::HybridPqKem
                | FeatureKey::UiGameFeelFx
                | FeatureKey::OfflineSyncOutbox => FeatureFlagRule::enabled_all(),
                FeatureKey::A2aRelay | FeatureKey::SlowLoopShadowReplay => {
                    FeatureFlagRule::disabled()
                }
            };
            rules.insert(key, rule);
        }
        Self { rules }
    }

    /// Sets or overrides a rule for `key`.
    pub fn set_rule(&mut self, key: FeatureKey, rule: FeatureFlagRule) {
        self.rules.insert(key, rule);
    }

    /// Evaluates whether `key` is active under `ctx`.
    ///
    /// Precedence (fail-closed):
    /// 1. Missing rule -> `false`
    /// 2. `kill_switch == true` -> `false`
    /// 3. `kill_date` reached (`ctx.now >= kill_date`) -> `false`
    /// 4. `enabled == false` -> `false`
    /// 5. Non-empty `channels` must contain `ctx.channel`
    /// 6. Non-empty `allow_harnesses` must contain `ctx.harness_id`
    pub fn is_enabled(&self, key: FeatureKey, ctx: &FeatureEvalContext<'_>) -> bool {
        let Some(rule) = self.rules.get(&key) else {
            return false;
        };
        if rule.kill_switch || !rule.enabled {
            return false;
        }
        if let Some(kill_date) = rule.kill_date {
            if ctx.now >= kill_date {
                return false;
            }
        }
        if !rule.channels.is_empty() && !rule.channels.contains(&ctx.channel) {
            return false;
        }
        if !rule.allow_harnesses.is_empty()
            && !rule.allow_harnesses.iter().any(|h| h == ctx.harness_id)
        {
            return false;
        }
        true
    }

    /// Produces a deterministic boolean snapshot of all known feature keys for `ctx`.
    pub fn snapshot(&self, ctx: &FeatureEvalContext<'_>) -> BTreeMap<FeatureKey, bool> {
        let mut out = BTreeMap::new();
        for &key in FeatureKey::all() {
            out.insert(key, self.is_enabled(key, ctx));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn kill_switch_and_kill_date_fail_closed() {
        let mut eval = FeatureEvaluator::with_defaults();
        let now = Utc::now();
        let ctx = FeatureEvalContext {
            channel: Channel::Dev,
            harness_id: "harness-dev-1",
            now,
        };
        assert!(eval.is_enabled(FeatureKey::AdaptiveRateLimit, &ctx));

        let mut killed = FeatureFlagRule::enabled_all();
        killed.kill_switch = true;
        eval.set_rule(FeatureKey::AdaptiveRateLimit, killed);
        assert!(!eval.is_enabled(FeatureKey::AdaptiveRateLimit, &ctx));

        let mut expired = FeatureFlagRule::enabled_all();
        expired.kill_date = Some(now - Duration::seconds(1));
        eval.set_rule(FeatureKey::UiGameFeelFx, expired);
        assert!(!eval.is_enabled(FeatureKey::UiGameFeelFx, &ctx));

        let mut scoped = FeatureFlagRule::enabled_all();
        scoped.channels = vec![Channel::Stable];
        eval.set_rule(FeatureKey::HybridPqKem, scoped);
        assert!(!eval.is_enabled(FeatureKey::HybridPqKem, &ctx));
    }
}
