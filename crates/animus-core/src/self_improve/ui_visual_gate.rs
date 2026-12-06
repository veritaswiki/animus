//! Permanent fail-closed UI/UX visual & quality audit gate for autonomous self-improvement runs.
//!
//! Any autonomous patch touching UI surfaces (`web/`, `crates/animus-ui-gpui/`, `genui` / `generative_ui`)
//! MUST provide [`UiVisualAuditEvidence`] covering:
//! - Full 3-viewport (`1440x900`, `1024x768`, `390x844`) × 2-theme (`dark`, `light`) matrix
//! - In v2 flagship audits ([`validate_ui_visual_audit_v2`]): bilingual locale coverage
//!   (`"zh-CN"`, `"en"`), `break_ui_checked == true`, and `bundle_budget_passed == true`
//! - Non-empty real screenshots, passing interactive checks, zero P0/P1 defects, an approved
//!   top-tier reviewer model at its compliant maximum reasoning tier (`gemini-4-neon` at `xhigh`,
//!   `gemini-4-carbon` at `high`, or `claude-opus-5-5` strictly at `medium` — never `high`),
//!   explicit rejection of `gemini-4-hydrogen` and all low-tier/fast/retired models, and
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

/// Approved top-tier aesthetic reviewer models paired with their sole compliant reasoning tier.
///
/// Global routing guardrail: `claude-opus-5-5` is strictly capped at `medium` (`high` is forbidden).
pub const APPROVED_TOP_TIER_REVIEWER_MODELS: [(&str, &str); 3] = [
    ("gemini-4-neon", "xhigh"),
    ("gemini-4-carbon", "high"),
    ("claude-opus-5-5", "medium"),
];

/// Known provider/router prefixes normalized away before evaluating the top-tier whitelist.
const KNOWN_REVIEWER_PROVIDER_PREFIXES: [&str; 7] = [
    "antigravity/",
    "agy-tui/",
    "agy-cli/",
    "agy/",
    "magpie/",
    "google/",
    "anthropic/",
];

/// Low-tier, fast, or retired model substrings explicitly forbidden as UI aesthetic reviewers.
///
/// Note: `"mini"` and `"hy"` are checked at token boundaries in [`find_forbidden_low_tier_pattern`]
/// so valid `"gemini"` identifiers are never falsely matched by `"mini"`.
const FORBIDDEN_REVIEWER_SUBSTRING_PATTERNS: [&str; 10] = [
    "gemini-4-hydrogen",
    "gemini_4_hydrogen",
    "hydrogen",
    "hy4",
    "deepseek-v4.1-flash",
    "deepseek_v4.1_flash",
    "deepseek-v4-flash",
    "flash",
    "lite",
    "haiku",
];

/// Canonical reasoning-level suffixes recognized on `reviewer_model` (ordered longest-first).
const REASONING_LEVEL_SUFFIXES: [(&str, &str); 14] = [
    ("-xhigh", "xhigh"),
    ("_xhigh", "xhigh"),
    ("-high", "high"),
    ("_high", "high"),
    ("-medium", "medium"),
    ("_medium", "medium"),
    ("-low", "low"),
    ("_low", "low"),
    ("-minimal", "minimal"),
    ("_minimal", "minimal"),
    ("-none", "none"),
    ("_none", "none"),
    ("-max", "max"),
    ("_max", "max"),
];

/// Structured evidence of a multi-viewport × dual-theme × bilingual real screenshot,
/// interactive flow, `break-ui` stress check, and bundle-budget UI audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiVisualAuditEvidence {
    /// Independent top-tier visual reviewer model (e.g. `"gemini-4-neon"`,
    /// `"gemini-4-neon-xhigh"`, `"gemini-4-carbon-high"`, or `"agy-tui/claude-opus-5-5-medium"`).
    pub reviewer_model: String,
    /// Optional explicit reasoning effort tier (`"xhigh"` for `gemini-4-neon`, `"high"` for
    /// `gemini-4-carbon`, or `"medium"` for `claude-opus-5-5`). Optional when encoded as a
    /// canonical suffix on `reviewer_model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_reasoning_level: Option<String>,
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

/// Returns `true` if any touched path hits a UI/UX surface (`web/`, `crates/animus-ui-gpui/`, or `genui`).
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
            || norm.starts_with("crates/animus-ui-gpui/")
            || norm.contains("/animus-ui-gpui/")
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
/// Enforces the permanent top-tier aesthetic reviewer model policy (`gemini-4-neon` at `xhigh`,
/// `gemini-4-carbon` at `high`, or `claude-opus-5-5` strictly at `medium`) and rejects
/// `gemini-4-hydrogen` plus all fast/low-tier/retired models (`flash`, `lite`, `mini`, `haiku`,
/// `deepseek-v4.1-flash`, and unknown models).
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

    validate_reviewer_model_and_tier(ev)?;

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

fn validate_reviewer_model_and_tier(ev: &UiVisualAuditEvidence) -> Result<(), String> {
    let raw_model = ev.reviewer_model.trim();
    let model_norm = raw_model.to_ascii_lowercase();
    if model_norm.is_empty() {
        return Err(
            "UI visual audit reviewer_model cannot be empty; top-tier model required: gemini-4-neon (xhigh), gemini-4-carbon (high), or claude-opus-5-5 (medium)"
                .to_string(),
        );
    }

    if let Some(matched) = find_forbidden_low_tier_pattern(&model_norm) {
        return Err(format!(
            "forbidden low-tier/fast/retired UI visual reviewer model '{raw_model}' (matched '{matched}'): UI/UX visual & aesthetic review prohibits gemini-4-hydrogen and all fast/low-tier models (flash/lite/mini/haiku/deepseek-v4.1-flash); use top-tier gemini-4-neon (xhigh), gemini-4-carbon (high), or claude-opus-5-5 (medium)"
        ));
    }

    let stripped = strip_provider_prefixes(&model_norm);
    let (base_model, suffix_level) = split_model_and_reasoning_suffix(stripped);

    let (canonical_model, required_level, is_opus_5_5) = match base_model {
        "gemini-4-neon" | "gemini_4_neon" => ("gemini-4-neon", "xhigh", false),
        "gemini-4-carbon" | "gemini_4_carbon" => ("gemini-4-carbon", "high", false),
        "claude-opus-5-5" | "claude_opus_5_5" | "claude-opus-5.5" => {
            ("claude-opus-5-5", "medium", true)
        }
        _ => {
            return Err(format!(
                "unapproved UI visual reviewer model '{raw_model}' (fail-closed whitelist): only top-tier models are permitted: gemini-4-neon (xhigh), gemini-4-carbon (high), or claude-opus-5-5 (medium)"
            ));
        }
    };

    let field_level = ev
        .reviewer_reasoning_level
        .as_deref()
        .map(|lvl| lvl.trim().to_ascii_lowercase())
        .filter(|lvl| !lvl.is_empty());

    // Enforce global routing guardrail first: claude-opus-5-5 strictly forbids `high`/`xhigh`.
    if is_opus_5_5
        && (matches!(suffix_level, Some("high" | "xhigh" | "max"))
            || matches!(field_level.as_deref(), Some("high" | "xhigh" | "max")))
    {
        return Err(format!(
            "UI visual audit reviewer '{raw_model}' with high/xhigh reasoning is FORBIDDEN by global guardrail: claude-opus-5-5 strictly allows 'medium' only (high is prohibited)"
        ));
    }

    if let (Some(suf), Some(fld)) = (suffix_level, field_level.as_deref()) {
        if suf != fld {
            return Err(format!(
                "UI visual audit reasoning level mismatch for '{raw_model}': model suffix '{suf}' conflicts with reviewer_reasoning_level '{fld}'"
            ));
        }
    }

    let effective_level = field_level.as_deref().or(suffix_level);
    match effective_level {
        Some(lvl) if lvl == required_level => Ok(()),
        Some(other) => Err(format!(
            "UI visual audit reviewer '{raw_model}' ({canonical_model}) uses disallowed reasoning level '{other}'; required tier is '{required_level}'"
        )),
        None => Err(format!(
            "UI visual audit reviewer '{raw_model}' ({canonical_model}) is missing required reasoning level '{required_level}'; pass '-{required_level}' suffix or set reviewer_reasoning_level=\"{required_level}\""
        )),
    }
}

fn find_forbidden_low_tier_pattern(model_norm: &str) -> Option<&'static str> {
    for pattern in FORBIDDEN_REVIEWER_SUBSTRING_PATTERNS {
        if model_norm.contains(pattern) {
            return Some(pattern);
        }
    }
    for token in model_norm.split(['/', ':', '-', '_', '.', ' ']) {
        if token == "mini" || (token.ends_with("mini") && token != "gemini") {
            return Some("mini");
        }
        if token == "hy" {
            return Some("hy");
        }
    }
    None
}

fn strip_provider_prefixes(mut slug: &str) -> &str {
    loop {
        let mut stripped = false;
        for prefix in KNOWN_REVIEWER_PROVIDER_PREFIXES {
            if let Some(rest) = slug.strip_prefix(prefix) {
                slug = rest;
                stripped = true;
                break;
            }
        }
        if !stripped {
            return slug;
        }
    }
}

fn split_model_and_reasoning_suffix(slug: &str) -> (&str, Option<&str>) {
    for (suffix, level) in REASONING_LEVEL_SUFFIXES {
        if let Some(base) = slug.strip_suffix(suffix) {
            if !base.is_empty() {
                return (base, Some(level));
            }
        }
    }
    (slug, None)
}

fn resolve_display_reasoning_level(ev: &UiVisualAuditEvidence) -> String {
    if let Some(level) = ev
        .reviewer_reasoning_level
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        return level;
    }
    let model_norm = ev.reviewer_model.trim().to_ascii_lowercase();
    let stripped = strip_provider_prefixes(&model_norm);
    let (_, suffix_level) = split_model_and_reasoning_suffix(stripped);
    suffix_level.unwrap_or("unspecified").to_string()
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
            reviewer_model: "gemini-4-neon".to_string(),
            reviewer_reasoning_level: Some("xhigh".to_string()),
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
    fn legacy_v1_json_deserializes_with_defaults_and_enforces_top_tier_gate() {
        let legacy_top_tier_json = r#"{
            "reviewerModel": "gemini-4-neon-xhigh",
            "viewports": ["1440x900", "1024x768", "390x844"],
            "themes": ["dark", "light"],
            "screenshotPaths": ["artifacts/1440x900-dark.png"],
            "interactiveChecksPassed": true,
            "p0Count": 0,
            "p1Count": 0,
            "p2Count": 0,
            "iterationRound": 1
        }"#;
        let ev: UiVisualAuditEvidence = serde_json::from_str(legacy_top_tier_json).unwrap();
        assert!(ev.reviewer_reasoning_level.is_none());
        assert!(ev.locales.is_empty());
        assert!(!ev.break_ui_checked);
        assert!(!ev.bundle_budget_passed);
        assert!(validate_ui_visual_audit(Some(&ev)).is_ok());

        let v2_err = validate_ui_visual_audit_v2(Some(&ev)).unwrap_err();
        assert!(v2_err.contains("zh-CN"));
        assert!(v2_err.contains("en"));

        // Legacy JSON citing gemini-4-hydrogen MUST now fail closed in both v1 and v2.
        let legacy_hydrogen_json =
            legacy_top_tier_json.replace("gemini-4-neon-xhigh", "gemini-4-hydrogen");
        let hy_ev: UiVisualAuditEvidence = serde_json::from_str(&legacy_hydrogen_json).unwrap();
        let hy_err = validate_ui_visual_audit(Some(&hy_ev)).unwrap_err();
        assert!(hy_err.contains("gemini-4-hydrogen"));
        assert!(validate_ui_visual_audit_v2(Some(&hy_ev)).is_err());
    }

    #[test]
    fn rejects_gemini_4_hydrogen_and_all_low_tier_fast_or_unknown_models_fail_closed() {
        let forbidden_cases = [
            ("gemini-4-hydrogen", None, "gemini-4-hydrogen"),
            ("gemini-4-hydrogen-medium", None, "gemini-4-hydrogen"),
            (
                "antigravity/gemini-4-hydrogen-xhigh",
                Some("xhigh"),
                "gemini-4-hydrogen",
            ),
            ("Hydrogen", Some("xhigh"), "hydrogen"),
            ("hy4", Some("high"), "hy4"),
            ("magpie/HY4-medium", None, "hy4"),
            ("antigravity/hy", Some("high"), "hy"),
            ("deepseek-v4.1-flash", Some("high"), "deepseek-v4.1-flash"),
            ("deepseek_v4.1_flash", None, "deepseek_v4.1_flash"),
            ("deepseek-v4-flash", None, "deepseek-v4-flash"),
            ("gemini-2.5-flash", Some("high"), "flash"),
            ("flash", Some("xhigh"), "flash"),
            ("gemini-2.5-flash-lite", Some("high"), "flash"),
            ("gemini-2.0-lite", Some("high"), "lite"),
            ("lite", Some("high"), "lite"),
            ("gpt-4o-mini", Some("high"), "mini"),
            ("o4-mini-high", None, "mini"),
            ("mini", Some("xhigh"), "mini"),
            ("claude-3-5-haiku", Some("medium"), "haiku"),
            ("haiku", Some("medium"), "haiku"),
            ("gpt-4o", Some("high"), "unapproved"),
            ("claude-sonnet-4-5-medium", None, "unapproved"),
            ("acme/mystery-model-xhigh", Some("xhigh"), "unapproved"),
        ];

        for (model, level, expected_hint) in forbidden_cases {
            let mut ev = sample_v2_evidence();
            ev.reviewer_model = model.to_string();
            ev.reviewer_reasoning_level = level.map(str::to_string);

            let Err(v1_err) = validate_ui_visual_audit(Some(&ev)) else {
                panic!("v1 must reject forbidden model '{model}'");
            };
            assert!(
                v1_err.to_ascii_lowercase().contains(expected_hint),
                "v1 error for '{model}' should mention '{expected_hint}', got: {v1_err}"
            );

            let Err(v2_err) = validate_ui_visual_audit_v2(Some(&ev)) else {
                panic!("v2 must reject forbidden model '{model}'");
            };
            assert!(
                v2_err.to_ascii_lowercase().contains(expected_hint),
                "v2 error for '{model}' should mention '{expected_hint}', got: {v2_err}"
            );
        }
    }

    #[test]
    fn rejects_sub_max_reasoning_tiers_for_neon_and_carbon_and_conflicting_levels() {
        let bad_tier_cases = [
            ("gemini-4-neon", None, "xhigh"),
            ("gemini-4-neon", Some("low"), "xhigh"),
            ("gemini-4-neon", Some("medium"), "xhigh"),
            ("gemini-4-neon", Some("high"), "xhigh"),
            ("gemini-4-neon-low", None, "xhigh"),
            ("gemini-4-neon-medium", None, "xhigh"),
            ("gemini-4-neon-high", None, "xhigh"),
            ("gemini-4-neon-xhigh", Some("medium"), "conflicts"),
            ("gemini-4-carbon", None, "high"),
            ("gemini-4-carbon", Some("low"), "high"),
            ("gemini-4-carbon", Some("medium"), "high"),
            ("gemini-4-carbon", Some("xhigh"), "high"),
            ("gemini-4-carbon-low", None, "high"),
            ("gemini-4-carbon-medium", None, "high"),
            ("gemini-4-carbon-high", Some("low"), "conflicts"),
        ];

        for (model, level, expected_hint) in bad_tier_cases {
            let mut ev = sample_v2_evidence();
            ev.reviewer_model = model.to_string();
            ev.reviewer_reasoning_level = level.map(str::to_string);

            let Err(v1_err) = validate_ui_visual_audit(Some(&ev)) else {
                panic!("v1 must reject '{model}' with level {level:?}");
            };
            assert!(
                v1_err.contains(expected_hint),
                "v1 error for '{model}' ({level:?}) should mention '{expected_hint}', got: {v1_err}"
            );
            assert!(validate_ui_visual_audit_v2(Some(&ev)).is_err());
        }
    }

    #[test]
    fn claude_opus_5_5_forbids_high_and_allows_medium_only() {
        let forbidden_opus_cases = [
            ("claude-opus-5-5", Some("high"), "FORBIDDEN"),
            ("claude-opus-5-5-high", None, "FORBIDDEN"),
            ("agy-tui/claude-opus-5-5-high", None, "FORBIDDEN"),
            ("magpie/claude-opus-5-5-high", Some("medium"), "FORBIDDEN"),
            ("claude-opus-5-5-medium", Some("high"), "FORBIDDEN"),
            ("claude-opus-5-5", Some("xhigh"), "FORBIDDEN"),
            ("claude-opus-5-5-xhigh", None, "FORBIDDEN"),
            ("claude-opus-5-5", Some("low"), "medium"),
            ("claude-opus-5-5-low", None, "medium"),
            ("claude-opus-5-5", None, "medium"),
        ];

        for (model, level, expected_hint) in forbidden_opus_cases {
            let mut ev = sample_v2_evidence();
            ev.reviewer_model = model.to_string();
            ev.reviewer_reasoning_level = level.map(str::to_string);

            let Err(v1_err) = validate_ui_visual_audit(Some(&ev)) else {
                panic!("v1 must reject claude-opus-5-5 case '{model}' ({level:?})");
            };
            assert!(
                v1_err.contains(expected_hint),
                "expected '{expected_hint}' in error for '{model}' ({level:?}), got: {v1_err}"
            );
            assert!(validate_ui_visual_audit_v2(Some(&ev)).is_err());
        }

        // Compliant claude-opus-5-5 @ medium passes both v1 and v2.
        for (model, level) in [
            ("claude-opus-5-5", Some("medium")),
            ("agy-tui/claude-opus-5-5-medium", None),
            ("magpie/claude-opus-5-5-medium", Some("medium")),
            ("antigravity/claude-opus-5-5", Some("MEDIUM")),
        ] {
            let mut ev = sample_v2_evidence();
            ev.reviewer_model = model.to_string();
            ev.reviewer_reasoning_level = level.map(str::to_string);
            assert!(
                validate_ui_visual_audit(Some(&ev)).is_ok(),
                "v1 must accept '{model}' ({level:?})"
            );
            assert!(
                validate_ui_visual_audit_v2(Some(&ev)).is_ok(),
                "v2 must accept '{model}' ({level:?})"
            );
            let card = format_ui_visual_audit_section(&ev);
            assert!(card.contains(model));
            assert!(card.contains("**Reviewer Reasoning Level**: `medium`"));
        }
    }

    #[test]
    fn approves_top_tier_neon_xhigh_carbon_high_and_opus_medium_and_renders_evidence_card() {
        let valid_cases = [
            ("gemini-4-neon", Some("xhigh"), "xhigh"),
            ("gemini-4-neon-xhigh", None, "xhigh"),
            ("antigravity/gemini-4-neon-xhigh", Some("xhigh"), "xhigh"),
            ("magpie/gemini-4-neon", Some("XHIGH"), "xhigh"),
            ("gemini-4-carbon", Some("high"), "high"),
            ("gemini-4-carbon-high", None, "high"),
            ("antigravity/gemini-4-carbon-high", Some("high"), "high"),
            ("claude-opus-5-5", Some("medium"), "medium"),
            ("agy-tui/claude-opus-5-5-medium", None, "medium"),
        ];

        for (model, level, expected_rendered_level) in valid_cases {
            let mut ev = sample_v2_evidence();
            ev.reviewer_model = model.to_string();
            ev.reviewer_reasoning_level = level.map(str::to_string);

            assert!(
                validate_ui_visual_audit(Some(&ev)).is_ok(),
                "v1 must approve '{model}' ({level:?})"
            );
            assert!(
                validate_ui_visual_audit_v2(Some(&ev)).is_ok(),
                "v2 must approve '{model}' ({level:?})"
            );

            let rendered = format_ui_visual_audit_section(&ev);
            assert!(rendered.contains(&format!("**Reviewer Model**: `{model}`")));
            assert!(rendered.contains(&format!(
                "**Reviewer Reasoning Level**: `{expected_rendered_level}`"
            )));
        }

        // Verify JSON camelCase round-trip with reviewerReasoningLevel.
        let ev = sample_v2_evidence();
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"reviewerReasoningLevel\":\"xhigh\""));
        let decoded: UiVisualAuditEvidence = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, ev);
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
        assert!(rendered.contains("Reviewer Model"));
        assert!(rendered.contains("gemini-4-neon"));
        assert!(rendered.contains("Reviewer Reasoning Level"));
        assert!(rendered.contains("`xhigh`"));
        assert!(rendered.contains("Locales"));
        assert!(rendered.contains("zh-CN, en"));
        assert!(rendered.contains("Break-UI Stress Check"));
        assert!(rendered.contains("Bundle Budget"));
    }
}
