#![forbid(unsafe_code)]

mod output;
mod rollover;
mod skills;
mod trace_store;
mod working_context;

#[cfg(test)]
mod context_test;
#[cfg(test)]
mod working_context_test;

pub use animus_protocol::{
    RolloverReason, DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD, SHORT_TASK_TURN_PROTECTION,
};
pub use output::{spill_and_truncate_output, truncate_middle, ContextMeterTracker, SpilledOutput};
pub use rollover::{
    evaluate_rollover_recommendation, perform_context_rollover, HumanJournal, JournalAuthor,
    JournalEntry, JournalEntryKind, RolloverHandoff,
};
pub use skills::{
    compile_skill_index, parse_skill_front_matter, read_skill_section, scan_trusted_skills,
    CompiledSkillIndex, DirectoryTrustGate, SkillFrontMatter, MAX_SKILL_FILE_BYTES,
};
pub use trace_store::{
    OutOfBandTraceStore, SessionTraceSummary, TraceBlobRecord, TraceRequestRecord,
};
pub use working_context::{WorkingContext, MAX_WORKING_CONTEXT_BYTES};
