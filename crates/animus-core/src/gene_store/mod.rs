//! Harness² `c1..c8` Content-Addressable Store (CAS) atomic gene tree, static validator,
//! `autotrigger` matcher, `<= 3 KB` always-on hot compiler with one-in-one-out conservation guard,
//! and one-click atomic rollback.
//!
//! Architectural invariant: *"The whole tree is carried, never a summary."*

mod store;
mod types;
mod validation;

#[cfg(test)]
mod gene_store_test;

pub use store::GeneStore;
pub use types::{
    AutoTriggerContext, CompiledPromptView, GeneAsset, GeneCommitPolicy, GeneHistoryEntry,
    GeneManifestEntry, GeneRollbackResult, GeneTreeManifest, SkillIndexRef,
};
pub use validation::{match_autotriggers, validate_gene_assets};
