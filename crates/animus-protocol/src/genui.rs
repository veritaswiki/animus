#[cfg(test)]
mod tests;
mod validate;

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;
use crate::harness::{ApprovalLane, DagNodeKind, DagNodeState};

pub use validate::{
    validate_tier2_html, MAX_TIER2_HTML_BYTES, TIER2_FORBIDDEN_PATTERNS, TIER2_IFRAME_SANDBOX,
    TIER2_SRCDOC_CSP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GenUiMode {
    #[default]
    #[serde(rename = "strict_genui")]
    StrictGenUi,
    Compact,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KpiTone {
    #[default]
    Neutral,
    Positive,
    Warning,
    Negative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActionStyle {
    Primary,
    #[default]
    Secondary,
    Danger,
    Ghost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpiItem {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<String>,
    #[serde(default)]
    pub tone: KpiTone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFileSummary {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DagNodeView {
    pub node_id: String,
    pub label: String,
    pub kind: DagNodeKind,
    pub state: DagNodeState,
    #[serde(default)]
    pub rework_round: u8,
}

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

pub type GenUiCard = CardSchema;

fn default_card_schema_version() -> String {
    "1.0".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tier2Widget {
    UiTemplate {
        template_uri: String,
        title: String,
        structured_content: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height_px: Option<u32>,
    },
    HtmlWidget {
        title: String,
        html: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height_px: Option<u32>,
        summary: String,
    },
}

impl Tier2Widget {
    pub fn validate(&self, max_inline_height_px: u32) -> Result<(), ProtocolError> {
        validate::validate_tier2_widget(self, max_inline_height_px)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RenderUiPayload {
    CardSchema { card: CardSchema },
    HtmlWidget { widget: Tier2Widget },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiArtifactKind {
    CardSchema,
    UiTemplate,
    HtmlWidget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiArtifactRef {
    pub ui_artifact_id: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<UiArtifactKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
}
