use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

mod format;
mod reviewer_policy;

#[cfg(test)]
mod gate_test;

pub use format::format_ui_visual_audit_section;

pub const REQUIRED_UI_VIEWPORTS: [&str; 3] = ["1440x900", "1024x768", "390x844"];

pub const REQUIRED_UI_THEMES: [&str; 2] = ["dark", "light"];

pub const REQUIRED_UI_LOCALES: [&str; 2] = ["zh-CN", "en"];

pub const MAX_UI_VISUAL_AUDIT_ROUNDS: u8 = 3;

pub const APPROVED_TOP_TIER_REVIEWER_MODELS: [(&str, &str); 3] = [
    ("gemini-4-neon", "xhigh"),
    ("gemini-4-carbon", "high"),
    ("claude-opus-5-5", "medium"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiVisualAuditEvidence {
    pub reviewer_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_reasoning_level: Option<String>,
    #[serde(default)]
    pub viewports: Vec<String>,
    #[serde(default)]
    pub themes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locales: Vec<String>,
    #[serde(default)]
    pub screenshot_paths: Vec<String>,
    pub interactive_checks_passed: bool,
    #[serde(default)]
    pub break_ui_checked: bool,
    #[serde(default)]
    pub bundle_budget_passed: bool,
    pub p0_count: u32,
    pub p1_count: u32,
    pub p2_count: u32,
    pub iteration_round: u8,
}

pub fn touches_ui_surface(paths: &[String]) -> bool {
    paths.iter().any(|raw| {
        let norm = raw
            .trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_ascii_lowercase();
        if norm.is_empty() {
            return false;
        }
        norm.starts_with("web/")
            || norm.contains("/web/")
            || norm.contains("genui")
            || norm.contains("generative_ui")
    })
}

pub fn extract_diff_changed_paths(unified_diff: &str) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for line in unified_diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() && trimmed != "/dev/null" {
                paths.insert(trimmed.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("diff --git a/") {
            if let Some((_, b_path)) = rest.split_once(" b/") {
                let trimmed = b_path.trim();
                if !trimmed.is_empty() {
                    paths.insert(trimmed.to_string());
                }
            }
        }
    }
    paths.into_iter().collect()
}

pub fn validate_ui_visual_audit(evidence: Option<&UiVisualAuditEvidence>) -> Result<(), String> {
    let Some(ev) = evidence else {
        return Err(
            "UI visual audit evidence missing for UI-touching patch (fail-closed gate)".to_string(),
        );
    };

    reviewer_policy::validate_reviewer_model_and_tier(ev)?;

    if ev.iteration_round == 0 || ev.iteration_round > MAX_UI_VISUAL_AUDIT_ROUNDS {
        return Err(format!(
            "UI visual audit circuit breaker tripped: iteration_round={} outside 1..={MAX_UI_VISUAL_AUDIT_ROUNDS}; halt auto-loop and escalate",
            ev.iteration_round
        ));
    }

    let normalized_viewports: BTreeSet<String> = ev
        .viewports
        .iter()
        .map(|v| format::normalize_viewport(v))
        .filter(|v| !v.is_empty())
        .collect();
    let missing_viewports: Vec<&str> = REQUIRED_UI_VIEWPORTS
        .iter()
        .copied()
        .filter(|req| !normalized_viewports.contains(*req))
        .collect();
    if !missing_viewports.is_empty() {
        return Err(format!(
            "UI visual audit missing required viewport(s): {}",
            missing_viewports.join(", ")
        ));
    }

    let normalized_themes: BTreeSet<String> = ev
        .themes
        .iter()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let missing_themes: Vec<&str> = REQUIRED_UI_THEMES
        .iter()
        .copied()
        .filter(|req| !normalized_themes.contains(*req))
        .collect();
    if !missing_themes.is_empty() {
        return Err(format!(
            "UI visual audit missing required theme(s): {}",
            missing_themes.join(", ")
        ));
    }

    if !ev.locales.is_empty() {
        format::validate_required_locales(&ev.locales)?;
    }

    let valid_screenshots = ev
        .screenshot_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .count();
    if valid_screenshots == 0 {
        return Err("UI visual audit requires at least one real screenshot path".to_string());
    }

    if !ev.interactive_checks_passed {
        return Err("UI visual audit interactive_checks_passed is false".to_string());
    }

    if ev.p0_count > 0 || ev.p1_count > 0 {
        return Err(format!(
            "UI visual audit reported blocking findings (P0={}, P1={}); zero P0/P1 required before PR",
            ev.p0_count, ev.p1_count
        ));
    }

    Ok(())
}

pub fn validate_ui_visual_audit_v2(evidence: Option<&UiVisualAuditEvidence>) -> Result<(), String> {
    validate_ui_visual_audit(evidence)?;
    let Some(ev) = evidence else {
        return Err(
            "UI visual audit evidence missing for UI-touching patch (fail-closed v2 gate)"
                .to_string(),
        );
    };

    format::validate_required_locales(&ev.locales)?;

    if !ev.break_ui_checked {
        return Err(
            "UI visual audit v2 requires break_ui_checked == true (extreme dirty-data stress verification)"
                .to_string(),
        );
    }

    if !ev.bundle_budget_passed {
        return Err(
            "UI visual audit v2 requires bundle_budget_passed == true (frontend size budget assertion)"
                .to_string(),
        );
    }

    Ok(())
}
