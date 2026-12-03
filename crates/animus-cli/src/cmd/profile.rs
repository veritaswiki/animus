//! `animus init-profile` subcommand.

use animus_core::profile::init_profile;
use animus_protocol::ChannelSpec;
use anyhow::Result;

pub fn run_init_profile(spec: &ChannelSpec, force: bool, json: bool) -> Result<()> {
    let report = init_profile(spec, force)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Initialized isolated '{}' profile at {}",
            report.channel,
            report.profile_dir.display()
        );
        println!(
            "  config.toml : {} ({})",
            report.config_file.display(),
            if report.created_config {
                "written, mode 0600"
            } else {
                "existing preserved, mode 0600"
            }
        );
        if let Some(backup) = &report.backup_config_path {
            println!("  backup      : {}", backup.display());
        }
        println!(
            "  vault.toml  : {} (mode 0600)",
            report.vault_file.display()
        );
    }
    Ok(())
}
