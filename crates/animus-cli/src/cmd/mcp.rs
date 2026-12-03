//! `animus mcp` subcommand (zero-schema-tax Data-Plane MCP gateway over `0600` UDS).

use std::path::PathBuf;
use std::sync::Arc;

use animus_core::mcp_gateway::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};
#[cfg(unix)]
use animus_core::mcp_gateway::{McpUdsClient, McpUdsServer};
use animus_core::profile::{artifacts_dir_for, load_profile_or_default, mcp_servers_file_for};
use animus_protocol::ChannelSpec;
use anyhow::{bail, Context, Result};
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// List registered Data-Plane MCP servers without loading full tool schemas.
    List {
        /// Inspect `<profile_dir>/mcp_servers.toml` locally without connecting to UDS.
        #[arg(long)]
        local: bool,
    },
    /// Lazily fetch tool schema(s) for a specific server on demand.
    Tools {
        server: String,
        tool: Option<String>,
        #[arg(long)]
        local: bool,
    },
    /// Execute a Data-Plane MCP tool (spilling oversized outputs to `.animus/outputs/` before middle truncation).
    Call {
        server: String,
        tool: String,
        /// JSON object string passed as tool arguments.
        #[arg(long, default_value = "{}")]
        args: String,
        #[arg(long, default_value_t = 1)]
        turn: u32,
        #[arg(long, default_value_t = 1)]
        call_idx: u32,
        /// Optional workspace directory where `.animus/outputs/` spill files are stored.
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        local: bool,
    },
    /// Start the `0600` UDS Data-Plane MCP gateway daemon for the active channel.
    Serve,
}

pub async fn run(spec: &ChannelSpec, action: McpCommand, json: bool) -> Result<()> {
    let loaded = load_profile_or_default(spec)?;
    let truncate_chars = loaded.config.mcp.data_plane_truncate_chars;
    let idle_ttl_secs = loaded.config.mcp.data_plane_idle_ttl_secs;

    match action {
        McpCommand::Serve => {
            #[cfg(unix)]
            {
                let registry = Arc::new(McpGatewayRegistry::new(
                    truncate_chars,
                    idle_ttl_secs,
                    artifacts_dir_for(spec),
                ));
                let loaded_count = registry
                    .load_servers_toml(mcp_servers_file_for(spec))
                    .await?;
                let server = McpUdsServer::bind(&spec.mcp_uds_socket_path, registry)?;
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "listening",
                            "socket": spec.mcp_uds_socket_path,
                            "servers": loaded_count,
                        })
                    );
                } else {
                    println!(
                        "Data-Plane MCP gateway listening on {} (mode 0600, {} server(s))",
                        spec.mcp_uds_socket_path.display(),
                        loaded_count
                    );
                }
                let (tx, rx) = tokio::sync::watch::channel(false);
                tokio::spawn(async move {
                    let _ = tokio::signal::ctrl_c().await;
                    let _ = tx.send(true);
                });
                server.serve_until(rx).await?;
                Ok(())
            }
            #[cfg(not(unix))]
            {
                bail!("UDS Data-Plane MCP server is only supported on Unix targets");
            }
        }
        McpCommand::List { local } => {
            let resp = dispatch_mcp(
                spec,
                McpGatewayRequest::ListServers,
                local,
                truncate_chars,
                idle_ttl_secs,
            )
            .await?;
            print_mcp_response(&resp, json)
        }
        McpCommand::Tools {
            server,
            tool,
            local,
        } => {
            let resp = dispatch_mcp(
                spec,
                McpGatewayRequest::ListTools {
                    server,
                    tool_name: tool,
                },
                local,
                truncate_chars,
                idle_ttl_secs,
            )
            .await?;
            print_mcp_response(&resp, json)
        }
        McpCommand::Call {
            server,
            tool,
            args,
            turn,
            call_idx,
            workspace,
            local,
        } => {
            let arguments: serde_json::Value =
                serde_json::from_str(&args).context("--args must be valid JSON")?;
            let resp = dispatch_mcp(
                spec,
                McpGatewayRequest::CallTool {
                    server,
                    tool,
                    arguments,
                    turn,
                    call_idx,
                    workspace_dir: workspace,
                },
                local,
                truncate_chars,
                idle_ttl_secs,
            )
            .await?;
            print_mcp_response(&resp, json)
        }
    }
}

async fn dispatch_mcp(
    spec: &ChannelSpec,
    req: McpGatewayRequest,
    force_local: bool,
    truncate_chars: usize,
    idle_ttl_secs: u64,
) -> Result<McpGatewayResponse> {
    #[cfg(unix)]
    if !force_local && spec.mcp_uds_socket_path.exists() {
        let client = McpUdsClient::new(&spec.mcp_uds_socket_path);
        return Ok(client.request(&req).await?);
    }

    let registry = McpGatewayRegistry::new(truncate_chars, idle_ttl_secs, artifacts_dir_for(spec));
    let _ = registry
        .load_servers_toml(mcp_servers_file_for(spec))
        .await?;
    Ok(registry.handle_request(req).await)
}

fn print_mcp_response(resp: &McpGatewayResponse, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(resp)?);
        if matches!(resp, McpGatewayResponse::Error { .. }) {
            bail!("MCP gateway returned an error");
        }
        return Ok(());
    }
    match resp {
        McpGatewayResponse::Health {
            registered_servers,
            truncate_chars,
            idle_ttl_secs,
        } => {
            println!(
                "MCP Gateway healthy: servers={registered_servers} truncate_chars={truncate_chars} idle_ttl={idle_ttl_secs}s"
            );
        }
        McpGatewayResponse::Servers { servers } => {
            if servers.is_empty() {
                println!("No Data-Plane MCP servers registered.");
            } else {
                for s in servers {
                    println!(
                        "  {} ({}, {} tools) — {}",
                        s.name, s.kind, s.tool_count, s.description
                    );
                }
            }
        }
        McpGatewayResponse::Tools { server, tools } => {
            println!("Tools on '{server}':");
            for t in tools {
                println!("  {} — {}", t.name, t.description);
                println!("    schema: {}", serde_json::to_string(&t.input_schema)?);
            }
        }
        McpGatewayResponse::ToolResult {
            ok,
            content,
            truncated,
            artifact_path,
            total_chars,
            ..
        } => {
            println!("{content}");
            if *truncated {
                if let Some(p) = artifact_path {
                    eprintln!(
                        "[animus-mcp] truncated from {total_chars} chars; full output saved to {}",
                        p.display()
                    );
                }
            }
            if !ok {
                bail!("tool execution returned non-zero status");
            }
        }
        McpGatewayResponse::Error { code, message } => {
            bail!("MCP error [{code}]: {message}");
        }
    }
    Ok(())
}
