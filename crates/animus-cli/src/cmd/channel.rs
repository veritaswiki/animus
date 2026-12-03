//! `animus channel` (`channel-spec`) subcommand.

use animus_core::profile::channel_env_snapshot;
use animus_protocol::ChannelSpec;
use anyhow::Result;

pub fn run(spec: &ChannelSpec, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(spec)?);
        return Ok(());
    }
    let (env_ch, env_dir) = channel_env_snapshot();
    println!("Animus Channel Isolation Spec ({})", spec.channel);
    println!(
        "  ANIMUS_CHANNEL      : {}",
        env_ch.as_deref().unwrap_or("<unset -> stable>")
    );
    println!(
        "  ANIMUS_PROFILE_DIR  : {}",
        env_dir.as_deref().unwrap_or("<default>")
    );
    println!("  profile_dir         : {}", spec.profile_dir.display());
    println!("  config_file         : {}", spec.config_file.display());
    println!("  gemini_dir          : {}", spec.gemini_dir.display());
    println!("  app_data_dir        : {}", spec.app_data_dir);
    println!("  daemon_uds          : {}", spec.uds_socket_path.display());
    println!(
        "  mcp_uds             : {}",
        spec.mcp_uds_socket_path.display()
    );
    println!("  http_bind_addr      : {}", spec.http_bind_addr);
    println!("  macos_bundle_id     : {}", spec.macos_bundle_id);
    println!("  macos_app_name      : {}", spec.macos_app_name);
    println!("  systemd_service     : {}", spec.systemd_service);
    println!("  launchd_plist       : {}", spec.launchd_plist);
    println!("  daemon_binary_name  : {}", spec.daemon_binary_name);
    Ok(())
}
