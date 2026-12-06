//! Heterogeneous DAG orchestration engine (`@hanakoxbt` Loops and Graphs + Addy governance):
//! - Zero-LLM-cost `CodeNode` + `AgentNode` true-dependency topological wave scheduling
//! - 5-field [`animus_protocol::UnitReworkTicket`] single-unit rework loop + 3-round circuit breaker
//! - Three-lane blast-radius classifier (`Open` / `Guarded` / `Closed`)
//! - 3-field [`animus_protocol::LearningEdge`] extraction & next Splitter Brief injection

mod executor;
mod graph;
mod learning;
mod policy;

#[cfg(test)]
mod dag_test;

pub use executor::{
    DagExecutionOptions, DagExecutionReport, DagExecutor, DagNodeRunner, GateCheckResult,
    NodeExecutionRecord, NodeRunOutcome,
};
pub use graph::{DagNodeSpec, HeterogeneousDag};
pub use learning::{extract_learning_edge, render_splitter_brief, LearningEdgeStore};
pub use policy::{BlastRadiusDecision, BlastRadiusPolicy, BlastRadiusSpec};
