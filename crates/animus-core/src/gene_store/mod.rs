mod io;
mod store;
mod types;
mod validation;

#[cfg(test)]
mod gene_store_test;
#[cfg(test)]
mod store_test;

pub use store::GeneStore;
pub use types::{
    AutoTriggerContext, CompiledPromptView, GeneAsset, GeneCommitPolicy, GeneHistoryEntry,
    GeneManifestEntry, GeneRollbackResult, GeneTreeManifest, SkillIndexRef,
};
pub use validation::{match_autotriggers, validate_gene_assets};
