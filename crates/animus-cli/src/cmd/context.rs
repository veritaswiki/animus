//! `animus context` subcommand (FreeHand four-track context rollover, meter, and inspection).

use std::path::PathBuf;

use animus_core::context::{
    perform_context_rollover, ContextMeterTracker, DirectoryTrustGate, OutOfBandTraceStore,
    RolloverReason, WorkingContext,
};
use animus_core::profile::{load_profile_or_default, trusted_dirs_file_for};
use animus_protocol::{ChannelSpec, ContextMeter};
use anyhow::Result;
use chrono::Utc;
use clap::{Args, Subcommand, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RolloverReasonArg {
    ModelAutonomous,
    Fallback,
    Pressure,
    CacheCollapse,
    Operator,
}

impl From<RolloverReasonArg> for RolloverReason {
    fn from(v: RolloverReasonArg) -> Self {
        match v {
            RolloverReasonArg::ModelAutonomous => Self::ModelAutonomous,
            RolloverReasonArg::Fallback => Self::FallbackTokenThreshold,
            RolloverReasonArg::Pressure => Self::ContextWindowPressure,
            RolloverReasonArg::CacheCollapse => Self::KvCacheCollapse,
            RolloverReasonArg::Operator => Self::OperatorRequested,
        }
    }
}

#[derive(Debug, Args)]
pub struct RolloverArgs {
    #[arg(long)]
    pub session: String,
    #[arg(long)]
    pub new_session: String,
    #[arg(long)]
    pub goal: String,
    #[arg(long)]
    pub workspace: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = RolloverReasonArg::Operator)]
    pub reason: RolloverReasonArg,
    #[arg(long = "fact")]
    pub facts: Vec<String>,
    #[arg(long = "decision")]
    pub decisions: Vec<String>,
    #[arg(long = "next-step")]
    pub next_steps: Vec<String>,
    #[arg(long, default_value_t = 1)]
    pub turn: u32,
    #[arg(long, default_value_t = 0)]
    pub input_tokens: u64,
    #[arg(long, default_value_t = 0)]
    pub output_tokens: u64,
    #[arg(long, default_value_t = 0)]
    pub cache_read_tokens: u64,
    #[arg(long, default_value_t = 1_000_000)]
    pub window_tokens: u64,
}

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// Generate `.animus/working_context.md` + Handoff and append an immutable rollover record to `journal.jsonl`.
    Rollover(RolloverArgs),
    /// Render the single-line `[animus-meter]` trailer (from explicit counters or a traced session).
    Meter {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        turn: Option<u32>,
        #[arg(long)]
        input_tokens: Option<u64>,
        #[arg(long)]
        output_tokens: Option<u64>,
        #[arg(long)]
        cache_read_tokens: Option<u64>,
        #[arg(long, default_value_t = 1_000_000)]
        window_tokens: u64,
    },
    /// Inspect out-of-band CAS trace stats, journal count, working context, and directory trust status.
    Inspect {
        #[arg(long)]
        session: String,
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
}

pub fn run(spec: &ChannelSpec, action: ContextCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    match action {
        ContextCommand::Rollover(args) => {
            let workspace = match args.workspace {
                Some(ws) => ws,
                None => std::env::current_dir()?,
            };
            let traces = OutOfBandTraceStore::open_isolated(&spec.traces_dir, Some(&workspace))?;
            let journal = traces.journal_for(&args.session)?;

            let mut tracker = ContextMeterTracker::new(
                &args.session,
                args.window_tokens,
                Some(loaded.config.memory.rollover_fallback_tokens),
            );
            tracker.turn = args.turn.saturating_sub(1);
            let meter = tracker.record_turn(
                args.input_tokens,
                args.output_tokens,
                args.cache_read_tokens,
            );

            let working_ctx = WorkingContext {
                session_id: args.session,
                goal: args.goal,
                verified_facts: args.facts,
                active_decisions: args.decisions,
                open_questions: Vec::new(),
                next_steps: args.next_steps,
                active_artifacts: Vec::new(),
                updated_at: Utc::now(),
            };

            let handoff = perform_context_rollover(
                &workspace,
                &journal,
                working_ctx,
                args.new_session,
                args.reason.into(),
                meter,
            )?;

            if json {
                println!("{}", serde_json::to_string_pretty(&handoff)?);
            } else {
                println!("{}", handoff.handoff_markdown);
            }
        }
        ContextCommand::Meter {
            session,
            turn,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            window_tokens,
        } => {
            let meter = if let (Some(sid), None) = (&session, input_tokens) {
                let traces = OutOfBandTraceStore::open_isolated(&spec.traces_dir, None)?;
                let summary = traces.inspect_session(sid)?;
                summary.latest_meter.unwrap_or(ContextMeter {
                    session_id: sid.clone(),
                    turn: turn.unwrap_or(0),
                    input_tokens: 0,
                    output_tokens: output_tokens.unwrap_or(0),
                    cache_read_tokens: cache_read_tokens.unwrap_or(0),
                    context_window_tokens: window_tokens,
                    rollover_recommended: false,
                })
            } else {
                let mut tracker = ContextMeterTracker::new(
                    session.unwrap_or_else(|| "active".to_string()),
                    window_tokens,
                    Some(loaded.config.memory.rollover_fallback_tokens),
                );
                let target_turn = turn.unwrap_or(1);
                tracker.turn = target_turn.saturating_sub(1);
                tracker.record_turn(
                    input_tokens.unwrap_or(0),
                    output_tokens.unwrap_or(0),
                    cache_read_tokens.unwrap_or(0),
                )
            };

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "meter": meter,
                        "line": meter.format_meter_line(),
                    }))?
                );
            } else {
                println!("{}", meter.format_meter_line());
            }
        }
        ContextCommand::Inspect { session, workspace } => {
            let traces =
                OutOfBandTraceStore::open_isolated(&spec.traces_dir, workspace.as_deref())?;
            let summary = traces.inspect_session(&session)?;
            let trust_gate = DirectoryTrustGate::load(trusted_dirs_file_for(spec))?;
            let workspace_trusted = workspace.as_ref().map(|w| trust_gate.is_trusted(w));
            let working_context_exists = workspace
                .as_ref()
                .map(|w| WorkingContext::file_path(w).exists());

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "trace": summary,
                        "workspace_trusted": workspace_trusted,
                        "working_context_exists": working_context_exists,
                    }))?
                );
            } else {
                println!("Context Inspection (session: {})", summary.session_id);
                println!("  trace_dir              : {}", summary.trace_dir.display());
                println!("  unique_blobs           : {}", summary.unique_blobs);
                println!("  total_requests         : {}", summary.total_requests);
                println!("  journal_entries        : {}", summary.journal_entries);
                if let Some(m) = &summary.latest_meter {
                    println!("  latest_meter           : {}", m.format_meter_line());
                }
                if let Some(t) = workspace_trusted {
                    println!("  workspace_trusted      : {t}");
                }
                if let Some(wc) = working_context_exists {
                    println!("  working_context_exists : {wc}");
                }
            }
        }
    }
    Ok(())
}
