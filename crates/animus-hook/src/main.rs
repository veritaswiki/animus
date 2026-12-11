#![forbid(unsafe_code)]

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use animus_hook::{
    dispatch_hook, resolve_hook_channel_spec, serve_uds, SidecarPolicyConfig, UdsServerConfig,
    DEFAULT_UDS_TIMEOUT_MS, MAX_HOOK_STDIN_BYTES, MAX_UDS_FRAME_BYTES,
};
use animus_protocol::hook::{generate_antigravity_hooks_json, HookEvent, HookOutput};
use animus_protocol::kguard::{DENY_MALFORMED_INPUT, DENY_OVERSIZED_INPUT};
use animus_protocol::Channel;
use anyhow::{anyhow, Result};
use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "animus-hook",
    version,
    about = "Ultra-low-latency ACP lifecycle hook thin client and UDS sidecar"
)]
struct Args {
    #[arg(value_name = "EVENT")]
    positional_event: Option<String>,
    #[arg(long)]
    event: Option<String>,
    #[arg(long)]
    channel: Option<String>,
    #[arg(long)]
    profile_dir: Option<String>,
    #[arg(long)]
    socket: Option<PathBuf>,
    #[arg(long, default_value_t = DEFAULT_UDS_TIMEOUT_MS)]
    timeout_ms: u64,
    #[arg(long, default_value_t = MAX_UDS_FRAME_BYTES)]
    max_frame_bytes: usize,
    #[arg(long)]
    print_hooks_json: bool,
}

fn resolve_socket_path(
    socket: Option<PathBuf>,
    ch: Option<&str>,
    dir: Option<&str>,
) -> Result<PathBuf> {
    if let Some(sock) = socket {
        return Ok(sock);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME environment variable must be set"))?;
    let spec = resolve_hook_channel_spec(&home, ch, dir).map_err(|e| anyhow!(e))?;
    Ok(spec.uds_socket_path)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let channel = match args.channel.as_deref() {
        Some(raw) => Channel::parse(raw)?,
        None => Channel::from_env()?,
    };
    if args.print_hooks_json {
        let cfg = generate_antigravity_hooks_json("animus-hook", channel);
        println!("{}", serde_json::to_string_pretty(&cfg)?);
        return Ok(());
    }
    let socket_path = resolve_socket_path(
        args.socket,
        args.channel.as_deref(),
        args.profile_dir.as_deref(),
    )?;
    if args.positional_event.as_deref() == Some("serve") {
        let cfg = UdsServerConfig {
            max_frame_bytes: args.max_frame_bytes.clamp(1024, MAX_UDS_FRAME_BYTES),
            io_timeout: Duration::from_millis(args.timeout_ms),
            policy: SidecarPolicyConfig::default(),
        };
        return serve_uds(&socket_path, cfg).map_err(|e| anyhow!(e));
    }
    let raw_event = args
        .positional_event
        .or(args.event)
        .unwrap_or_else(|| "pre-invocation".into());
    let event = HookEvent::parse(&raw_event).ok_or_else(|| {
        anyhow!("unsupported hook event '{raw_event}'; expected session-start, pre-invocation, pre-tool-use, post-tool-use, post-invocation, stop, or serve")
    })?;
    let mut raw_stdin = Vec::new();
    let read_ok = std::io::stdin()
        .take((MAX_HOOK_STDIN_BYTES + 1) as u64)
        .read_to_end(&mut raw_stdin)
        .is_ok();
    let response = if !read_ok {
        HookOutput::deny(format!(
            "{DENY_MALFORMED_INPUT}: failed to read hook stdin stream"
        ))
        .to_json_value()
    } else if raw_stdin.len() > MAX_HOOK_STDIN_BYTES {
        HookOutput::deny(format!(
            "{DENY_OVERSIZED_INPUT}: hook stdin exceeded {MAX_HOOK_STDIN_BYTES} bytes"
        ))
        .to_json_value()
    } else {
        match String::from_utf8(raw_stdin) {
            Ok(s) => dispatch_hook(
                event,
                &socket_path,
                Duration::from_millis(args.timeout_ms),
                &s,
            ),
            Err(_) => HookOutput::deny(format!(
                "{DENY_MALFORMED_INPUT}: hook stdin is not valid UTF-8"
            ))
            .to_json_value(),
        }
    };
    println!("{response}");
    Ok(())
}
