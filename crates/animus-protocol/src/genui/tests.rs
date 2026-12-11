#[cfg(test)]
mod cases {
    use super::super::*;

    fn sample_html_widget(html: &str, max_height_px: Option<u32>, summary: &str) -> Tier2Widget {
        Tier2Widget::HtmlWidget {
            title: "Metric Chart".to_string(),
            html: html.to_string(),
            max_height_px,
            summary: summary.to_string(),
        }
    }

    fn sample_ui_template(uri: &str, max_height_px: Option<u32>) -> Tier2Widget {
        Tier2Widget::UiTemplate {
            template_uri: uri.to_string(),
            title: "Summary Card".to_string(),
            structured_content: serde_json::json!({ "ok": true }),
            max_height_px,
        }
    }

    #[test]
    fn card_schema_roundtrips_all_seven_blocks() {
        let card = CardSchema {
            schema_version: "1.0".to_string(),
            title: Some("Release Readiness".to_string()),
            subtitle: Some("Phase 0 Bootstrap".to_string()),
            blocks: vec![
                CardBlock::Summary {
                    headline: "Workspace Green".to_string(),
                    body: "All checks passed with zero leakage.".to_string(),
                    severity: Some(Severity::Success),
                    badges: vec!["dev".to_string(), "rust".to_string()],
                },
                CardBlock::KpiRow {
                    items: vec![KpiItem {
                        label: "Tests".to_string(),
                        value: "18/18".to_string(),
                        delta: Some("+18".to_string()),
                        tone: KpiTone::Positive,
                    }],
                },
                CardBlock::CompareTable {
                    columns: vec!["Channel".to_string(), "Port".to_string()],
                    rows: vec![
                        vec!["dev".to_string(), "17421".to_string()],
                        vec!["stable".to_string(), "17420".to_string()],
                    ],
                    highlight_column: Some(1),
                    caption: Some("Port isolation".to_string()),
                },
                CardBlock::DiffApproval {
                    proposal_id: "prop-001".to_string(),
                    title: "Add Stop Hook check".to_string(),
                    summary: "Enforce GenUI emission on final turns".to_string(),
                    lane: ApprovalLane::Guarded,
                    files: vec![DiffFileSummary {
                        path: "crates/animus-hook/src/main.rs".to_string(),
                        additions: 42,
                        deletions: 3,
                        preview: None,
                    }],
                    approve_action_id: "approve:prop-001".to_string(),
                    reject_action_id: "reject:prop-001".to_string(),
                },
                CardBlock::DagStatus {
                    dag_id: "dag-001".to_string(),
                    nodes: vec![DagNodeView {
                        node_id: "n1".to_string(),
                        label: "clippy-gate".to_string(),
                        kind: DagNodeKind::Code,
                        state: DagNodeState::Succeeded,
                        rework_round: 0,
                    }],
                    active_rework_rounds: 0,
                },
                CardBlock::CodeBlock {
                    language: Some("rust".to_string()),
                    filename: Some("lib.rs".to_string()),
                    code: "pub fn ok() -> bool { true }".to_string(),
                    max_lines: Some(20),
                },
                CardBlock::ActionBar {
                    actions: vec![ActionButton {
                        id: "run-tests".to_string(),
                        label: "Re-run Suite".to_string(),
                        style: ActionStyle::Primary,
                        payload: Some(serde_json::json!({"scope": "workspace"})),
                        confirm: false,
                    }],
                },
            ],
        };

        let json = serde_json::to_string(&card).expect("serialize card");
        let parsed: CardSchema = serde_json::from_str(&json).expect("deserialize card");
        assert_eq!(card, parsed);
        assert_eq!(parsed.blocks.len(), 7);
    }

    #[test]
    fn tier2_widget_validation_and_artifact_ref_never_store_html() {
        let valid_tpl = sample_ui_template("ui://animus/dag-view", Some(420));
        assert!(valid_tpl.validate(450).is_ok());

        let bad_tpl = sample_ui_template("https://example.com/widget", None);
        assert!(bad_tpl.validate(450).is_err());

        let unsafe_html =
            sample_html_widget("<div style='height:100vh'>oops</div>", Some(300), "Bad");
        assert!(unsafe_html.validate(450).is_err());

        let safe_html = sample_html_widget(
            "<svg viewBox='0 0 100 40'><path d='M0 20 L100 10'/></svg>",
            Some(240),
            "Latency sparkline",
        );
        assert!(safe_html.validate(450).is_ok());

        let artifact = UiArtifactRef {
            ui_artifact_id: "ui-art-001".to_string(),
            summary: "Latency sparkline".to_string(),
            kind: Some(UiArtifactKind::HtmlWidget),
            content_sha256: Some("abc123".to_string()),
        };
        let serialized = serde_json::to_string(&artifact).unwrap();
        assert!(!serialized.contains("<svg"));
        assert!(serialized.contains("ui_artifact_id"));
        assert!(serialized.contains("summary"));
        assert_eq!(TIER2_IFRAME_SANDBOX, "allow-scripts");
        assert!(TIER2_SRCDOC_CSP.contains("connect-src 'none'"));
    }

    #[test]
    fn tier2_html_exact_size_boundary_and_mixed_case_patterns() {
        let exact = "a".repeat(MAX_TIER2_HTML_BYTES);
        assert!(validate_tier2_html(&exact).is_ok());

        let over = "a".repeat(MAX_TIER2_HTML_BYTES + 1);
        assert!(matches!(
            validate_tier2_html(&over),
            Err(ProtocolError::UnsafeGenUiPayload(_))
        ));

        for html in [
            "<div style='height:100VH'>x</div>",
            "<div class='H-ScReEn'>x</div>",
            "<iframe sandbox='AlLoW-SaMe-OrIgIn'></iframe>",
            "<img src='HTTP://example.com/a.png'>",
            "<script src='HtTpS://example.com/a.js'></script>",
        ] {
            assert!(matches!(
                validate_tier2_html(html),
                Err(ProtocolError::UnsafeGenUiPayload(_))
            ));
        }

        for (token, _) in TIER2_FORBIDDEN_PATTERNS {
            assert!(
                token.contains("100") || token.contains('-') || token.contains("://"),
                "forbidden token '{token}' must be covered by fast pre-filter"
            );
            assert!(validate_tier2_html(token).is_err());
        }

        for benign in [
            "<div style='height:100px'>ok</div>",
            "<div class='foo-bar'>ok</div>",
            "<a data-ref='ui://local'>ok</a>",
        ] {
            assert!(validate_tier2_html(benign).is_ok());
        }
    }

    #[test]
    fn tier2_widget_height_overflow_empty_summary_and_uri_bounds() {
        let max_inline = 400u32;
        for w in [
            sample_ui_template("ui://card/a", Some(0)),
            sample_html_widget("<div>ok</div>", Some(0), "ok"),
            sample_ui_template("ui://card/a", Some(max_inline * 4 + 1)),
            sample_html_widget("<div>ok</div>", Some(max_inline * 4 + 1), "ok"),
            sample_ui_template("ui://card/a", Some(1)),
        ] {
            if matches!(
                w,
                Tier2Widget::UiTemplate {
                    max_height_px: Some(1),
                    ..
                }
            ) {
                assert!(w.validate(0).is_err());
            } else {
                assert!(w.validate(max_inline).is_err());
            }
        }

        assert!(sample_ui_template("ui://card/a", Some(max_inline * 4))
            .validate(max_inline)
            .is_ok());
        assert!(sample_html_widget("<div>ok</div>", Some(u32::MAX), "ok")
            .validate(u32::MAX)
            .is_ok());
        assert!(sample_ui_template("ui://card/a", Some(u32::MAX))
            .validate(u32::MAX / 4 + 1)
            .is_ok());

        for bad_summary in ["", "   \t\n"] {
            assert!(sample_html_widget("<div>ok</div>", Some(100), bad_summary)
                .validate(400)
                .is_err());
        }
        for bad_uri in ["", "http://x", "UI://card"] {
            assert!(sample_ui_template(bad_uri, None).validate(400).is_err());
        }

        let mode: GenUiMode = serde_json::from_str("\"strict_genui\"").unwrap();
        assert_eq!(mode, GenUiMode::StrictGenUi);
        let default_card: CardSchema = serde_json::from_str("{\"blocks\":[]}").unwrap();
        assert_eq!(default_card.schema_version, "1.0");
        let payload = RenderUiPayload::CardSchema { card: default_card };
        let roundtrip: RenderUiPayload =
            serde_json::from_str(&serde_json::to_string(&payload).unwrap()).unwrap();
        assert_eq!(roundtrip, payload);
    }
}
