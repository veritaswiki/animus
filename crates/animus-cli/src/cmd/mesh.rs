//! `animus mesh` subcommand for cross-host multi-ACP Agent Mesh discovery and dispatch.

use std::collections::BTreeMap;

use animus_protocol::{
    AcpProviderKind, ChannelSpec, MeshAgentsResponse, MeshControlAction, MeshDispatchRequest,
    MeshDispatchResponse, MeshHostsResponse,
};
use anyhow::Result;
use clap::{Args, Subcommand};

use crate::cmd::daemon_client::DaemonControlClient;

#[derive(Debug, Args)]
pub struct MeshDispatchArgs {
    /// Target Mesh host identifier (e.g. `local` or remote host ID).
    #[arg(long)]
    pub host: String,
    /// Target ACP provider (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`).
    #[arg(long, default_value = "antigravity")]
    pub provider: String,
    /// Interactive control verb (`prompt`, `steer`, `interrupt`, `fork`, `attach`, `cancel`).
    #[arg(long, default_value = "prompt")]
    pub action: String,
    /// Prompt or steering instruction text.
    #[arg(long)]
    pub prompt: Option<String>,
    /// Optional existing session ID to steer, interrupt, fork, attach, or cancel.
    #[arg(long)]
    pub session: Option<String>,
    /// Optional explicit target agent descriptor ID.
    #[arg(long)]
    pub target_agent: Option<String>,
    /// Optional working directory for the dispatched command.
    #[arg(long)]
    pub cwd: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum MeshCommand {
    /// List local and connected remote Animus Mesh hosts with discovered ACP agents.
    Hosts,
    /// List discoverable ACP agents on a specific Mesh host.
    Agents {
        /// Target Mesh host identifier.
        host_id: String,
    },
    /// Dispatch a prompt or interactive control verb to an ACP agent on a Mesh host.
    Dispatch(MeshDispatchArgs),
}

pub async fn run(spec: &ChannelSpec, action: MeshCommand, json: bool) -> Result<()> {
    let client = DaemonControlClient::from_spec(spec)?;

    match action {
        MeshCommand::Hosts => {
            let resp: MeshHostsResponse = client.get_json("/api/v1/mesh/hosts").await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "Animus Mesh Hosts (local={}, online={}/{}, total_agents={}):",
                    resp.local_host_id,
                    resp.online_hosts,
                    resp.hosts.len(),
                    resp.total_agents
                );
                for host in &resp.hosts {
                    println!(
                        "  {} ({}) [{:?}, {}] online={} agents={} sessions={}",
                        host.host_id,
                        host.hostname,
                        host.transport,
                        host.channel,
                        host.online,
                        host.agents.len(),
                        host.active_session_count
                    );
                }
            }
        }
        MeshCommand::Agents { host_id } => {
            let path = format!("/api/v1/mesh/hosts/{host_id}/agents");
            let resp: MeshAgentsResponse = client.get_json(&path).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "ACP Agents on host '{}' ({}):",
                    resp.host_id,
                    resp.agents.len()
                );
                for a in &resp.agents {
                    println!(
                        "  {} [{}] status={:?} available={} sessions={} v{}",
                        a.agent_id, a.provider, a.status, a.available, a.active_sessions, a.version
                    );
                }
            }
        }
        MeshCommand::Dispatch(args) => {
            let target_provider = AcpProviderKind::parse(&args.provider)?;
            let control_action = MeshControlAction::parse(&args.action)?;
            let req = MeshDispatchRequest {
                target_host_id: args.host,
                target_provider,
                target_agent_id: args.target_agent,
                session_id: args.session,
                action: control_action,
                prompt: args.prompt,
                cwd: args.cwd,
                metadata: BTreeMap::new(),
            };
            let resp: MeshDispatchResponse =
                client.post_json("/api/v1/mesh/dispatch", &req).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!(
                    "Dispatch {} -> host={} agent={} ({}) session={} status={:?} ({}ms)",
                    resp.dispatch_id,
                    resp.host_id,
                    resp.agent_id,
                    resp.provider,
                    resp.session_id,
                    resp.status,
                    resp.latency_ms
                );
                if let Some(ref reply) = resp.reply {
                    println!("{reply}");
                }
                if let Some(ref err) = resp.error {
                    println!("ERROR: {err}");
                }
            }
        }
    }

    Ok(())
}
