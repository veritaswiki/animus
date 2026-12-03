//! Permanent fail-closed UI/UX visual audit gate for autonomous self-improvement runs.
//!
//! Any autonomous patch touching UI surfaces (`web/`, `desktop/`, `genui` / `generative_ui`)
//! MUST provide [`UiVisualAuditEvidence`] covering the full 3-viewport (`1440x900`, `1024x768`,
//! `390x844`) × 2-theme (`dark`, `light`) matrix, non-empty real screenshots, passing
//! interactive checks, zero P0/P1 defects, an approved non-retired reviewer model (e.g.
//! `gemini-4-hydrogen` / `claude-opus-5-5`), and `iteration_round` within `1..=3` (circuit
//! breaker stops the loop after 3 rounds).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Mandatory viewport coverage for UI visual audits.
pub const REQUIRED_UI_VIEWPORTS: [&str; 3] = ["1440x900", "1024x768", "390x844"];

/// Mandatory theme coverage for UI visual audits.
pub const REQUIRED_UI_THEMES: [&str; 2] = ["dark", "light"];

/// Maximum allowed self-iteration rounds before tripping the UI visual circuit breaker.
pub const MAX_UI_VISUAL_AUDIT_ROUNDS: u8 = 3;

/// Retired low-cost model identifiers explicitly forbidden as visual reviewers.
const RETIRED_REVIEWER_MODEL_PATTERNS: [&str; 3] = [
    "deepseek-v4.1-flash",
    "deepseek_v4.1_flash",
    "deepseek-v4-flash",
];

/// Structured evidence of a multi-viewport × dual-theme real screenshot & interactive UI audit.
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
    /// Captured real PNG screenshot paths or artifact references (must be non-empty).
    #[serde(default)]
    pub screenshot_paths: Vec<String>,
    /// Whether interactive user-flow checks succeeded on the live rendered UI.
    pub interactive_checks_passed: bool,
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

/// Renders the visual audit evidence summary appended to the PR evidence card.
pub fn format_ui_visual_audit_section(ev: &UiVisualAuditEvidence) -> String {
    let screenshots = ev
        .screenshot_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .count();
    format!(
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
    )
}

fn normalize_viewport(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace('×', "x")
        .replace(' ', "")
}
