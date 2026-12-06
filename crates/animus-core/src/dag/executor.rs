use std::collections::{BTreeMap, BTreeSet};

use animus_protocol::{
    ApprovalLane, DaemonStreamEvent, DagNodeKind, DagNodeState, LearningEdge, UnitReworkTicket,
    MAX_UNIT_REWORK_ROUNDS,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

use super::graph::{DagNodeSpec, HeterogeneousDag};
use super::learning::{extract_learning_edge, render_splitter_brief};
use super::policy::BlastRadiusPolicy;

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
