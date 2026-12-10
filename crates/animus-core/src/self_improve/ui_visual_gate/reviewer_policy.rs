use super::UiVisualAuditEvidence;

const KNOWN_REVIEWER_PROVIDER_PREFIXES: [&str; 7] = [
    "antigravity/",
    "agy-tui/",
    "agy-cli/",
    "agy/",
    "magpie/",
    "google/",
    "anthropic/",
];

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

pub(super) fn validate_reviewer_model_and_tier(ev: &UiVisualAuditEvidence) -> Result<(), String> {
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

pub(super) fn find_forbidden_low_tier_pattern(model_norm: &str) -> Option<&'static str> {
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

pub(super) fn strip_provider_prefixes(mut slug: &str) -> &str {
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

pub(super) fn split_model_and_reasoning_suffix(slug: &str) -> (&str, Option<&str>) {
    for (suffix, level) in REASONING_LEVEL_SUFFIXES {
        if let Some(base) = slug.strip_suffix(suffix) {
            if !base.is_empty() {
                return (base, Some(level));
            }
        }
    }
    (slug, None)
}

pub(super) fn resolve_display_reasoning_level(ev: &UiVisualAuditEvidence) -> String {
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
