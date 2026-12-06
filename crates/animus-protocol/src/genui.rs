use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;
use crate::harness::{ApprovalLane, DagNodeKind, DagNodeState};

/// Enforcement mode for Always-On Generative UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GenUiMode {
    /// Default always-on mode: Tier 1/2 UI required; Stop hook enforces emission.
    #[default]
    #[serde(rename = "strict_genui")]
    StrictGenUi,
    /// Lightweight summary/action cards for rapid back-and-forth turns.
    Compact,
    /// Plain text mode for headless CLI / minimal distraction workflows.
    Plain,
}

/// Visual severity / tone for summary cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Trend / emphasis tone for KPI cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KpiTone {
    #[default]
    Neutral,
    Positive,
    Warning,
    Negative,
}

/// Action button presentation style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActionStyle {
    Primary,
    #[default]
    Secondary,
    Danger,
    Ghost,
}

/// Single KPI metric entry inside [`CardBlock::KpiRow`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpiItem {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<String>,
    #[serde(default)]
    pub tone: KpiTone,
}

/// File diff summary entry inside [`CardBlock::DiffApproval`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFileSummary {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// Compact DAG node status snapshot inside [`CardBlock::DagStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DagNodeView {
    pub node_id: String,
    pub label: String,
    pub kind: DagNodeKind,
    pub state: DagNodeState,
    #[serde(default)]
    pub rework_round: u8,
}

/// Interactive button descriptor inside [`CardBlock::ActionBar`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionButton {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub style: ActionStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
    #[serde(default)]
    pub confirm: bool,
}

/// Tier 1 declarative UI block primitives (rendered natively with zero arbitrary HTML/XSS).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CardBlock {
    Summary {
        headline: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        severity: Option<Severity>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        badges: Vec<String>,
    },
    KpiRow {
        items: Vec<KpiItem>,
    },
    CompareTable {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highlight_column: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
    },
    DiffApproval {
        proposal_id: String,
        title: String,
        summary: String,
        lane: ApprovalLane,
        #[serde(default)]
        files: Vec<DiffFileSummary>,
        approve_action_id: String,
        reject_action_id: String,
    },
    DagStatus {
        dag_id: String,
        nodes: Vec<DagNodeView>,
        #[serde(default)]
        active_rework_rounds: u8,
    },
    CodeBlock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_lines: Option<usize>,
    },
    ActionBar {
        actions: Vec<ActionButton>,
    },
}

/// Tier 1 declarative card tree (~80-85% of turns; ~80-200 output tokens).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardSchema {
    #[serde(default = "default_card_schema_version")]
    pub schema_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub blocks: Vec<CardBlock>,
}

/// Canonical alias for Tier 1 declarative Generative UI cards used across Mesh & Daemon DTOs.
pub type GenUiCard = CardSchema;

fn default_card_schema_version() -> String {
    "1.0".to_string()
}

/// Tier 2 rich interactive micro-app payload (~15-20% of turns).
///
/// Prefer [`Tier2Widget::UiTemplate`] (`ui://` pre-packaged MCP Apps templates) for frequent views;
/// use [`Tier2Widget::HtmlWidget`] only for one-off bespoke visualizations. Raw HTML is stored
/// out-of-band and NEVER persisted inside model trajectories.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tier2Widget {
    UiTemplate {
        /// Must use the `ui://` scheme (e.g. `ui://animus/dag-topology`).
        template_uri: String,
        title: String,
        structured_content: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height_px: Option<u32>,
    },
    HtmlWidget {
        title: String,
        /// Self-contained, offline HTML/CSS/SVG/JS (never persisted into trajectory history).
        html: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height_px: Option<u32>,
        /// Short summary stored in [`UiArtifactRef`] for trajectory context continuity.
        summary: String,
    },
}

impl Tier2Widget {
    /// Validates Tier 2 safety constraints before rendering in an untrusted view.
    pub fn validate(&self, max_inline_height_px: u32) -> Result<(), ProtocolError> {
        match self {
            Self::UiTemplate {
                template_uri,
                max_height_px,
                ..
            } => {
                if !template_uri.starts_with("ui://") {
                    return Err(ProtocolError::UnsafeGenUiPayload(format!(
                        "UiTemplate URI must start with 'ui://', got '{template_uri}'"
                    )));
                }
                if let Some(h) = max_height_px {
                    if *h == 0 || *h > max_inline_height_px * 4 {
                        return Err(ProtocolError::UnsafeGenUiPayload(format!(
                            "UiTemplate height {h}px is out of allowed bounds"
                        )));
                    }
                }
                Ok(())
            }
            Self::HtmlWidget {
                html,
                max_height_px,
                summary,
                ..
            } => {
                if summary.trim().is_empty() {
                    return Err(ProtocolError::UnsafeGenUiPayload(
                        "HtmlWidget must provide a non-empty summary for UiArtifactRef".to_string(),
                    ));
                }
                if let Some(h) = max_height_px {
                    if *h == 0 || *h > max_inline_height_px * 4 {
                        return Err(ProtocolError::UnsafeGenUiPayload(format!(
                            "HtmlWidget height {h}px is out of allowed bounds"
                        )));
                    }
                }
                validate_tier2_html(html)
            }
        }
    }
}

/// Unified input payload for the `animus_render_ui` Control Plane MCP tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RenderUiPayload {
    CardSchema { card: CardSchema },
    HtmlWidget { widget: Tier2Widget },
}

/// Discriminator for out-of-band UI artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiArtifactKind {
    CardSchema,
    UiTemplate,
    HtmlWidget,
}

/// Trajectory-safe UI artifact reference.
///
/// By architectural invariant, ONLY `{ui_artifact_id, summary}` (plus optional metadata)
/// is recorded in conversation history or model trajectories — raw HTML is NEVER stored here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiArtifactRef {
    pub ui_artifact_id: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<UiArtifactKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
}

/// Maximum permitted raw Tier 2 HTML payload size in bytes (256 KiB).
pub const MAX_TIER2_HTML_BYTES: usize = 256 * 1024;

/// Mandatory Tier 2 iframe sandbox attribute (`allow-scripts` only; `allow-same-origin` forbidden).
pub const TIER2_IFRAME_SANDBOX: &str = "allow-scripts";

/// Mandatory Content-Security-Policy injected inside every Tier 2 `srcdoc` iframe.
pub const TIER2_SRCDOC_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none';";

/// Canonical forbidden case-insensitive substrings rejected inside offline Tier 2 HTML widgets.
pub const TIER2_FORBIDDEN_PATTERNS: &[(&str, &str)] = &[
    (
        "100vh",
        "viewport height '100vh' breaks embedded containers",
    ),
    (
        "h-screen",
        "utility class 'h-screen' breaks embedded containers",
    ),
    (
        "allow-same-origin",
        "'allow-same-origin' weakens untrusted iframe isolation",
    ),
    (
        "http://",
        "external HTTP resources are forbidden in offline Tier 2 widgets",
    ),
    (
        "https://",
        "external HTTPS CDN resources are forbidden in offline Tier 2 widgets",
    ),
];

/// Performs deterministic static hygiene checks on Tier 2 HTML widgets (usable inside `PreToolUse`).
///
/// Rejects:
/// - Payloads larger than [`MAX_TIER2_HTML_BYTES`] (256 KiB)
/// - External `<script src="http...">` or `<link href="http...">` CDN dependencies
/// - Viewport-height trap tokens (`100vh`, `h-screen`)
/// - Sandbox escape tokens (`allow-same-origin`)
pub fn validate_tier2_html(html: &str) -> Result<(), ProtocolError> {
    if html.len() > MAX_TIER2_HTML_BYTES {
        return Err(ProtocolError::UnsafeGenUiPayload(format!(
            "Tier 2 HTML exceeds {MAX_TIER2_HTML_BYTES} byte limit (got {} bytes)",
            html.len()
        )));
    }
    // Case-independent SIMD pre-filters: every forbidden token contains one of
    // `"100"`, `'-'`, or `"://"`. When absent, return Ok(()) with zero heap allocation.
    let maybe_vh = html.contains("100");
    let maybe_dash = html.contains('-');
    let maybe_proto = html.contains("://");
    if !maybe_vh && !maybe_dash && !maybe_proto {
        return Ok(());
    }

    let bytes = html.as_bytes();
    let check_ci = |needle: &[u8]| -> bool {
        let nlen = needle.len();
        if nlen == 0 || bytes.len() < nlen {
            return false;
        }
        let first_lo = needle[0];
        let first_hi = first_lo.to_ascii_uppercase();
        let mut i = 0usize;
        let limit = bytes.len() - nlen;
        while i <= limit {
            let b = bytes[i];
            if (b == first_lo || b == first_hi)
                && bytes
                    .get(i..i + nlen)
                    .is_some_and(|s| s.eq_ignore_ascii_case(needle))
            {
                return true;
            }
            i += 1;
        }
        false
    };

    for (token, reason) in TIER2_FORBIDDEN_PATTERNS {
        let relevant = match *token {
            "100vh" => maybe_vh,
            "h-screen" | "allow-same-origin" => maybe_dash,
            "http://" | "https://" => maybe_proto,
            _ => true,
        };
        if relevant && check_ci(token.as_bytes()) {
            return Err(ProtocolError::UnsafeGenUiPayload((*reason).to_string()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let valid_tpl = Tier2Widget::UiTemplate {
            template_uri: "ui://animus/dag-view".to_string(),
            title: "DAG Topology".to_string(),
            structured_content: serde_json::json!({"nodes": 3}),
            max_height_px: Some(420),
        };
        assert!(valid_tpl.validate(450).is_ok());

        let bad_tpl = Tier2Widget::UiTemplate {
            template_uri: "https://example.com/widget".to_string(),
            title: "External".to_string(),
            structured_content: serde_json::json!({}),
            max_height_px: None,
        };
        assert!(bad_tpl.validate(450).is_err());

        let unsafe_html = Tier2Widget::HtmlWidget {
            title: "Bad".to_string(),
            html: "<div style='height:100vh'>oops</div>".to_string(),
            max_height_px: Some(300),
            summary: "Bad widget".to_string(),
        };
        assert!(unsafe_html.validate(450).is_err());

        let safe_html = Tier2Widget::HtmlWidget {
            title: "Sparkline".to_string(),
            html: "<svg viewBox='0 0 100 40'><path d='M0 20 L100 10'/></svg>".to_string(),
            max_height_px: Some(240),
            summary: "Latency sparkline (p99 < 15ms)".to_string(),
        };
        assert!(safe_html.validate(450).is_ok());

        let artifact = UiArtifactRef {
            ui_artifact_id: "ui-art-001".to_string(),
            summary: "Latency sparkline (p99 < 15ms)".to_string(),
            kind: Some(UiArtifactKind::HtmlWidget),
            content_sha256: Some("abc123".to_string()),
        };
        let serialized = serde_json::to_string(&artifact).unwrap();
        assert!(!serialized.contains("<svg"));
        assert!(serialized.contains("ui_artifact_id"));
        assert!(serialized.contains("summary"));
    }
}
