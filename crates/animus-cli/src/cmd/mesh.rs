use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::time::{Duration, Instant};

use animus_core::fs_util::write_private_file;
use animus_core::profile::{init_profile, load_profile_or_default};
use animus_daemon::crypto::{
    decode_verifying_key_b64url, verify_agent_card_signature, DeviceIdentity,
};
use animus_protocol::a2a::{AgentCard, AGENT_CARD_WELL_KNOWN_PATH};
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AcpProviderKind, ChannelSpec, MeshAgentsResponse, MeshControlAction, MeshDispatchRequest,
    MeshDispatchResponse, MeshHostsResponse, ProfileConfig,
};
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};

use crate::cmd::daemon_client::DaemonControlClient;

const MAX_CONFIG_FILE_BYTES: usize = 1024 * 1024;
const MAX_PEER_PING_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const PEER_PING_CONNECT_TIMEOUT_SECS: u64 = 5;
const PEER_PING_REQUEST_TIMEOUT_SECS: u64 = 10;

#[derive(Debug, Args)]
pub struct MeshDispatchArgs {
    #[arg(long)]
    pub host: String,
    #[arg(long, default_value = "antigravity")]
    pub provider: String,
    #[arg(long, default_value = "prompt")]
    pub action: String,
    #[arg(long)]
    pub prompt: Option<String>,
    #[arg(long)]
    pub session: Option<String>,
    #[arg(long)]
    pub target_agent: Option<String>,
    #[arg(long)]
    pub cwd: Option<String>,
}

#[derive(Debug, Args)]
pub struct PeerPairArgs {
    #[arg(long)]
    pub endpoint: Option<String>,
}

#[derive(Debug, Args)]
pub struct PeerAddArgs {
    #[arg(long)]
    pub id: String,
    #[arg(long)]
    pub endpoint: String,
    #[arg(long)]
    pub pubkey: String,
    #[arg(long, default_value = "mesh,noema")]
    pub capabilities: String,
}

#[derive(Debug, Args)]
pub struct PeerPingArgs {
    pub target: String,
    #[arg(long)]
    pub pubkey: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum PeerCommand {
    Pair(PeerPairArgs),
    Add(PeerAddArgs),
    List,
    Ping(PeerPingArgs),
}

#[derive(Debug, Subcommand)]
pub enum MeshCommand {
    Hosts,
    Agents {
        host_id: String,
    },
    Dispatch(MeshDispatchArgs),
    Peer {
        #[command(subcommand)]
        action: PeerCommand,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticPeerEntry {
    pub id: String,
    pub endpoint: String,
    pub pubkey_b64: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerPairOutput {
    pub id: String,
    pub pubkey_b64: String,
    pub fingerprint: String,
    pub endpoint: String,
    pub add_command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerListEntryOutput {
    pub id: String,
    pub endpoint: String,
    pub pubkey_b64: String,
    pub fingerprint: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerPingOutput {
    pub target: String,
    pub endpoint: String,
    pub reachable: bool,
    pub rtt_ms: u64,
    pub probe_path: String,
    pub http_status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_verified: Option<bool>,
}

pub async fn run(spec: &ChannelSpec, action: MeshCommand, json: bool) -> Result<()> {
    if let MeshCommand::Peer { action: peer_cmd } = action {
        return run_peer_command(spec, peer_cmd, json).await;
    }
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
                for h in &resp.hosts {
                    println!(
                        "  {} ({}) [{:?}, {}] online={} agents={} sessions={}",
                        h.host_id,
                        h.hostname,
                        h.transport,
                        h.channel,
                        h.online,
                        h.agents.len(),
                        h.active_session_count
                    );
                }
            }
        }
        MeshCommand::Agents { host_id } => {
            let resp: MeshAgentsResponse = client
                .get_json(&format!("/api/v1/mesh/hosts/{host_id}/agents"))
                .await?;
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
            let req = MeshDispatchRequest {
                target_host_id: args.host,
                target_provider: AcpProviderKind::parse(&args.provider)?,
                target_agent_id: args.target_agent,
                session_id: args.session,
                action: MeshControlAction::parse(&args.action)?,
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
        MeshCommand::Peer { .. } => {}
    }
    Ok(())
}

async fn run_peer_command(spec: &ChannelSpec, action: PeerCommand, json: bool) -> Result<()> {
    match action {
        PeerCommand::Pair(args) => {
            let out = build_peer_pair_output(spec, args.endpoint.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "Local Peer Pairing Credentials (public-only):\n  id: {}\n  pubkey_b64: {}\n  fingerprint: {}\n  endpoint: {}\n  add: {}",
                    out.id, out.pubkey_b64, out.fingerprint, out.endpoint, out.add_command
                );
            }
        }
        PeerCommand::Add(args) => {
            let e = add_static_peer_to_profile(spec, &args)?;
            let out = to_list_entry(e);
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "Saved static peer '{}' -> {} [{}] (fp={})",
                    out.id,
                    out.endpoint,
                    out.capabilities.join(","),
                    short_fp(&out.fingerprint)
                );
            }
        }
        PeerCommand::List => {
            let entries: Vec<PeerListEntryOutput> = list_static_peers(spec)?
                .into_iter()
                .map(to_list_entry)
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else if entries.is_empty() {
                println!(
                    "No static peers configured in {}",
                    spec.config_file.display()
                );
            } else {
                println!("Configured Static Peers ({}):", entries.len());
                for p in &entries {
                    println!(
                        "  {} -> {} caps=[{}] fp={}",
                        p.id,
                        p.endpoint,
                        p.capabilities.join(","),
                        short_fp(&p.fingerprint)
                    );
                }
            }
        }
        PeerCommand::Ping(args) => {
            let out = ping_peer(spec, &args).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                let sig = match out.signature_verified {
                    Some(true) => "verified",
                    Some(false) => "MISMATCH",
                    None => "unpinned",
                };
                println!(
                    "Peer '{}' ({}) reachable={} rtt={}ms http={} probe={} sig={} fp={}",
                    out.target,
                    out.endpoint,
                    out.reachable,
                    out.rtt_ms,
                    out.http_status,
                    out.probe_path,
                    sig,
                    out.expected_fingerprint
                        .as_deref()
                        .map(short_fp)
                        .unwrap_or("-")
                );
            }
        }
    }
    Ok(())
}

fn to_list_entry(p: StaticPeerEntry) -> PeerListEntryOutput {
    let fingerprint = decode_verifying_key_b64url(&p.pubkey_b64)
        .map(|vk| sha256_hex(&vk.to_bytes()))
        .unwrap_or_default();
    PeerListEntryOutput {
        id: p.id,
        endpoint: p.endpoint,
        pubkey_b64: p.pubkey_b64,
        fingerprint,
        capabilities: p.capabilities,
    }
}

pub fn build_peer_pair_output(
    spec: &ChannelSpec,
    endpoint_override: Option<&str>,
) -> Result<PeerPairOutput> {
    let loaded = load_profile_or_default(spec)?;
    let identity = DeviceIdentity::load_or_generate(&spec.profile_dir, spec.channel)
        .context("failed to load or generate local Ed25519 identity")?;
    let pubkey_b64 = identity.public_key_b64url();
    let fingerprint = sha256_hex(&identity.verifying_key().to_bytes());
    let id = identity.key_id().to_string();
    let endpoint = match endpoint_override.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => validate_peer_endpoint(raw)?,
        None => format!("http://{}", loaded.config.daemon.bind_addr),
    };
    let add_command = format!(
        "animus mesh peer add --id {id} --endpoint {endpoint} --pubkey {pubkey_b64} --capabilities mesh,noema"
    );
    Ok(PeerPairOutput {
        id,
        pubkey_b64,
        fingerprint,
        endpoint,
        add_command,
    })
}

pub fn add_static_peer_to_profile(
    spec: &ChannelSpec,
    args: &PeerAddArgs,
) -> Result<StaticPeerEntry> {
    let entry = StaticPeerEntry {
        id: validate_peer_id(&args.id)?,
        endpoint: validate_peer_endpoint(&args.endpoint)?,
        pubkey_b64: validate_peer_pubkey(&args.pubkey)?.0,
        capabilities: parse_capabilities(&args.capabilities)?,
    };
    reject_symlink_path(&spec.config_file)?;
    if !spec.config_file.exists() {
        init_profile(spec, false)?;
    }
    let existing = read_bounded_config_text(&spec.config_file)?;
    let updated = upsert_peer_in_toml(&existing, &entry)?;
    ProfileConfig::parse_toml(&updated)
        .context("updated config.toml failed ProfileConfig validation")?;
    write_private_file(&spec.config_file, &updated)?;
    Ok(entry)
}

pub fn list_static_peers(spec: &ChannelSpec) -> Result<Vec<StaticPeerEntry>> {
    reject_symlink_path(&spec.config_file)?;
    if !spec.config_file.exists() {
        return Ok(Vec::new());
    }
    Ok(parse_peers_from_toml(&read_bounded_config_text(
        &spec.config_file,
    )?))
}

pub async fn ping_peer(spec: &ChannelSpec, args: &PeerPingArgs) -> Result<PeerPingOutput> {
    let peers = list_static_peers(spec)?;
    let matched = peers.iter().find(|p| p.id == args.target.trim());
    let endpoint = validate_peer_endpoint(
        matched
            .map(|p| p.endpoint.as_str())
            .unwrap_or_else(|| args.target.trim()),
    )?;
    let expected_vk = match args
        .pubkey
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| matched.map(|p| p.pubkey_b64.as_str()))
    {
        Some(pk) => {
            let (norm, fp) = validate_peer_pubkey(pk)?;
            Some((decode_verifying_key_b64url(&norm)?, fp))
        }
        None => None,
    };

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(PEER_PING_CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(PEER_PING_REQUEST_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .context("failed to build peer ping HTTP client")?;

    let started = Instant::now();
    if let Ok(resp) = client
        .get(format!("{endpoint}{AGENT_CARD_WELL_KNOWN_PATH}"))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
    {
        let status = resp.status();
        let bytes = read_bounded_peer_body(resp, MAX_PEER_PING_RESPONSE_BYTES).await?;
        if status.is_success() {
            if let Ok(card) = serde_json::from_slice::<AgentCard>(&bytes) {
                let (expected_fingerprint, signature_verified) = match &expected_vk {
                    Some((vk, fp)) => (
                        Some(fp.clone()),
                        Some(verify_agent_card_signature(&card, vk).unwrap_or(false)),
                    ),
                    None => (None, None),
                };
                return Ok(PeerPingOutput {
                    target: args.target.clone(),
                    endpoint,
                    reachable: true,
                    rtt_ms: started.elapsed().as_millis() as u64,
                    probe_path: AGENT_CARD_WELL_KNOWN_PATH.to_string(),
                    http_status: status.as_u16(),
                    agent_name: Some(card.name),
                    agent_version: Some(card.version),
                    expected_fingerprint,
                    signature_verified,
                });
            }
        }
    }

    let health_started = Instant::now();
    let health_resp = client
        .get(format!("{endpoint}/healthz"))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .with_context(|| format!("peer '{endpoint}' unreachable"))?;
    let status = health_resp.status();
    let _ = read_bounded_peer_body(health_resp, MAX_PEER_PING_RESPONSE_BYTES).await?;
    Ok(PeerPingOutput {
        target: args.target.clone(),
        endpoint,
        reachable: status.is_success(),
        rtt_ms: health_started.elapsed().as_millis() as u64,
        probe_path: "/healthz".to_string(),
        http_status: status.as_u16(),
        agent_name: None,
        agent_version: None,
        expected_fingerprint: expected_vk.map(|(_, fp)| fp),
        signature_verified: None,
    })
}

async fn read_bounded_peer_body(mut resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>> {
    if resp
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        bail!("peer HTTP response exceeds maximum allowed size of {max_bytes} bytes");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            bail!("peer HTTP response exceeds maximum allowed size of {max_bytes} bytes");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn validate_peer_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        bail!("peer id must be 1..=128 characters");
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
    {
        bail!("peer id contains invalid characters");
    }
    Ok(trimmed.to_string())
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_link_local() || ip.is_unspecified() || ip == Ipv4Addr::new(100, 100, 100, 200)
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    ip.is_unspecified()
        || (ip.segments()[0] & 0xffc0) == 0xfe80
        || ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
        || ip.to_ipv4_mapped().is_some_and(is_blocked_ipv4)
}

fn validate_peer_endpoint(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(trimmed).context("invalid peer endpoint URL")?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        bail!("peer endpoint URL must not contain credentials or fragments");
    }
    let host = parsed
        .host_str()
        .context("peer endpoint URL must include a host")?;
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty()
        || lower == "metadata.google.internal"
        || lower == "metadata.goog"
        || lower.ends_with(".metadata.google.internal")
        || lower.ends_with(".metadata.goog")
    {
        bail!("blocked metadata or invalid peer host '{host}'");
    }
    let is_loopback = if let Ok(v4) = lower.parse::<Ipv4Addr>() {
        if is_blocked_ipv4(v4) {
            bail!("blocked peer IP address '{v4}'");
        }
        v4 == Ipv4Addr::LOCALHOST
    } else if let Ok(v6) = lower
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<Ipv6Addr>()
    {
        if is_blocked_ipv6(v6) {
            bail!("blocked peer IP address '{v6}'");
        }
        v6 == Ipv6Addr::LOCALHOST
    } else {
        lower == "localhost"
    };
    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" if is_loopback => Ok(trimmed.to_string()),
        "http" => bail!("plaintext http peer endpoint is only allowed for loopback hosts"),
        scheme => bail!("unsupported peer endpoint URL scheme '{scheme}'"),
    }
}

fn validate_peer_pubkey(raw: &str) -> Result<(String, String)> {
    let trimmed = raw.trim();
    let vk = decode_verifying_key_b64url(trimmed)
        .map_err(|e| anyhow::anyhow!("invalid Ed25519 peer pubkey_b64: {e}"))?;
    Ok((trimmed.to_string(), sha256_hex(&vk.to_bytes())))
}

fn parse_capabilities(raw: &str) -> Result<Vec<String>> {
    let mut caps = Vec::new();
    for part in raw.split(',') {
        let cap = part.trim().to_ascii_lowercase();
        if cap.is_empty() {
            continue;
        }
        if cap.len() > 64
            || !cap
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            bail!("invalid peer capability '{cap}'");
        }
        if !caps.contains(&cap) {
            caps.push(cap);
        }
    }
    if caps.is_empty() {
        bail!("at least one peer capability is required");
    }
    Ok(caps)
}

fn short_fp(fp: &str) -> &str {
    if fp.is_empty() {
        "-"
    } else {
        fp.get(..16).unwrap_or(fp)
    }
}

fn reject_symlink_path(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => bail!("refusing symlink config path"),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn read_bounded_config_text(path: &Path) -> Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        bail!("config path must be a regular file");
    }
    if meta.len() > MAX_CONFIG_FILE_BYTES as u64 {
        bail!("config file exceeds {MAX_CONFIG_FILE_BYTES} byte limit");
    }
    Ok(fs::read_to_string(path)?)
}

fn parse_peers_from_toml(raw: &str) -> Vec<StaticPeerEntry> {
    let mut peers = Vec::new();
    let mut in_peer = false;
    let (mut id, mut endpoint, mut pubkey_b64) = (String::new(), String::new(), String::new());
    let mut capabilities = Vec::new();

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if in_peer && !id.is_empty() && !endpoint.is_empty() && !pubkey_b64.is_empty() {
                peers.push(StaticPeerEntry {
                    id: std::mem::take(&mut id),
                    endpoint: std::mem::take(&mut endpoint),
                    pubkey_b64: std::mem::take(&mut pubkey_b64),
                    capabilities: std::mem::take(&mut capabilities),
                });
            } else {
                id.clear();
                endpoint.clear();
                pubkey_b64.clear();
                capabilities.clear();
            }
            in_peer = line == "[[peers]]";
            continue;
        }
        if !in_peer {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "id" => {
                    if let Some(s) = parse_toml_string(v) {
                        id = s;
                    }
                }
                "endpoint" => {
                    if let Some(s) = parse_toml_string(v) {
                        endpoint = s;
                    }
                }
                "pubkey_b64" => {
                    if let Some(s) = parse_toml_string(v) {
                        pubkey_b64 = s;
                    }
                }
                "capabilities" => {
                    if let Ok(arr) = serde_json::from_str::<Vec<String>>(v.trim()) {
                        capabilities = arr;
                    }
                }
                _ => {}
            }
        }
    }
    if in_peer && !id.is_empty() && !endpoint.is_empty() && !pubkey_b64.is_empty() {
        peers.push(StaticPeerEntry {
            id,
            endpoint,
            pubkey_b64,
            capabilities,
        });
    }
    peers
}

fn upsert_peer_in_toml(raw: &str, entry: &StaticPeerEntry) -> Result<String> {
    let mut peers = parse_peers_from_toml(raw);
    if let Some(existing) = peers.iter_mut().find(|p| p.id == entry.id) {
        *existing = entry.clone();
    } else {
        peers.push(entry.clone());
    }
    let mut base_lines = Vec::new();
    let mut skipping = false;
    let mut in_section = false;
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') {
            in_section = true;
            skipping = trimmed == "[[peers]]";
        }
        let is_root_peers_key = !in_section
            && trimmed
                .strip_prefix("peers")
                .is_some_and(|rest| rest.trim_start().starts_with('='));
        if !skipping && !is_root_peers_key {
            base_lines.push(raw_line);
        }
    }
    let mut out = base_lines.join("\n").trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    for (idx, peer) in peers.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "[[peers]]\nid = {}\nendpoint = {}\npubkey_b64 = {}\ncapabilities = {}\n",
            serde_json::to_string(&peer.id)?,
            serde_json::to_string(&peer.endpoint)?,
            serde_json::to_string(&peer.pubkey_b64)?,
            serde_json::to_string(&peer.capabilities)?,
        ));
    }
    Ok(out)
}

fn parse_toml_string(val: &str) -> Option<String> {
    let trimmed = val.trim();
    if trimmed.starts_with('"') {
        serde_json::from_str::<String>(trimmed).ok()
    } else {
        trimmed
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(ToString::to_string)
    }
}

#[cfg(test)]
mod tests {
    use animus_core::profile::{init_profile, read_permissions_mode, FILE_MODE_PRIVATE};
    use animus_protocol::a2a::{AgentCapabilities, AgentCard, AgentInterface, A2A_WIRE_VERSION};
    use animus_protocol::{Channel, ChannelSpec, ANIMUS_VERSION};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn temp_spec() -> (tempfile::TempDir, ChannelSpec) {
        let dir = tempfile::Builder::new()
            .prefix("peercli-")
            .tempdir_in("/tmp")
            .unwrap();
        let spec = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir.path().join(Channel::Dev.profile_dir_name()),
        );
        init_profile(&spec, false).unwrap();
        (dir, spec)
    }

    #[test]
    fn peer_validation_rejects_invalid_inputs() {
        assert!(validate_peer_id("").is_err());
        assert!(validate_peer_id("peer with spaces").is_err());
        assert!(validate_peer_id("peer/slash").is_err());
        assert!(validate_peer_id("peer-alpha_01").is_ok());

        assert!(validate_peer_endpoint("http://example.com").is_err());
        assert!(validate_peer_endpoint("https://user:pass@example.com").is_err());
        assert!(validate_peer_endpoint("https://169.254.169.254").is_err());
        assert!(validate_peer_endpoint("https://metadata.google.internal").is_err());
        assert!(validate_peer_endpoint("http://127.0.0.1:17421").is_ok());
        assert!(validate_peer_endpoint("https://peer.example.com").is_ok());

        assert!(validate_peer_pubkey("not-valid-b64!!!").is_err());
        assert!(validate_peer_pubkey("AAAA").is_err());

        assert!(parse_capabilities("").is_err());
        assert!(parse_capabilities("mesh,bad cap").is_err());
        assert_eq!(
            parse_capabilities("mesh,noema,mesh,approve").unwrap(),
            vec!["mesh", "noema", "approve"]
        );
    }

    #[test]
    fn peer_pair_outputs_public_credentials_without_private_key() {
        let (_dir, spec) = temp_spec();
        let out = build_peer_pair_output(&spec, Some("https://node-a.example.com")).unwrap();
        assert!(!out.id.is_empty());
        assert_eq!(out.endpoint, "https://node-a.example.com");
        assert!(decode_verifying_key_b64url(&out.pubkey_b64).is_ok());
        assert_eq!(out.fingerprint.len(), 64);

        let key_path = spec.profile_dir.join("keys").join("relay-ed25519.key");
        let raw_priv = fs::read_to_string(&key_path).unwrap();
        let rendered = serde_json::to_string(&out).unwrap();
        assert!(!rendered.contains(raw_priv.trim()));
    }

    #[test]
    fn peer_add_and_list_persist_atomic_0600_config_toml() {
        let (_dir, spec) = temp_spec();
        let peer_id_key = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
        let pubkey_b64 = peer_id_key.public_key_b64url();

        let added = add_static_peer_to_profile(
            &spec,
            &PeerAddArgs {
                id: "peer-beta".to_string(),
                endpoint: "https://beta.example.com/".to_string(),
                pubkey: pubkey_b64.clone(),
                capabilities: "mesh,noema,approve".to_string(),
            },
        )
        .unwrap();
        assert_eq!(added.endpoint, "https://beta.example.com");

        #[cfg(unix)]
        {
            let mode = read_permissions_mode(&spec.config_file).unwrap();
            assert_eq!(mode, Some(FILE_MODE_PRIVATE));
        }

        let peers = list_static_peers(&spec).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].id, "peer-beta");
        assert_eq!(peers[0].capabilities, vec!["mesh", "noema", "approve"]);

        add_static_peer_to_profile(
            &spec,
            &PeerAddArgs {
                id: "peer-beta".to_string(),
                endpoint: "https://beta-v2.example.com".to_string(),
                pubkey: pubkey_b64,
                capabilities: "mesh".to_string(),
            },
        )
        .unwrap();
        let updated = list_static_peers(&spec).unwrap();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].endpoint, "https://beta-v2.example.com");
        assert_eq!(updated[0].capabilities, vec!["mesh"]);
    }

    #[tokio::test]
    async fn peer_ping_verifies_signed_agent_card_fingerprint() {
        let (_dir, spec) = temp_spec();
        let peer_identity = DeviceIdentity::ephemeral(Channel::Dev).unwrap();
        let wrong_identity = DeviceIdentity::ephemeral(Channel::Dev).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let mut card = AgentCard {
            name: "Peer Alpha".to_string(),
            description: "Direct peer".to_string(),
            supported_interfaces: vec![AgentInterface {
                url: format!("http://{addr}/a2a"),
                protocol_binding: "JSONRPC".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some("peer-alpha".to_string()),
            }],
            provider: None,
            version: ANIMUS_VERSION.to_string(),
            documentation_url: None,
            icon_url: None,
            capabilities: AgentCapabilities::default(),
            security_schemes: Default::default(),
            security_requirements: Vec::new(),
            default_input_modes: vec!["text/plain".to_string()],
            default_output_modes: vec!["text/plain".to_string()],
            skills: Vec::new(),
            signatures: Vec::new(),
        };
        peer_identity.sign_agent_card(&mut card).unwrap();
        let card_json = serde_json::to_string(&card).unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = vec![0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        card_json.len(),
                        card_json
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        add_static_peer_to_profile(
            &spec,
            &PeerAddArgs {
                id: "peer-alpha".to_string(),
                endpoint: format!("http://{addr}"),
                pubkey: peer_identity.public_key_b64url(),
                capabilities: "mesh,noema".to_string(),
            },
        )
        .unwrap();

        let ok_ping = ping_peer(
            &spec,
            &PeerPingArgs {
                target: "peer-alpha".to_string(),
                pubkey: None,
            },
        )
        .await
        .unwrap();
        assert!(ok_ping.reachable);
        assert_eq!(ok_ping.http_status, 200);
        assert_eq!(ok_ping.agent_name.as_deref(), Some("Peer Alpha"));
        assert_eq!(ok_ping.signature_verified, Some(true));

        let bad_ping = ping_peer(
            &spec,
            &PeerPingArgs {
                target: "peer-alpha".to_string(),
                pubkey: Some(wrong_identity.public_key_b64url()),
            },
        )
        .await
        .unwrap();
        assert!(bad_ping.reachable);
        assert_eq!(bad_ping.signature_verified, Some(false));

        server.abort();
    }
}
