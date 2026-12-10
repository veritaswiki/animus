#[cfg(test)]
mod tests {
    use super::super::*;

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

        for (model, level) in [
            ("claude-opus-5-5", Some("medium")),
            ("agy-tui/claude-opus-5-5-medium", None),
            ("magpie/claude-opus-5-5-medium", Some("medium")),
            ("antigravity/claude-opus-5-5", Some("MEDIUM")),
        ] {
            let mut ev = sample_v2_evidence();
            ev.reviewer_model = model.to_string();
            ev.reviewer_reasoning_level = level.map(str::to_string);
            assert!(validate_ui_visual_audit(Some(&ev)).is_ok());
            assert!(validate_ui_visual_audit_v2(Some(&ev)).is_ok());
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

            assert!(validate_ui_visual_audit(Some(&ev)).is_ok());
            assert!(validate_ui_visual_audit_v2(Some(&ev)).is_ok());

            let rendered = format_ui_visual_audit_section(&ev);
            assert!(rendered.contains(&format!("**Reviewer Model**: `{model}`")));
            assert!(rendered.contains(&format!(
                "**Reviewer Reasoning Level**: `{expected_rendered_level}`"
            )));
        }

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

    #[test]
    fn touches_ui_surface_handles_windows_case_prefixes_and_non_ui_lookalikes() {
        assert!(touches_ui_surface(&["web\\app\\index.html".to_string()]));
        assert!(touches_ui_surface(&["./web/foo".to_string()]));
        assert!(touches_ui_surface(&["WEB/App.tsx".to_string()]));
        assert!(touches_ui_surface(&[
            "src/generative_ui/card.rs".to_string()
        ]));
        assert!(!touches_ui_surface(&[]));
        assert!(!touches_ui_surface(&[
            String::new(),
            "   ".to_string(),
            "\t\n".to_string(),
        ]));
        assert!(!touches_ui_surface(&[
            "webapp/index.html".to_string(),
            "crates/backend/webapp/router.rs".to_string(),
        ]));
    }

    #[test]
    fn extract_diff_changed_paths_handles_dev_null_dedup_malformed_and_empty() {
        assert!(extract_diff_changed_paths("").is_empty());

        let diff = concat!(
            "diff --git a/web/app/deleted.tsx b/web/app/deleted.tsx\n",
            "--- a/web/app/deleted.tsx\n",
            "+++ /dev/null\n",
            "diff --git a/web/app/main.tsx b/web/app/main.tsx\n",
            "--- a/web/app/main.tsx\n",
            "+++ b/web/app/main.tsx\n",
            "diff --git a/web/app/main.tsx b/web/app/main.tsx\n",
            "+++ b/web/app/main.tsx\n",
            "diff --git\n",
            "+++ b/\n",
            "not a diff header\n",
        );

        let paths = extract_diff_changed_paths(diff);
        assert!(!paths.iter().any(|p| p == "/dev/null"));
        assert_eq!(
            paths
                .iter()
                .filter(|p| p.as_str() == "web/app/main.tsx")
                .count(),
            1
        );
        assert!(!paths.iter().any(|p| p.trim().is_empty()));
    }

    #[test]
    fn reviewer_policy_handles_nested_prefixes_and_mini_hy_token_boundaries() {
        assert_eq!(
            reviewer_policy::strip_provider_prefixes("antigravity/magpie/gemini-4-neon-xhigh"),
            "gemini-4-neon-xhigh"
        );
        let mut nested = sample_v2_evidence();
        nested.reviewer_model = "antigravity/magpie/gemini-4-neon-xhigh".to_string();
        nested.reviewer_reasoning_level = None;
        assert!(validate_ui_visual_audit_v2(Some(&nested)).is_ok());

        assert_eq!(
            reviewer_policy::find_forbidden_low_tier_pattern("gemini-4-neon"),
            None
        );
        assert_eq!(
            reviewer_policy::find_forbidden_low_tier_pattern("foo-mini"),
            Some("mini")
        );
        assert_eq!(
            reviewer_policy::find_forbidden_low_tier_pattern("mymini"),
            Some("mini")
        );
        assert_eq!(
            reviewer_policy::find_forbidden_low_tier_pattern("antigravity/hy"),
            Some("hy")
        );
        assert_eq!(
            reviewer_policy::find_forbidden_low_tier_pattern("antigravity/hybrid-model"),
            None
        );
    }

    #[test]
    fn validate_ui_visual_audit_handles_unicode_viewports_screenshots_themes_p0_and_rounds() {
        let mut ev = sample_v2_evidence();
        ev.viewports = vec![
            " 1440 × 900 ".to_string(),
            "1024X768".to_string(),
            "390x844".to_string(),
        ];
        assert!(validate_ui_visual_audit_v2(Some(&ev)).is_ok());

        let mut blank_shots = sample_v2_evidence();
        blank_shots.screenshot_paths = vec!["   ".to_string(), "\t".to_string()];
        assert!(validate_ui_visual_audit(Some(&blank_shots)).is_err());

        let mut missing_theme = sample_v2_evidence();
        missing_theme.themes = vec!["dark".to_string()];
        assert!(validate_ui_visual_audit(Some(&missing_theme)).is_err());

        let mut p0_present = sample_v2_evidence();
        p0_present.p0_count = 1;
        assert!(validate_ui_visual_audit(Some(&p0_present)).is_err());

        let mut round_max = sample_v2_evidence();
        round_max.iteration_round = MAX_UI_VISUAL_AUDIT_ROUNDS;
        assert!(validate_ui_visual_audit(Some(&round_max)).is_ok());

        let mut round_over = sample_v2_evidence();
        round_over.iteration_round = MAX_UI_VISUAL_AUDIT_ROUNDS + 1;
        assert!(validate_ui_visual_audit(Some(&round_over)).is_err());

        assert!(validate_ui_visual_audit(None).is_err());
        assert!(validate_ui_visual_audit_v2(None).is_err());
    }

    #[test]
    fn format_ui_visual_audit_section_handles_failed_checks_empty_locales_and_mixed_v2_flags() {
        let mut ev_a = sample_v2_evidence();
        ev_a.interactive_checks_passed = false;
        ev_a.locales = Vec::new();
        ev_a.break_ui_checked = true;
        ev_a.bundle_budget_passed = false;

        let rendered_a = format_ui_visual_audit_section(&ev_a);
        assert!(rendered_a.contains("**Interactive Checks**: `FAIL`"));
        assert!(!rendered_a.contains("**Locales**"));
        assert!(
            rendered_a.contains("**Break-UI Stress Check**: `PASS` | **Bundle Budget**: `FAIL`")
        );

        let mut ev_b = sample_v2_evidence();
        ev_b.break_ui_checked = false;
        ev_b.bundle_budget_passed = false;
        let rendered_b = format_ui_visual_audit_section(&ev_b);
        assert!(!rendered_b.contains("Break-UI Stress Check"));
    }
}
