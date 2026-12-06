#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::*;
    use crate::error::CoreError;
    use animus_protocol::{
        ApprovalLane, DagNodeKind, DagNodeState, LearningEdge, UnitReworkTicket,
    };
    use async_trait::async_trait;
    use std::collections::BTreeMap;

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
        assert!(
            !briefs.is_empty(),
            "observed_briefs must not be empty (vacuous truth guard)"
        );
        assert!(briefs
            .iter()
            .all(|b| b.contains("Always require serde roundtrip tests")));
        assert_eq!(report.learning_edges.len(), 2);
    }

    #[test]
    fn dag_topological_waves_handles_empty_duplicate_edges_and_deterministic_ordering() {
        let empty = HeterogeneousDag {
            dag_id: "empty".to_string(),
            nodes: vec![],
        };
        assert_eq!(
            empty.topological_waves().unwrap(),
            Vec::<Vec<String>>::new()
        );

        // Duplicate dependency edges (b depends on a twice) + reversed input order.
        let dag = HeterogeneousDag {
            dag_id: "dup-edge".to_string(),
            nodes: vec![
                DagNodeSpec {
                    id: "z_leaf".to_string(),
                    label: "Leaf Z".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["a_root".to_string(), "a_root".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
                DagNodeSpec {
                    id: "b_mid".to_string(),
                    label: "Mid B".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["a_root".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
                DagNodeSpec {
                    id: "a_root".to_string(),
                    label: "Root A".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec![],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
            ],
        };
        let waves = dag.topological_waves().unwrap();
        assert_eq!(
            waves,
            vec![
                vec!["a_root".to_string()],
                vec!["b_mid".to_string(), "z_leaf".to_string()],
            ]
        );
    }

    #[test]
    fn dag_topological_waves_rejects_self_loop_multi_cycle_duplicate_id_and_missing_dep() {
        let self_loop = HeterogeneousDag {
            dag_id: "self-loop".to_string(),
            nodes: vec![DagNodeSpec {
                id: "solo".to_string(),
                label: "Solo".to_string(),
                kind: DagNodeKind::Code,
                dependencies: vec!["solo".to_string()],
                blast_radius: BlastRadiusSpec::default(),
                gate_name: "g".to_string(),
                payload: serde_json::json!({}),
            }],
        };
        assert!(matches!(
            self_loop.topological_waves(),
            Err(CoreError::DagCycleDetected(ref ids)) if ids == &vec!["solo".to_string()]
        ));

        let tri_cycle = HeterogeneousDag {
            dag_id: "tri-cycle".to_string(),
            nodes: vec![
                DagNodeSpec {
                    id: "n1".to_string(),
                    label: "N1".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["n3".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
                DagNodeSpec {
                    id: "n2".to_string(),
                    label: "N2".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["n1".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
                DagNodeSpec {
                    id: "n3".to_string(),
                    label: "N3".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec!["n2".to_string()],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
            ],
        };
        assert!(matches!(
            tri_cycle.topological_waves(),
            Err(CoreError::DagCycleDetected(ref ids))
                if ids == &vec!["n1".to_string(), "n2".to_string(), "n3".to_string()]
        ));

        let dup_id = HeterogeneousDag {
            dag_id: "dup-id".to_string(),
            nodes: vec![
                DagNodeSpec {
                    id: "dup".to_string(),
                    label: "1".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec![],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
                DagNodeSpec {
                    id: "dup".to_string(),
                    label: "2".to_string(),
                    kind: DagNodeKind::Code,
                    dependencies: vec![],
                    blast_radius: BlastRadiusSpec::default(),
                    gate_name: "g".to_string(),
                    payload: serde_json::json!({}),
                },
            ],
        };
        assert!(matches!(
            dup_id.topological_waves(),
            Err(CoreError::ValidationFailed(_))
        ));

        let missing_dep = HeterogeneousDag {
            dag_id: "missing-dep".to_string(),
            nodes: vec![DagNodeSpec {
                id: "child".to_string(),
                label: "Child".to_string(),
                kind: DagNodeKind::Code,
                dependencies: vec!["ghost".to_string()],
                blast_radius: BlastRadiusSpec::default(),
                gate_name: "g".to_string(),
                payload: serde_json::json!({}),
            }],
        };
        assert!(matches!(
            missing_dep.topological_waves(),
            Err(CoreError::DagNodeNotFound(ref dep)) if dep == "ghost"
        ));
    }
}
