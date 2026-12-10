use std::collections::BTreeSet;

use super::reviewer_policy::resolve_display_reasoning_level;
use super::{UiVisualAuditEvidence, MAX_UI_VISUAL_AUDIT_ROUNDS, REQUIRED_UI_LOCALES};

pub(super) fn validate_required_locales(locales: &[String]) -> Result<(), String> {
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

pub fn format_ui_visual_audit_section(ev: &UiVisualAuditEvidence) -> String {
    let screenshots = ev
        .screenshot_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .count();
    let reasoning_level = resolve_display_reasoning_level(ev);
    let mut out = format!(
        "\n### UI Visual Audit Gate (PASS)\n\
         - **Reviewer Model**: `{}`\n\
         - **Reviewer Reasoning Level**: `{reasoning_level}`\n\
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

pub(super) fn normalize_viewport(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace('×', "x")
        .replace(' ', "")
}

pub(super) fn normalize_locale(raw: &str) -> String {
    let compact = raw.trim().replace('_', "-").to_ascii_lowercase();
    match compact.as_str() {
        "zh-cn" => "zh-CN".to_string(),
        "en" | "en-us" => "en".to_string(),
        other => other.to_string(),
    }
}
