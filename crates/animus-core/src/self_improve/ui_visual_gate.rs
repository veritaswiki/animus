//! Permanent fail-closed UI/UX visual & quality audit gate for autonomous self-improvement runs.
//!
//! Any autonomous patch touching UI surfaces (`web/`, `desktop/`, `genui` / `generative_ui`)
//! MUST provide [`UiVisualAuditEvidence`] covering:
//! - Full 3-viewport (`1440x900`, `1024x768`, `390x844`) × 2-theme (`dark`, `light`) matrix
//! - In v2 flagship audits ([`validate_ui_visual_audit_v2`]): bilingual locale coverage
//!   (`"zh-CN"`, `"en"`), `break_ui_checked == true`, and `bundle_budget_passed == true`
//! - Non-empty real screenshots, passing interactive checks, zero P0/P1 defects, an approved
//!   non-retired reviewer model (e.g. `gemini-4-hydrogen` / `claude-opus-5-5`), and
//!   `iteration_round` within `1..=3` (circuit breaker stops the loop after 3 rounds).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Mandatory viewport coverage for UI visual audits.
pub const REQUIRED_UI_VIEWPORTS: [&str; 3] = ["1440x900", "1024x768", "390x844"];

/// Mandatory theme coverage for UI visual audits.
pub const REQUIRED_UI_THEMES: [&str; 2] = ["dark", "light"];

/// Mandatory bilingual locale coverage for v2 UI visual audits.
pub const REQUIRED_UI_LOCALES: [&str; 2] = ["zh-CN", "en"];

/// Maximum allowed self-iteration rounds before tripping the UI visual circuit breaker.
pub const MAX_UI_VISUAL_AUDIT_ROUNDS: u8 = 3;

/// Retired low-cost model identifiers explicitly forbidden as visual reviewers.
const RETIRED_REVIEWER_MODEL_PATTERNS: [&str; 3] = [
    "deepseek-v4.1-flash",
    "deepseek_v4.1_flash",
    "deepseek-v4-flash",
];

/// Structured evidence of a multi-viewport × dual-theme × bilingual real screenshot,
/// interactive flow, `break-ui` stress check, and bundle-budget UI audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiVisualAuditEvidence {
    /// Independent visual reviewer model (e.g. `"gemini-4-hydrogen"` or `"claude-opus-5-5"`).
    pub reviewer_model: String,
    /// Verified viewports (must cover `"1440x900"`, `"1024x768"`, `"390x844"`).
    #[serde(default)]
    pub viewports: Vec<String>,
    /// Verified themes (must cover `"dark"`, `"light"`).
    #[serde(default)]
    pub themes: Vec<String>,
    /// Verified UI locales (must cover `"zh-CN"` and `"en"` whenever populated, and always in v2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locales: Vec<String>,
    /// Captured real PNG screenshot paths or artifact references (must be non-empty).
    #[serde(default)]
    pub screenshot_paths: Vec<String>,
    /// Whether interactive user-flow checks succeeded on the live rendered UI.
    pub interactive_checks_passed: bool,
    /// Whether extreme dirty-data (`break-ui`) overflow/wrapping stress checks passed.
    #[serde(default)]
    pub break_ui_checked: bool,
    /// Whether frontend bundle-size budget assertions passed.
    #[serde(default)]
    pub bundle_budget_passed: bool,
    /// Blocking P0 visual/UX defects remaining (must be `0`).
    pub p0_count: u32,
    /// Blocking P1 visual/UX defects remaining (must be `0`).
    pub p1_count: u32,
    /// Non-blocking P2 polish notes recorded by the reviewer.
    pub p2_count: u32,
    /// Visual audit iteration round (`1..=3`; `0` or `>3` trips the circuit breaker).
    pub iteration_round: u8,
}

/// Returns `true` if any touched path hits a UI/UX surface (`web/`, `desktop/`, or `genui`).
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
            || norm.starts_with("desktop/")
            || norm.contains("/desktop/")
            || norm.contains("genui")
            || norm.contains("generative_ui")
    })
}

/// Extracts changed file paths from a unified git diff (`diff --git ...` / `+++ b/...`).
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

/// Fail-closed validation of [`UiVisualAuditEvidence`] prior to opening a UI-touching PR.
///
/// Backwards-compatible with legacy v1 evidence where `locales` is empty; whenever `locales`
/// is non-empty, both `"zh-CN"` and `"en"` must be covered. For flagship v2 audits enforcing
/// mandatory bilingual coverage, `break-ui` stress checks, and frontend bundle budgets, use
/// [`validate_ui_visual_audit_v2`].
pub fn validate_ui_visual_audit(evidence: Option<&UiVisualAuditEvidence>) -> Result<(), String> {
    let Some(ev) = evidence else {
        return Err(
            "UI visual audit evidence missing for UI-touching patch (fail-closed gate)".to_string(),
        );
    };

    let model_norm = ev.reviewer_model.trim().to_ascii_lowercase();
    if model_norm.is_empty() {
        return Err(
            "UI visual audit reviewer_model cannot be empty (recommended: gemini-4-hydrogen or claude-opus-5-5)"
                .to_string(),
        );
    }
    if RETIRED_REVIEWER_MODEL_PATTERNS
        .iter()
        .any(|retired| model_norm.contains(retired))
    {
        return Err(format!(
            "retired reviewer model '{}' is forbidden; use gemini-4-hydrogen or claude-opus-5-5",
            ev.reviewer_model.trim()
        ));
    }

    if ev.iteration_round == 0 || ev.iteration_round > MAX_UI_VISUAL_AUDIT_ROUNDS {
        return Err(format!(
            "UI visual audit circuit breaker tripped: iteration_round={} outside 1..={MAX_UI_VISUAL_AUDIT_ROUNDS}; halt auto-loop and escalate",
            ev.iteration_round
        ));
    }

    let normalized_viewports: BTreeSet<String> = ev
        .viewports
        .iter()
        .map(|v| normalize_viewport(v))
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
        validate_required_locales(&ev.locales)?;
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

/// Fail-closed v2 validation enforcing all v1 checks plus bilingual (`"zh-CN"` + `"en"`) locale
/// coverage, `break_ui_checked == true`, and `bundle_budget_passed == true`.
pub fn validate_ui_visual_audit_v2(evidence: Option<&UiVisualAuditEvidence>) -> Result<(), String> {
    validate_ui_visual_audit(evidence)?;
    let Some(ev) = evidence else {
        return Err(
            "UI visual audit evidence missing for UI-touching patch (fail-closed v2 gate)"
                .to_string(),
        );
    };

    validate_required_locales(&ev.locales)?;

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

fn validate_required_locales(locales: &[String]) -> Result<(), String> {
    let normalized_locales: BTreeSet<String> = locales
        .iter()
        .map(|l| normalize_locale(l))
        .filter(|l| !l.is_empty())
        .collect();
    let missing_locales: Vec<&str> = REQUIRED_UI_LOCALES
        .iter()
        .copied()
        .filter(|req| !normalized_locales.contains(*req))
        .collect();
    if !missing_locales.is_empty() {
        return Err(format!(
            "UI visual audit missing required locale(s): {}",
            missing_locales.join(", ")
        ));
    }
    Ok(())
}

/// Renders the visual audit evidence summary appended to the PR evidence card.
pub fn format_ui_visual_audit_section(ev: &UiVisualAuditEvidence) -> String {
    let screenshots = ev
        .screenshot_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .count();
    let mut out = format!(
        "\n### UI Visual Audit Gate (PASS)\n\
         - **Reviewer Model**: `{}`\n\
         - **Viewport × Theme Matrix**: `[{}]` × `[{}]`\n\
         - **Screenshots Verified**: `{screenshots}`\n\
         - **Interactive Checks**: `{}`\n\
         - **Iteration Round**: `{}/{MAX_UI_VISUAL_AUDIT_ROUNDS}`\n\
         - **Findings**: `P0={} / P1={} / P2={}`\n",
        ev.reviewer_model.trim(),
        ev.viewports.join(", "),
        ev.themes.join(", "),
        if ev.interactive_checks_passed {
            "PASS"
        } else {
            "FAIL"
        },
        ev.iteration_round,
        ev.p0_count,
        ev.p1_count,
        ev.p2_count,
    );
    if !ev.locales.is_empty() {
        out.push_str(&format!("- **Locales**: `[{}]`\n", ev.locales.join(", ")));
    }
    if ev.break_ui_checked || ev.bundle_budget_passed {
        out.push_str(&format!(
            "- **Break-UI Stress Check**: `{}` | **Bundle Budget**: `{}`\n",
            if ev.break_ui_checked { "PASS" } else { "FAIL" },
            if ev.bundle_budget_passed {
                "PASS"
            } else {
                "FAIL"
            },
        ));
    }
    out
}

fn normalize_viewport(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace('×', "x")
        .replace(' ', "")
}

fn normalize_locale(raw: &str) -> String {
    let compact = raw.trim().replace('_', "-").to_ascii_lowercase();
    match compact.as_str() {
        "zh-cn" => "zh-CN".to_string(),
        "en" | "en-us" => "en".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_v2_evidence() -> UiVisualAuditEvidence {
        UiVisualAuditEvidence {
            reviewer_model: "gemini-4-hydrogen".to_string(),
            viewports: vec![
                "1440x900".to_string(),
                "1024x768".to_string(),
                "390x844".to_string(),
            ],
            themes: vec!["dark".to_string(), "light".to_string()],
            locales: vec!["zh-CN".to_string(), "en".to_string()],
            screenshot_paths: vec![
                "artifacts/1440x900-dark-zh-CN.png".to_string(),
                "artifacts/390x844-light-en.png".to_string(),
            ],
            interactive_checks_passed: true,
            break_ui_checked: true,
            bundle_budget_passed: true,
            p0_count: 0,
            p1_count: 0,
            p2_count: 1,
            iteration_round: 1,
        }
    }

    #[test]
    fn legacy_v1_json_deserializes_with_defaults_and_passes_v1_but_fails_v2() {
        let legacy_json = r#"{
            "reviewerModel": "gemini-4-hydrogen",
            "viewports": ["1440x900", "1024x768", "390x844"],
            "themes": ["dark", "light"],
            "screenshotPaths": ["artifacts/1440x900-dark.png"],
            "interactiveChecksPassed": true,
            "p0Count": 0,
            "p1Count": 0,
            "p2Count": 0,
            "iterationRound": 1
        }"#;
        let ev: UiVisualAuditEvidence = serde_json::from_str(legacy_json).unwrap();
        assert!(ev.locales.is_empty());
        assert!(!ev.break_ui_checked);
        assert!(!ev.bundle_budget_passed);
        assert!(validate_ui_visual_audit(Some(&ev)).is_ok());

        let v2_err = validate_ui_visual_audit_v2(Some(&ev)).unwrap_err();
        assert!(v2_err.contains("zh-CN"));
        assert!(v2_err.contains("en"));
    }

    #[test]
    fn partial_locales_fail_closed_in_both_v1_and_v2() {
        let mut ev = sample_v2_evidence();
        ev.locales = vec!["en".to_string()];

        let v1_err = validate_ui_visual_audit(Some(&ev)).unwrap_err();
        assert!(v1_err.contains("zh-CN"));

        let v2_err = validate_ui_visual_audit_v2(Some(&ev)).unwrap_err();
        assert!(v2_err.contains("zh-CN"));
    }

    #[test]
    fn v2_enforces_bilingual_locales_break_ui_and_bundle_budget() {
        let ok = sample_v2_evidence();
        assert!(validate_ui_visual_audit(Some(&ok)).is_ok());
        assert!(validate_ui_visual_audit_v2(Some(&ok)).is_ok());

        let mut no_break_ui = sample_v2_evidence();
        no_break_ui.break_ui_checked = false;
        let err = validate_ui_visual_audit_v2(Some(&no_break_ui)).unwrap_err();
        assert!(err.contains("break_ui_checked"));

        let mut no_budget = sample_v2_evidence();
        no_budget.bundle_budget_passed = false;
        let err = validate_ui_visual_audit_v2(Some(&no_budget)).unwrap_err();
        assert!(err.contains("bundle_budget_passed"));

        let mut case_variant_locales = sample_v2_evidence();
        case_variant_locales.locales = vec!["zh_cn".to_string(), "EN".to_string()];
        assert!(validate_ui_visual_audit_v2(Some(&case_variant_locales)).is_ok());

        let rendered = format_ui_visual_audit_section(&ok);
        assert!(rendered.contains("Locales"));
        assert!(rendered.contains("zh-CN, en"));
        assert!(rendered.contains("Break-UI Stress Check"));
        assert!(rendered.contains("Bundle Budget"));
    }
}
