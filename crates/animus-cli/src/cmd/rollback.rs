//! `animus rollback` subcommand delegating atomically to [`CoreRuntime::rollback_atomic`].

use animus_core::profile::load_profile_or_default;
use animus_core::CoreRuntime;
use animus_protocol::ChannelSpec;
use anyhow::Result;

pub fn run(
    spec: &ChannelSpec,
    target_hash: Option<&str>,
    config_only: bool,
    genes_only: bool,
    json: bool,
) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let runtime = CoreRuntime::from_parts(loaded.spec, loaded.config)?;
    let report = runtime.rollback_atomic(target_hash, None, config_only, genes_only)?;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("Rollback complete for channel '{}':", report.channel);
        if let Some(g) = &report.gene_rollback {
            println!(
                "  genes  : {} -> {} ({} verified blobs)",
                super::safe_prefix(&g.previous_hash, 12),
                super::safe_prefix(&g.restored_hash, 12),
                g.verified_blobs
            );
        } else if let Some(msg) = &report.gene_skipped_reason {
            println!("  genes  : skipped ({msg})");
        }
        if let Some(cfg) = &report.config_restored_from {
            println!("  config : restored from {}", cfg.display());
        } else if let Some(msg) = &report.config_skipped_reason {
            println!("  config : skipped ({msg})");
        }
    }

    Ok(())
}
