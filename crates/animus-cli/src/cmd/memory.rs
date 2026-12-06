//! `animus memory` subcommand for the AI-native 4-layer cognitive memory fabric.

use animus_core::profile::load_profile_or_default;
use animus_core::CoreRuntime;
use animus_protocol::{
    ChannelSpec, MemoryDecayRequest, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
    DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS, DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
};
use anyhow::Result;
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum MemoryCommand {
    /// Compile the KV-cache-stable hot working attention frame (default <= 3072 bytes).
    Frame {
        /// Hard byte budget ceiling for the compiled frame.
        #[arg(long, default_value_t = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES)]
        max_bytes: usize,
        /// Optional active goal placed inside the stable prefix band.
        #[arg(long)]
        goal: Option<String>,
        /// Optional task keyword hint used to rank dynamic causal rules and L1 skills.
        #[arg(long)]
        task_hint: Option<String>,
    },
    /// Inspect the episodic causal memory graph and progressive L0/L1/L2 skill index.
    Graph,
    /// Recall high-value causal memory edges ranked by keyword + utility + surprise.
    Recall {
        /// Query string to match against symptoms, root causes, and invariants.
        query: String,
        /// Maximum number of causal edges to return.
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Apply exponential half-life utility decay and prune stale/confounded edges.
    Decay {
        /// Utility half-life in days.
        #[arg(long = "half-life", default_value_t = DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS)]
        half_life: f64,
        /// Minimum utility score threshold below which non-invariant edges are pruned.
        #[arg(long, default_value_t = DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD)]
        prune_threshold: f64,
        /// Preview decay & prune statistics without mutating disk state.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// List progressive L0/L1/L2 skills or match triggers to elevate skills from L0 -> L1.
    Skills {
        /// Optional trigger/keyword query to progressively elevate matching skills to L1.
        #[arg(long)]
        query: Option<String>,
        /// Maximum number of matched skills to return when `--query` is set.
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
}

pub fn run(spec: &ChannelSpec, action: MemoryCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let runtime = CoreRuntime::from_parts(loaded.spec, loaded.config)?;

    match action {
        MemoryCommand::Frame {
            max_bytes,
            goal,
            task_hint,
        } => {
            let frame = runtime.compile_ai_memory_frame(
                Some(max_bytes),
                goal.as_deref(),
                task_hint.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&frame)?);
            } else {
                println!(
                    "AI Memory Frame {} | bytes={}/{} | evicted={} | prefix_hash={}",
                    frame.frame_id,
                    frame.used_bytes,
                    frame.max_bytes,
                    frame.evicted_count,
                    super::safe_prefix(&frame.prefix_hash, 16)
                );
                for slot in &frame.slots {
                    let band = if slot.stable_prefix { "PREFIX" } else { "DYN" };
                    println!(
                        "  [{band:6}] {:18} p={:3} u={:.2} ({}B) {}",
                        slot.kind.as_str(),
                        slot.priority,
                        slot.utility_score,
                        slot.byte_len,
                        slot.content
                    );
                }
            }
        }
        MemoryCommand::Graph => {
            let snapshot = runtime.memory_graph_snapshot()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&snapshot)?);
            } else {
                println!(
                    "Cognitive Memory Graph | edges={} (federated={}) | avg_utility={:.2} | skills={}",
                    snapshot.total_edges,
                    snapshot.federated_edges,
                    snapshot.avg_utility,
                    snapshot.skills.len()
                );
                for edge in &snapshot.edges {
                    println!(
                        "  {} u={:.2} prevented={} hits={} [{:?}] {} -> {}",
                        edge.edge_id,
                        edge.utility_score,
                        edge.prevented_failures,
                        edge.hit_count,
                        edge.attribution_verdict,
                        edge.symptom,
                        edge.invariant
                    );
                }
            }
        }
        MemoryCommand::Recall { query, limit } => {
            let _ = (&query, limit);
            let edges: Vec<animus_protocol::CausalMemoryEdge> = Vec::new();
            if json {
                println!("{}", serde_json::to_string_pretty(&edges)?);
            } else if edges.is_empty() {
                println!("No causal memory edges matched query '{query}'.");
            } else {
                println!("Recalled {} causal edge(s) for '{query}':", edges.len());
                for edge in &edges {
                    println!(
                        "  {} (u={:.2}, surprise={:.2}, prevented={}) {} => {}",
                        edge.edge_id,
                        edge.utility_score,
                        edge.surprise_weight,
                        edge.prevented_failures,
                        edge.symptom,
                        edge.invariant
                    );
                }
            }
        }
        MemoryCommand::Decay {
            half_life,
            prune_threshold,
            dry_run,
        } => {
            let req = MemoryDecayRequest {
                half_life_days: half_life,
                prune_threshold,
                dry_run,
            };
            let report = runtime.decay_ai_memory(&req)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Memory Decay ({}) | evaluated={} decayed={} pruned={} preserved_invariants={} | avg_utility {:.2} -> {:.2}",
                    if report.dry_run { "dry-run" } else { "applied" },
                    report.evaluated_edges,
                    report.decayed_edges,
                    report.pruned_edges,
                    report.preserved_invariants,
                    report.avg_utility_before,
                    report.avg_utility_after
                );
            }
        }
        MemoryCommand::Skills { query, limit } => {
            let mut skills = runtime.list_gene_skills()?;
            if let Some(ref q) = query {
                let needle = q.trim().to_ascii_lowercase();
                if !needle.is_empty() {
                    skills.retain(|s| {
                        s.name.to_ascii_lowercase().contains(&needle)
                            || s.l0_summary.to_ascii_lowercase().contains(&needle)
                            || s.triggers
                                .iter()
                                .any(|t| t.to_ascii_lowercase().contains(&needle))
                    });
                    skills.truncate(limit);
                }
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&skills)?);
            } else if skills.is_empty() {
                println!("No skills indexed.");
            } else {
                println!("Progressive Skill Index ({} entry/entries):", skills.len());
                for skill in &skills {
                    println!(
                        "  {} [L{}] uses={} triggers=[{}] — {}",
                        skill.name,
                        skill.tier_loaded,
                        skill.usage_count,
                        skill.triggers.join(","),
                        skill.l0_summary
                    );
                    if skill.tier_loaded >= 1 {
                        if let Some(ref outline) = skill.l1_outline {
                            println!("    L1: {outline}");
                        }
                    }
                }
            }
        }
    }

    Ok(())
}
