use animus_protocol::Channel;
use anyhow::Result;
use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "animus-hook",
    version,
    about = "Low-latency ACP hook thin client (PreInvocation / PreToolUse / PostToolUse / Stop)"
)]
struct Args {
    /// Hook event name (e.g., PreInvocation, PreToolUse, PostToolUse, Stop).
    #[arg(long, default_value = "PreInvocation")]
    event: String,

    /// Explicit channel ("dev" or "stable").
    #[arg(long)]
    channel: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let channel = match args.channel {
        Some(raw) => Channel::parse(&raw)?,
        None => Channel::from_env()?,
    };

    // Stage 2 will forward hook stdin over the channel's 0600 UDS socket to animus-daemon.
    let response = serde_json::json!({
        "status": "ok",
        "event": args.event,
        "channel": channel.as_str(),
    });
    println!("{response}");
    Ok(())
}
