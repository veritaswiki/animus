use std::path::{Path, PathBuf};

use animus_protocol::{LearningEdge, UnitReworkTicket};

use crate::error::CoreError;
use crate::fs_util::{append_jsonl_private, read_jsonl_file};

use super::graph::DagNodeSpec;

/// Extracts a structured 3-field [`LearningEdge`] from a unit's rework ticket history.
pub fn extract_learning_edge(node: &DagNodeSpec, tickets: &[UnitReworkTicket]) -> LearningEdge {
    let last = tickets.last();
    let failed_gate = last
        .map(|t| t.failed_gate.as_str())
        .unwrap_or(node.gate_name.as_str());
    let evidence = last
        .map(|t| t.evidence.as_str())
        .unwrap_or("unspecified gate failure");
    let fix = last
        .map(|t| t.fix_instruction.as_str())
        .unwrap_or("tighten unit acceptance checks");

    LearningEdge {
        failure_pattern: format!(
            "Unit '{}' ({:?}) failed gate '{}' across {} round(s)",
            node.id,
            node.kind,
            failed_gate,
            tickets.len()
        ),
        root_cause: evidence.to_string(),
        splitter_rule_update: format!(
            "Pre-check '{}' in splitter brief for '{}' units: {}",
            failed_gate, node.label, fix
        ),
    }
}

/// Renders distilled [`LearningEdge`] entries into a compact brief injected into the next
/// DAG Splitter or Agent prompt so repeated failure patterns are eliminated upstream.
pub fn render_splitter_brief(edges: &[LearningEdge], max_edges: usize) -> String {
    if edges.is_empty() || max_edges == 0 {
        return String::new();
    }
    let start = edges.len().saturating_sub(max_edges);
    let mut out = String::from("## Prior Learning Edges (Splitter Guardrails)\n");
    for (idx, edge) in edges.iter().skip(start).enumerate() {
        out.push_str(&format!(
            "{}. Pattern: {} | Root cause: {} | Rule update: {}\n",
            idx + 1,
            edge.failure_pattern.trim(),
            edge.root_cause.trim(),
            edge.splitter_rule_update.trim(),
        ));
    }
    out
}

/// Persistent append-only store for 3-field [`LearningEdge`] items feeding future DAG runs.
#[derive(Debug, Clone)]
pub struct LearningEdgeStore {
    path: PathBuf,
}

impl LearningEdgeStore {
    /// Opens a store backed by `path` (e.g. `<evolution_dir>/learning_edges.jsonl`).
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    /// Appends a [`LearningEdge`] after verifying all 3 required fields are non-empty.
    pub fn append(&self, edge: &LearningEdge) -> Result<(), CoreError> {
        edge.validate()
            .map_err(|err| CoreError::ValidationFailed(vec![err.to_string()]))?;
        append_jsonl_private(&self.path, edge)
    }

    /// Reads all stored [`LearningEdge`] items.
    pub fn read_all(&self) -> Result<Vec<LearningEdge>, CoreError> {
        read_jsonl_file(&self.path)
    }

    /// Builds a Splitter Brief from the latest `max_edges` stored learning edges.
    pub fn build_splitter_brief(&self, max_edges: usize) -> Result<String, CoreError> {
        let edges = self.read_all()?;
        Ok(render_splitter_brief(&edges, max_edges))
    }
}
