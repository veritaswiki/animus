#![forbid(unsafe_code)]

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use animus_hook::{dispatch_hook, resolve_hook_channel_spec, DEFAULT_UDS_TIMEOUT_MS};
use animus_protocol::hook::{generate_antigravity_hooks_json, HookEvent};
use animus_protocol::Channel;
use anyhow::{anyhow, Result};
use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "animus-hook",
    version,
    about = "Ultra-low-latency ACP lifecycle hook thin client (UDS fail-safe)"
)]
struct Args {
    /// Positional hook event name (session-start, pre-invocation, pre-tool-use, post-tool-use, post-invocation, stop).
    #[arg(value_name = "EVENT")]
    positional_event: Option<String>,

    /// Explicit hook event flag (e.g. --event pre-tool-use or --event Stop).
    #[arg(long)]
    event: Option<String>,

    /// Explicit channel ("dev" or "stable"). Falls back to ANIMUS_CHANNEL or "stable".
    #[arg(long)]
    channel: Option<String>,

    /// Explicit out-of-repo profile directory override (validated against opposite channel and git repos).
    #[arg(long)]
    profile_dir: Option<String>,

    /// Explicit UDS socket path override (defaults to channel's 0600 animus-daemon.sock).
    #[arg(long)]
    socket: Option<PathBuf>,

    /// Short UDS IPC timeout in milliseconds before fail-safe exit.
    #[arg(long, default_value_t = DEFAULT_UDS_TIMEOUT_MS)]
    timeout_ms: u64,

    /// Print a ready-to-use Antigravity hooks.json configuration and exit.
    #[arg(long)]
    print_hooks_json: bool,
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

    let raw_event = args
        .positional_event
        .or(args.event)
        .unwrap_or_else(|| "pre-invocation".to_string());
    let event = HookEvent::parse(&raw_event).ok_or_else(|| {
        anyhow!(
            "unsupported hook event '{raw_event}'; expected one of: session-start, pre-invocation, pre-tool-use, post-tool-use, post-invocation, stop"
        )
    })?;

    let socket_path = match args.socket {
        Some(sock) => sock,
        None => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or_else(|| anyhow!("HOME environment variable must be set"))?;
            let spec = resolve_hook_channel_spec(
                &home,
                args.channel.as_deref(),
                args.profile_dir.as_deref(),
            )
            .map_err(|e| anyhow!(e))?;
            spec.uds_socket_path
        }
    };

    let mut stdin_buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut stdin_buf);

    let response = dispatch_hook(
        event,
        &socket_path,
        Duration::from_millis(args.timeout_ms),
        &stdin_buf,
    );

    println!("{response}");
    Ok(())
}
