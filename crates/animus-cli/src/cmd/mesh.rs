use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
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

use crate::cmd::daemon_client::{read_bounded_http_body, DaemonControlClient};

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

pub type StaticPeerEntry = animus_protocol::config::StaticPeerConfig;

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

fn print_json_or<T: Serialize>(json: bool, value: &T, render: impl FnOnce(&T)) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        render(value);
    }
    Ok(())
}

pub async fn run(spec: &ChannelSpec, action: MeshCommand, json: bool) -> Result<()> {
    if let MeshCommand::Peer { action: peer_cmd } = action {
        return run_peer_command(spec, peer_cmd, json).await;
    }
    let client = DaemonControlClient::from_spec(spec)?;
    match action {
        MeshCommand::Hosts => {
            let resp: MeshHostsResponse = client.get_json("/api/v1/mesh/hosts").await?;
            print_json_or(json, &resp, |r| {
                println!(
                    "Animus Mesh Hosts (local={}, online={}/{}, total_agents={}):",
                    r.local_host_id,
                    r.online_hosts,
                    r.hosts.len(),
                    r.total_agents
                );
                for h in &r.hosts {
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
            })
        }
        MeshCommand::Agents { host_id } => {
            let resp: MeshAgentsResponse = client
                .get_json(&format!("/api/v1/mesh/hosts/{host_id}/agents"))
                .await?;
            print_json_or(json, &resp, |r| {
                println!("ACP Agents on host '{}' ({}):", r.host_id, r.agents.len());
                for a in &r.agents {
                    println!(
                        "  {} [{}] status={:?} available={} sessions={} v{}",
                        a.agent_id, a.provider, a.status, a.available, a.active_sessions, a.version
                    );
                }
            })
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
            print_json_or(json, &resp, |r| {
                println!(
                    "Dispatch {} -> host={} agent={} ({}) session={} status={:?} ({}ms)",
                    r.dispatch_id,
                    r.host_id,
                    r.agent_id,
                    r.provider,
                    r.session_id,
                    r.status,
                    r.latency_ms
                );
                if let Some(ref reply) = r.reply {
                    println!("{reply}");
                }
                if let Some(ref err) = r.error {
                    println!("ERROR: {err}");
                }
            })
        }
        MeshCommand::Peer { .. } => Ok(()),
    }
}

async fn run_peer_command(spec: &ChannelSpec, action: PeerCommand, json: bool) -> Result<()> {
    match action {
        PeerCommand::Pair(args) => {
            let out = build_peer_pair_output(spec, args.endpoint.as_deref())?;
            print_json_or(json, &out, |o| {
                println!(
                    "Local Peer Pairing Credentials (public-only):\n  id: {}\n  pubkey_b64: {}\n  fingerprint: {}\n  endpoint: {}\n  add: {}",
                    o.id, o.pubkey_b64, o.fingerprint, o.endpoint, o.add_command
                );
            })
        }
        PeerCommand::Add(args) => {
            let out = to_list_entry(add_static_peer_to_profile(spec, &args)?);
            print_json_or(json, &out, |o| {
                println!(
                    "Saved static peer '{}' -> {} [{}] (fp={})",
                    o.id,
                    o.endpoint,
                    o.capabilities.join(","),
                    short_fp(&o.fingerprint)
                );
            })
        }
        PeerCommand::List => {
            let entries: Vec<_> = list_static_peers(spec)?
                .into_iter()
                .map(to_list_entry)
                .collect();
            print_json_or(json, &entries, |list| {
                if list.is_empty() {
                    println!(
                        "No static peers configured in {}",
                        spec.config_file.display()
                    );
                    return;
                }
                println!("Configured Static Peers ({}):", list.len());
                for p in list {
                    println!(
                        "  {} -> {} caps=[{}] fp={}",
                        p.id,
                        p.endpoint,
                        p.capabilities.join(","),
                        short_fp(&p.fingerprint)
                    );
                }
            })
        }
        PeerCommand::Ping(args) => {
            let out = ping_peer(spec, &args).await?;
            print_json_or(json, &out, |o| {
                let sig = match o.signature_verified {
                    Some(true) => "verified",
                    Some(false) => "MISMATCH",
                    None => "unpinned",
                };
                println!(
                    "Peer '{}' ({}) reachable={} rtt={}ms http={} probe={} sig={} fp={}",
                    o.target,
                    o.endpoint,
                    o.reachable,
                    o.rtt_ms,
                    o.http_status,
                    o.probe_path,
                    sig,
                    o.expected_fingerprint
                        .as_deref()
                        .map(short_fp)
                        .unwrap_or("-")
                );
            })
        }
    }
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
    let existing = match read_bounded_config_text(&spec.config_file)? {
        Some(raw) => raw,
        None => {
            init_profile(spec, false)?;
            read_bounded_config_text(&spec.config_file)?.unwrap_or_default()
        }
    };
    let updated = upsert_peer_in_toml(&existing, &entry)?;
    ProfileConfig::parse_toml(&updated)
        .context("updated config.toml failed ProfileConfig validation")?;
    write_private_file(&spec.config_file, &updated)?;
    Ok(entry)
}

pub fn list_static_peers(spec: &ChannelSpec) -> Result<Vec<StaticPeerEntry>> {
    let Some(raw) = read_bounded_config_text(&spec.config_file)? else {
        return Ok(Vec::new());
    };
    Ok(ProfileConfig::parse_toml(&raw)
        .map(|c| c.peers)
        .unwrap_or_default())
}

pub async fn ping_peer(spec: &ChannelSpec, args: &PeerPingArgs) -> Result<PeerPingOutput> {
    let peers = list_static_peers(spec)?;
    let target = args.target.trim();
    let matched = peers.iter().find(|p| p.id == target);
    let endpoint = validate_peer_endpoint(matched.map_or(target, |p| p.endpoint.as_str()))?;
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
    let mut out = PeerPingOutput {
        target: args.target.clone(),
        endpoint: endpoint.clone(),
        reachable: false,
        rtt_ms: 0,
        probe_path: AGENT_CARD_WELL_KNOWN_PATH.to_string(),
        http_status: 0,
        agent_name: None,
        agent_version: None,
        expected_fingerprint: expected_vk.as_ref().map(|(_, fp)| fp.clone()),
        signature_verified: None,
    };
    let started = Instant::now();
    if let Ok(resp) = client
        .get(format!("{endpoint}{AGENT_CARD_WELL_KNOWN_PATH}"))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
    {
        let status = resp.status();
        let bytes = read_bounded_http_body(resp, MAX_PEER_PING_RESPONSE_BYTES).await?;
        if status.is_success() {
            if let Ok(card) = serde_json::from_slice::<AgentCard>(&bytes) {
                out.reachable = true;
                out.rtt_ms = started.elapsed().as_millis() as u64;
                out.http_status = status.as_u16();
                out.signature_verified = expected_vk
                    .as_ref()
                    .map(|(vk, _)| verify_agent_card_signature(&card, vk).unwrap_or(false));
                out.agent_name = Some(card.name);
                out.agent_version = Some(card.version);
                return Ok(out);
            }
        }
    }
    let started = Instant::now();
    let resp = client
        .get(format!("{endpoint}/healthz"))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .with_context(|| format!("peer '{endpoint}' unreachable"))?;
    let status = resp.status();
    let _ = read_bounded_http_body(resp, MAX_PEER_PING_RESPONSE_BYTES).await?;
    out.reachable = status.is_success();
    out.rtt_ms = started.elapsed().as_millis() as u64;
    out.probe_path = "/healthz".to_string();
    out.http_status = status.as_u16();
    Ok(out)
}

fn validate_peer_id(raw: &str) -> Result<String> {
    let t = raw.trim();
    if t.is_empty()
        || t.len() > 128
        || !t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
    {
        bail!("invalid peer id '{t}'");
    }
    Ok(t.to_string())
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    let blocked_v4 = |v4: Ipv4Addr| {
        v4.is_link_local() || v4.is_unspecified() || v4 == Ipv4Addr::new(100, 100, 100, 200)
    };
    match ip {
        IpAddr::V4(v4) => blocked_v4(v4),
        IpAddr::V6(v6) => {
            v6.is_unspecified()
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
                || v6.to_ipv4_mapped().is_some_and(blocked_v4)
        }
    }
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
        || ["metadata.google.internal", "metadata.goog"]
            .iter()
            .any(|m| lower == *m || lower.ends_with(&format!(".{m}")))
    {
        bail!("blocked metadata or invalid peer host '{host}'");
    }
    let is_loopback = match lower.trim_matches(&['[', ']'][..]).parse::<IpAddr>() {
        Ok(ip) if is_blocked_ip(ip) => bail!("blocked peer IP address '{ip}'"),
        Ok(ip) => ip.is_loopback(),
        Err(_) => lower == "localhost",
    };
    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" if is_loopback => Ok(trimmed.to_string()),
        "http" => bail!("plaintext http peer endpoint is only allowed for loopback hosts"),
        scheme => bail!("unsupported peer endpoint URL scheme '{scheme}'"),
    }
}

fn validate_peer_pubkey(raw: &str) -> Result<(String, String)> {
    let t = raw.trim();
    let vk = decode_verifying_key_b64url(t)
        .map_err(|e| anyhow::anyhow!("invalid Ed25519 peer pubkey_b64: {e}"))?;
    Ok((t.to_string(), sha256_hex(&vk.to_bytes())))
}

fn parse_capabilities(raw: &str) -> Result<Vec<String>> {
    let mut caps = Vec::new();
    for cap in raw
        .split(',')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|c| !c.is_empty())
    {
        if cap.len() > 64
            || !cap
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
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

fn read_bounded_config_text(path: &Path) -> Result<Option<String>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        bail!("config path must be a regular non-symlink file");
    }
    if meta.len() > MAX_CONFIG_FILE_BYTES as u64 {
        bail!("config file exceeds {MAX_CONFIG_FILE_BYTES} byte limit");
    }
    Ok(Some(fs::read_to_string(path)?))
}

fn upsert_peer_in_toml(raw: &str, entry: &StaticPeerEntry) -> Result<String> {
    let mut peers = ProfileConfig::parse_toml(raw)
        .map(|c| c.peers)
        .unwrap_or_default();
    match peers.iter_mut().find(|p| p.id == entry.id) {
        Some(existing) => *existing = entry.clone(),
        None => peers.push(entry.clone()),
    }
    let (mut base_lines, mut skipping, mut in_section) = (Vec::new(), false, false);
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') {
            in_section = true;
            skipping = trimmed == "[[peers]]";
        }
        let is_root_peers = !in_section
            && trimmed
                .strip_prefix("peers")
                .is_some_and(|r| r.trim_start().starts_with('='));
        if !skipping && !is_root_peers {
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
