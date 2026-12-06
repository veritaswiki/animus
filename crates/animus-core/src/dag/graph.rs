use std::collections::HashMap;

use animus_protocol::DagNodeKind;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

use super::policy::BlastRadiusSpec;

/// Specification of a single node inside a [`HeterogeneousDag`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DagNodeSpec {
    pub id: String,
    pub label: String,
    pub kind: DagNodeKind,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub blast_radius: BlastRadiusSpec,
    pub gate_name: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

/// Directed acyclic execution graph combining deterministic `Code` nodes and LLM `Agent` nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeterogeneousDag {
    pub dag_id: String,
    pub nodes: Vec<DagNodeSpec>,
}

impl HeterogeneousDag {
    /// Validates dependency integrity and computes parallelizable topological waves using a
    /// compact integer-indexed Kahn's algorithm (`O(V + E)` without `BTreeMap` string lookups).
    /// Returns [`CoreError::DagCycleDetected`] if any cycle exists.
    pub fn topological_waves(&self) -> Result<Vec<Vec<String>>, CoreError> {
        let n = self.nodes.len();
        let mut id_to_idx: HashMap<&str, usize> = HashMap::with_capacity(n);
        for (idx, node) in self.nodes.iter().enumerate() {
            if id_to_idx.insert(node.id.as_str(), idx).is_some() {
                return Err(CoreError::ValidationFailed(vec![format!(
                    "duplicate DAG node id '{}'",
                    node.id
                )]));
            }
        }

        let mut indegree = vec![0usize; n];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (idx, node) in self.nodes.iter().enumerate() {
            for dep in &node.dependencies {
                let Some(&dep_idx) = id_to_idx.get(dep.as_str()) else {
                    return Err(CoreError::DagNodeNotFound(dep.clone()));
                };
                indegree[idx] += 1;
                dependents[dep_idx].push(idx);
            }
        }

        let mut current_wave: Vec<usize> = indegree
            .iter()
            .enumerate()
            .filter_map(|(idx, &deg)| if deg == 0 { Some(idx) } else { None })
            .collect();
        current_wave.sort_unstable_by(|&a, &b| self.nodes[a].id.cmp(&self.nodes[b].id));

        let mut waves = Vec::new();
        let mut visited = 0usize;

        while !current_wave.is_empty() {
            visited += current_wave.len();
            let mut next_wave = Vec::new();
            let mut wave_ids = Vec::with_capacity(current_wave.len());
            for &idx in &current_wave {
                wave_ids.push(self.nodes[idx].id.clone());
                for &child in &dependents[idx] {
                    indegree[child] -= 1;
                    if indegree[child] == 0 {
                        next_wave.push(child);
                    }
                }
            }
            next_wave.sort_unstable_by(|&a, &b| self.nodes[a].id.cmp(&self.nodes[b].id));
            waves.push(wave_ids);
            current_wave = next_wave;
        }

        if visited != n {
            let mut stuck: Vec<String> = indegree
                .into_iter()
                .enumerate()
                .filter_map(|(idx, deg)| {
                    if deg > 0 {
                        Some(self.nodes[idx].id.clone())
                    } else {
                        None
                    }
                })
                .collect();
            stuck.sort_unstable();
            return Err(CoreError::DagCycleDetected(stuck));
        }

        Ok(waves)
    }
}
