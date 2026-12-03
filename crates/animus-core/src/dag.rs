//! Heterogeneous DAG orchestration engine (`@hanakoxbt` Loops and Graphs + Addy governance):
//! - Zero-LLM-cost `CodeNode` + `AgentNode` true-dependency topological wave scheduling
//! - 5-field [`UnitReworkTicket`] single-unit rework loop + 3-round circuit breaker
//! - Three-lane blast-radius classifier (`Open` / `Guarded` / `Closed`)
//! - 3-field [`LearningEdge`] extraction & next Splitter Brief injection

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use animus_protocol::{
    ApprovalLane, DaemonStreamEvent, DagNodeKind, DagNodeState, LearningEdge, UnitReworkTicket,
    MAX_UNIT_REWORK_ROUNDS,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Blast-radius risk attributes evaluated before executing a DAG unit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusSpec {
    #[serde(default)]
    pub touched_paths: Vec<String>,
    #[serde(default)]
    pub touches_security_or_secrets: bool,
    #[serde(default)]
    pub touches_public_api: bool,
    #[serde(default)]
    pub touches_always_on_rules: bool,
    #[serde(default)]
    pub touches_stable_channel_or_release: bool,
    #[serde(default)]
    pub external_side_effects: bool,
}

/// Output of the three-lane blast-radius classifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusDecision {
    pub lane: ApprovalLane,
    pub reasons: Vec<String>,
}

/// Three-lane blast-radius policy (`Open` | `Guarded` | `Closed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlastRadiusPolicy {
    /// Maximum number of touched files allowed in the `Open` lane.
    pub open_max_files: usize,
    /// When `true` (e.g. RevertTelemetry step-down triggered), `Open -> Guarded` and `Guarded -> Closed`.
    pub step_down_active: bool,
}

impl Default for BlastRadiusPolicy {
    fn default() -> Self {
        Self {
            open_max_files: 3,
            step_down_active: false,
        }
    }
}

impl BlastRadiusPolicy {
    /// Classifies a unit's blast radius into `Open`, `Guarded`, or `Closed`.
    pub fn classify(&self, spec: &BlastRadiusSpec) -> BlastRadiusDecision {
        let mut reasons = Vec::new();
        let mut lane = ApprovalLane::Open;

        if spec.touches_security_or_secrets {
            lane = ApprovalLane::Closed;
            reasons.push("touches security boundaries or secrets".to_string());
        }
        if spec.touches_stable_channel_or_release {
            lane = ApprovalLane::Closed;
            reasons.push("touches stable production channel or release pipeline".to_string());
        }

        if lane != ApprovalLane::Closed {
            if spec.touches_always_on_rules {
                lane = ApprovalLane::Guarded;
                reasons.push("modifies always-on c1..c4 rules".to_string());
            }
            if spec.touches_public_api {
                lane = ApprovalLane::Guarded;
                reasons.push("modifies public protocol or API surface".to_string());
            }
            if spec.external_side_effects {
                lane = ApprovalLane::Guarded;
                reasons.push("performs external side effects".to_string());
            }
            if spec.touched_paths.len() > self.open_max_files {
                lane = ApprovalLane::Guarded;
                reasons.push(format!(
                    "touches {} files (> {} Open lane limit)",
                    spec.touched_paths.len(),
                    self.open_max_files
                ));
            }
        }

        if self.step_down_active {
            let previous = lane;
            lane = match lane {
                ApprovalLane::Open => ApprovalLane::Guarded,
                ApprovalLane::Guarded | ApprovalLane::Closed => ApprovalLane::Closed,
            };
            if lane != previous {
                reasons.push(format!(
                    "revert-rate step-down active ({previous:?} -> {lane:?})"
                ));
            }
        }

        if reasons.is_empty() {
            reasons.push("isolated low-blast-radius unit".to_string());
        }

        BlastRadiusDecision { lane, reasons }
    }
}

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
    /// Validates dependency integrity and computes parallelizable topological waves using Kahn's
    /// algorithm. Returns [`CoreError::DagCycleDetected`] if any cycle exists.
    pub fn topological_waves(&self) -> Result<Vec<Vec<String>>, CoreError> {
        let mut node_map: BTreeMap<&str, &DagNodeSpec> = BTreeMap::new();
        for node in &self.nodes {
            if node_map.insert(node.id.as_str(), node).is_some() {
                return Err(CoreError::ValidationFailed(vec![format!(
                    "duplicate DAG node id '{}'",
                    node.id
                )]));
            }
        }

        let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for node in &self.nodes {
            indegree.entry(node.id.as_str()).or_insert(0);
            for dep in &node.dependencies {
                if !node_map.contains_key(dep.as_str()) {
                    return Err(CoreError::DagNodeNotFound(dep.clone()));
                }
                *indegree.entry(node.id.as_str()).or_insert(0) += 1;
                dependents
                    .entry(dep.as_str())
                    .or_default()
                    .push(node.id.as_str());
            }
        }

        let mut ready: VecDeque<&str> = indegree
            .iter()
            .filter_map(|(&id, &deg)| if deg == 0 { Some(id) } else { None })
            .collect();

        let mut waves = Vec::new();
        let mut visited = 0usize;

        while !ready.is_empty() {
            let mut wave: Vec<String> = ready.drain(..).map(ToOwned::to_owned).collect();
            wave.sort();
            visited += wave.len();

            let mut next_ready = Vec::new();
            for id in &wave {
                if let Some(children) = dependents.get(id.as_str()) {
                    for &child in children {
                        if let Some(deg) = indegree.get_mut(child) {
                            *deg -= 1;
                            if *deg == 0 {
                                next_ready.push(child);
                            }
                        }
                    }
                }
            }
            next_ready.sort_unstable();
            ready.extend(next_ready);
            waves.push(wave);
        }

        if visited != self.nodes.len() {
            let stuck: Vec<String> = indegree
                .into_iter()
                .filter_map(|(id, deg)| if deg > 0 { Some(id.to_string()) } else { None })
                .collect();
            return Err(CoreError::DagCycleDetected(stuck));
        }

        Ok(waves)
    }
}

/// Output produced by running a single `CodeNode` or `AgentNode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeRunOutcome {
    pub output: serde_json::Value,
    pub execution_error: Option<String>,
}

impl NodeRunOutcome {
    /// Helper for a successful node output.
    pub fn ok(output: serde_json::Value) -> Self {
        Self {
            output,
            execution_error: None,
        }
    }

    /// Helper for a node execution failure prior to gate evaluation.
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            output: serde_json::Value::Null,
            execution_error: Some(message.into()),
        }
    }
}

/// Deterministic Gate-First verification outcome for a single DAG unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateCheckResult {
    Pass,
    Fail {
        failed_gate: String,
        evidence: String,
        fix_instruction: String,
    },
}

/// Pluggable async runner executing `Code` (zero-LLM) and `Agent` nodes plus their gates.
#[async_trait]
pub trait DagNodeRunner: Send + Sync {
    /// Executes a deterministic zero-LLM-cost `CodeNode`.
    async fn run_code_node(
        &self,
        node: &DagNodeSpec,
        rework: Option<&UnitReworkTicket>,
    ) -> NodeRunOutcome;

    /// Executes an LLM-driven `AgentNode` with injected `learning_brief` and optional rework ticket.
    async fn run_agent_node(
        &self,
        node: &DagNodeSpec,
        rework: Option<&UnitReworkTicket>,
        learning_brief: &str,
    ) -> NodeRunOutcome;

    /// Runs the deterministic machine gate for `node` before marking it `Succeeded`.
    async fn verify_gate(&self, node: &DagNodeSpec, outcome: &NodeRunOutcome) -> GateCheckResult;
}

/// Per-node execution audit summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeExecutionRecord {
    pub node_id: String,
    pub kind: DagNodeKind,
    pub lane: ApprovalLane,
    pub state: DagNodeState,
    pub attempts: u8,
    pub rework_tickets: Vec<UnitReworkTicket>,
    pub output: serde_json::Value,
}

/// Complete report returned after executing a [`HeterogeneousDag`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DagExecutionReport {
    pub dag_id: String,
    pub waves: Vec<Vec<String>>,
    pub node_records: BTreeMap<String, NodeExecutionRecord>,
    pub code_nodes_executed: usize,
    pub agent_nodes_executed: usize,
    pub learning_edges: Vec<LearningEdge>,
    pub events: Vec<DaemonStreamEvent>,
}

/// Options configuring a [`DagExecutor`] run.
#[derive(Debug, Clone)]
pub struct DagExecutionOptions {
    pub policy: BlastRadiusPolicy,
    /// Maximum single-unit rework rounds before circuit breaker trips (default `3`).
    pub max_rework_rounds: u8,
    /// Node IDs explicitly pre-approved by a human operator for the `Guarded` lane.
    pub approved_guarded_nodes: BTreeSet<String>,
    /// Historical [`LearningEdge`] items injected into the Splitter / Agent brief.
    pub prior_learning_edges: Vec<LearningEdge>,
}

impl Default for DagExecutionOptions {
    fn default() -> Self {
        Self {
            policy: BlastRadiusPolicy::default(),
            max_rework_rounds: MAX_UNIT_REWORK_ROUNDS,
            approved_guarded_nodes: BTreeSet::new(),
            prior_learning_edges: Vec::new(),
        }
    }
}

/// Executes heterogeneous DAGs wave-by-wave with Gate-First single-unit rework and 3-round circuit breaking.
pub struct DagExecutor;

impl DagExecutor {
    /// Runs `dag` using `runner`, respecting true dependencies, blast-radius lanes, single-unit
    /// rework loops, and extracting 3-field [`LearningEdge`] items on rework/circuit-break events.
    pub async fn execute<R: DagNodeRunner>(
        dag: &HeterogeneousDag,
        runner: &R,
        opts: &DagExecutionOptions,
    ) -> Result<DagExecutionReport, CoreError> {
        let waves = dag.topological_waves()?;
        let node_map: BTreeMap<&str, &DagNodeSpec> =
            dag.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let max_rounds = opts.max_rework_rounds.max(1);
        let learning_brief = render_splitter_brief(&opts.prior_learning_edges, 10);

        let mut node_records: BTreeMap<String, NodeExecutionRecord> = BTreeMap::new();
        let mut events = Vec::new();
        let mut learning_edges = Vec::new();
        let mut code_nodes_executed = 0usize;
        let mut agent_nodes_executed = 0usize;

        for wave in &waves {
            for node_id in wave {
                let node = node_map[node_id.as_str()];
                let decision = opts.policy.classify(&node.blast_radius);

                // Check if any upstream dependency failed/skipped/circuit-broken.
                let upstream_failed = node.dependencies.iter().any(|dep| {
                    !matches!(
                        node_records.get(dep),
                        Some(r) if r.state == DagNodeState::Succeeded
                    )
                });
                if upstream_failed {
                    events.push(DaemonStreamEvent::DagNodeUpdated {
                        dag_id: dag.dag_id.clone(),
                        node_id: node.id.clone(),
                        state: DagNodeState::Skipped,
                    });
                    node_records.insert(
                        node.id.clone(),
                        NodeExecutionRecord {
                            node_id: node.id.clone(),
                            kind: node.kind,
                            lane: decision.lane,
                            state: DagNodeState::Skipped,
                            attempts: 0,
                            rework_tickets: Vec::new(),
                            output: serde_json::Value::Null,
                        },
                    );
                    continue;
                }

                // Enforce blast-radius three-lane guardrails.
                let blocked_by_lane = match decision.lane {
                    ApprovalLane::Closed => true,
                    ApprovalLane::Guarded => !opts.approved_guarded_nodes.contains(&node.id),
                    ApprovalLane::Open => false,
                };
                if blocked_by_lane {
                    events.push(DaemonStreamEvent::DagNodeUpdated {
                        dag_id: dag.dag_id.clone(),
                        node_id: node.id.clone(),
                        state: DagNodeState::GateFailed,
                    });
                    node_records.insert(
                        node.id.clone(),
                        NodeExecutionRecord {
                            node_id: node.id.clone(),
                            kind: node.kind,
                            lane: decision.lane,
                            state: DagNodeState::GateFailed,
                            attempts: 0,
                            rework_tickets: Vec::new(),
                            output: serde_json::json!({
                                "blocked_lane": decision.lane,
                                "reasons": decision.reasons,
                            }),
                        },
                    );
                    continue;
                }

                // Execute single unit with Gate-First verification + 5-field rework loop + 3-round breaker.
                let mut attempts = 0u8;
                let mut tickets: Vec<UnitReworkTicket> = Vec::new();
                let mut last_output;
                let final_state;

                loop {
                    attempts = attempts.saturating_add(1);
                    events.push(DaemonStreamEvent::DagNodeUpdated {
                        dag_id: dag.dag_id.clone(),
                        node_id: node.id.clone(),
                        state: DagNodeState::Running,
                    });

                    let latest_ticket = tickets.last();
                    let outcome = match node.kind {
                        DagNodeKind::Code => {
                            code_nodes_executed += 1;
                            runner.run_code_node(node, latest_ticket).await
                        }
                        DagNodeKind::Agent => {
                            agent_nodes_executed += 1;
                            runner
                                .run_agent_node(node, latest_ticket, &learning_brief)
                                .await
                        }
                    };
                    last_output = outcome.output.clone();

                    let gate_res = if let Some(ref err_msg) = outcome.execution_error {
                        GateCheckResult::Fail {
                            failed_gate: node.gate_name.clone(),
                            evidence: err_msg.clone(),
                            fix_instruction: format!(
                                "Resolve execution error in '{}' and re-verify {}",
                                node.id, node.gate_name
                            ),
                        }
                    } else {
                        runner.verify_gate(node, &outcome).await
                    };

                    match gate_res {
                        GateCheckResult::Pass => {
                            final_state = DagNodeState::Succeeded;
                            events.push(DaemonStreamEvent::DagNodeUpdated {
                                dag_id: dag.dag_id.clone(),
                                node_id: node.id.clone(),
                                state: DagNodeState::Succeeded,
                            });
                            if !tickets.is_empty() {
                                learning_edges.push(extract_learning_edge(node, &tickets));
                            }
                            break;
                        }
                        GateCheckResult::Fail {
                            failed_gate,
                            evidence,
                            fix_instruction,
                        } => {
                            let ticket = UnitReworkTicket {
                                unit_id: node.id.clone(),
                                failed_gate,
                                evidence,
                                fix_instruction,
                                round: attempts,
                            };
                            let broken = ticket.round >= max_rounds || ticket.is_circuit_broken();
                            events.push(DaemonStreamEvent::UnitReworkIssued {
                                ticket: ticket.clone(),
                            });
                            tickets.push(ticket);

                            if broken {
                                final_state = DagNodeState::CircuitBroken;
                                events.push(DaemonStreamEvent::DagNodeUpdated {
                                    dag_id: dag.dag_id.clone(),
                                    node_id: node.id.clone(),
                                    state: DagNodeState::CircuitBroken,
                                });
                                learning_edges.push(extract_learning_edge(node, &tickets));
                                break;
                            } else {
                                events.push(DaemonStreamEvent::DagNodeUpdated {
                                    dag_id: dag.dag_id.clone(),
                                    node_id: node.id.clone(),
                                    state: DagNodeState::GateFailed,
                                });
                            }
                        }
                    }
                }

                node_records.insert(
                    node.id.clone(),
                    NodeExecutionRecord {
                        node_id: node.id.clone(),
                        kind: node.kind,
                        lane: decision.lane,
                        state: final_state,
                        attempts,
                        rework_tickets: tickets,
                        output: last_output,
                    },
                );
            }
        }

        Ok(DagExecutionReport {
            dag_id: dag.dag_id.clone(),
            waves,
            node_records,
            code_nodes_executed,
            agent_nodes_executed,
            learning_edges,
            events,
        })
    }
}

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
    for (idx, edge) in edges[start..].iter().enumerate() {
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
        if edge.failure_pattern.trim().is_empty()
            || edge.root_cause.trim().is_empty()
            || edge.splitter_rule_update.trim().is_empty()
        {
            return Err(CoreError::ValidationFailed(vec![
                "LearningEdge requires all 3 non-empty fields (failure_pattern, root_cause, splitter_rule_update)".to_string(),
            ]));
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let line = serde_json::to_string(edge)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(file, "{line}")?;
        file.sync_all()?;
        Ok(())
    }

    /// Reads all stored [`LearningEdge`] items.
    pub fn read_all(&self) -> Result<Vec<LearningEdge>, CoreError> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&self.path)?;
        let mut out = Vec::new();
        for line in raw.lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push(serde_json::from_str(line)?);
        }
        Ok(out)
    }

    /// Builds a Splitter Brief from the latest `max_edges` stored learning edges.
    pub fn build_splitter_brief(&self, max_edges: usize) -> Result<String, CoreError> {
        let edges = self.read_all()?;
        Ok(render_splitter_brief(&edges, max_edges))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct TestRunner {
        fail_until: BTreeMap<String, u8>,
        observed_briefs: Mutex<Vec<String>>,
        call_counts: Mutex<BTreeMap<String, u8>>,
    }

    impl TestRunner {
        fn new(fail_until: BTreeMap<String, u8>) -> Self {
            Self {
                fail_until,
                observed_briefs: Mutex::new(Vec::new()),
                call_counts: Mutex::new(BTreeMap::new()),
            }
        }

        fn bump(&self, id: &str) -> u8 {
            let mut map = self.call_counts.lock().unwrap();
            let entry = map.entry(id.to_string()).or_insert(0);
            *entry += 1;
            *entry
        }
    }

    #[async_trait]
    impl DagNodeRunner for TestRunner {
        async fn run_code_node(
            &self,
            node: &DagNodeSpec,
            _rework: Option<&UnitReworkTicket>,
        ) -> NodeRunOutcome {
            let attempt = self.bump(&node.id);
            NodeRunOutcome::ok(serde_json::json!({ "attempt": attempt, "zero_llm": true }))
        }

        async fn run_agent_node(
            &self,
            node: &DagNodeSpec,
            rework: Option<&UnitReworkTicket>,
            learning_brief: &str,
        ) -> NodeRunOutcome {
            let attempt = self.bump(&node.id);
            self.observed_briefs
                .lock()
                .unwrap()
                .push(learning_brief.to_string());
            NodeRunOutcome::ok(serde_json::json!({
                "attempt": attempt,
                "rework_round": rework.map(|r| r.round),
            }))
        }

        async fn verify_gate(
            &self,
            node: &DagNodeSpec,
            outcome: &NodeRunOutcome,
        ) -> GateCheckResult {
            let attempt = outcome.output["attempt"].as_u64().unwrap_or(1) as u8;
            let threshold = self.fail_until.get(&node.id).copied().unwrap_or(0);
            if attempt <= threshold {
                GateCheckResult::Fail {
                    failed_gate: node.gate_name.clone(),
                    evidence: format!("synthetic gate failure on attempt {attempt}"),
                    fix_instruction: format!("fix unit '{}' before retry", node.id),
                }
            } else {
                GateCheckResult::Pass
            }
        }
    }

    #[test]
    fn detects_dag_cycles_and_computes_topological_waves() {
        let cyclic = HeterogeneousDag {
            dag_id: "cyc".to_string(),
            nodes: vec![
                DagNodeSpec {
                    id: "a".to_string(),
                    label: "A".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["b".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::Value::Null,
                },
                DagNodeSpec {
                    id: "b".to_string(),
                    label: "B".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["a".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::Value::Null,
                },
            ],
        };
        assert!(matches!(
            cyclic.topological_waves(),
            Err(CoreError::DagCycleDetected(_))
        ));
    }

    #[test]
    fn blast_radius_policy_classifies_three_lanes_and_step_down() {
        let policy = BlastRadiusPolicy::default();
        assert_eq!(
            policy.classify(&BlastRadiusSpec::default()).lane,
            ApprovalLane::Open
        );
        assert_eq!(
            policy
                .classify(&BlastRadiusSpec {
                    touches_always_on_rules: true,
                    ..Default::default()
                })
                .lane,
            ApprovalLane::Guarded
        );
        assert_eq!(
            policy
                .classify(&BlastRadiusSpec {
                    touches_security_or_secrets: true,
                    ..Default::default()
                })
                .lane,
            ApprovalLane::Closed
        );

        let stepped = BlastRadiusPolicy {
            step_down_active: true,
            ..Default::default()
        };
        assert_eq!(
            stepped.classify(&BlastRadiusSpec::default()).lane,
            ApprovalLane::Guarded
        );
        assert_eq!(
            stepped
                .classify(&BlastRadiusSpec {
                    touches_public_api: true,
                    ..Default::default()
                })
                .lane,
            ApprovalLane::Closed
        );
    }

    #[tokio::test]
    async fn executes_code_and_agent_nodes_with_single_unit_rework_circuit_breaker_and_learning_edge(
    ) {
        let dag = HeterogeneousDag {
            dag_id: "dag-build".to_string(),
            nodes: vec![
                DagNodeSpec {
                    id: "fmt-check".to_string(),
                    label: "Format Check".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: Vec::new(),
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "rustfmt".to_string(),
                    payload: serde_json::Value::Null,
                },
                DagNodeSpec {
                    id: "impl-feature".to_string(),
                    label: "Implement Feature".to_string(),
                    kind: DagNodeKind::Agent,
                    dependencies: vec!["fmt-check".to_string()],
                    blast_radius: BlastRadiusSpec {
                        touches_public_api: true,
                        ..Default::default()
                    },
                    gate_name: "unit-tests".to_string(),
                    payload: serde_json::Value::Null,
                },
                DagNodeSpec {
                    id: "flaky-unit".to_string(),
                    label: "Flaky Unit".to_string(),
                    kind: DagNodeKind::Agent,
                    dependencies: vec!["fmt-check".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "clippy".to_string(),
                    payload: serde_json::Value::Null,
                },
                DagNodeSpec {
                    id: "downstream".to_string(),
                    label: "Downstream Packaging".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["flaky-unit".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "pkg".to_string(),
                    payload: serde_json::Value::Null,
                },
            ],
        };

        // `impl-feature` fails once then passes on round 2; `flaky-unit` fails all 3 rounds and circuit-breaks!
        let mut fail_until = BTreeMap::new();
        fail_until.insert("impl-feature".to_string(), 1);
        fail_until.insert("flaky-unit".to_string(), 5);
        let runner = TestRunner::new(fail_until);

        let mut opts = DagExecutionOptions::default();
        opts.approved_guarded_nodes
            .insert("impl-feature".to_string());
        opts.prior_learning_edges.push(LearningEdge {
            failure_pattern: "Missing serde tag".to_string(),
            root_cause: "Enum lacked rename_all".to_string(),
            splitter_rule_update: "Always require serde roundtrip tests".to_string(),
        });

        let report = DagExecutor::execute(&dag, &runner, &opts).await.unwrap();

        // Upstream `fmt-check` ran ONCE (single-unit rework never re-runs upstream).
        assert_eq!(report.node_records["fmt-check"].attempts, 1);
        assert_eq!(
            report.node_records["fmt-check"].state,
            DagNodeState::Succeeded
        );
        assert_eq!(report.code_nodes_executed, 1);

        // `impl-feature` recovered on round 2 (single unit rework).
        assert_eq!(report.node_records["impl-feature"].attempts, 2);
        assert_eq!(
            report.node_records["impl-feature"].state,
            DagNodeState::Succeeded
        );
        assert_eq!(report.node_records["impl-feature"].rework_tickets.len(), 1);

        // `flaky-unit` tripped the 3-round circuit breaker and skipped `downstream`.
        assert_eq!(report.node_records["flaky-unit"].attempts, 3);
        assert_eq!(
            report.node_records["flaky-unit"].state,
            DagNodeState::CircuitBroken
        );
        assert_eq!(
            report.node_records["downstream"].state,
            DagNodeState::Skipped
        );

        // Prior learning edges were injected into the AgentNode brief, and new edges were extracted.
        let briefs = runner.observed_briefs.lock().unwrap();
        assert!(briefs
            .iter()
            .all(|b| b.contains("Always require serde roundtrip tests")));
        assert_eq!(report.learning_edges.len(), 2);
    }
}
