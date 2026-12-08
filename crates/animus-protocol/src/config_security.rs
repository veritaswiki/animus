use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;

pub const ALLOWED_PEER_CAPABILITIES: &[&str] = &["mesh", "noema", "approve"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticPeerConfig {
    pub id: String,
    pub endpoint: String,
    pub pubkey_b64: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

fn is_tailscale_cgnat_v4(ip: Ipv4Addr) -> bool {
    let [first, second, _, _] = ip.octets();
    first == 100 && (64..=127).contains(&second)
}

fn is_alibaba_metadata_v4(ip: Ipv4Addr) -> bool {
    ip == Ipv4Addr::new(100, 100, 100, 200)
}

fn is_aws_metadata_v6(ip: Ipv6Addr) -> bool {
    ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
}

fn is_ipv6_link_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

fn is_forbidden_peer_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_link_local()
                || is_alibaba_metadata_v4(v4)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_peer_ip(IpAddr::V4(mapped));
            }
            v6.is_unspecified()
                || v6.is_multicast()
                || is_ipv6_link_local(v6)
                || is_aws_metadata_v6(v6)
        }
    }
}

pub fn validate_peer_bind_addr(raw: &str) -> Result<SocketAddr, ProtocolError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ProtocolError::ConfigValidation(
            "daemon.peer_bind_addr cannot be empty".to_string(),
        ));
    }
    let addr: SocketAddr = trimmed.parse().map_err(|_| {
        ProtocolError::ConfigValidation(format!(
            "daemon.peer_bind_addr '{trimmed}' must be a valid IP:port socket address"
        ))
    })?;
    if addr.port() == 0 {
        return Err(ProtocolError::ConfigValidation(
            "daemon.peer_bind_addr port must be between 1 and 65535".to_string(),
        ));
    }
    let allowed = match addr.ip() {
        IpAddr::V4(v4) => {
            !v4.is_unspecified()
                && !v4.is_multicast()
                && !v4.is_broadcast()
                && !v4.is_link_local()
                && (v4.is_loopback() || v4.is_private() || is_tailscale_cgnat_v4(v4))
        }
        IpAddr::V6(v6) => !v6.is_unspecified() && !v6.is_multicast() && v6.is_loopback(),
    };
    if !allowed {
        return Err(ProtocolError::ConfigValidation(format!(
            "daemon.peer_bind_addr '{trimmed}' must bind explicitly to loopback, Tailscale CGNAT (100.64.0.0/10), or RFC1918 private unicast IP"
        )));
    }
    Ok(addr)
}

fn decode_base64_sextet(byte: u8) -> Option<(u8, bool, bool)> {
    match byte {
        b'A'..=b'Z' => Some((byte - b'A', false, false)),
        b'a'..=b'z' => Some((byte - b'a' + 26, false, false)),
        b'0'..=b'9' => Some((byte - b'0' + 52, false, false)),
        b'+' => Some((62, true, false)),
        b'/' => Some((63, true, false)),
        b'-' => Some((62, false, true)),
        b'_' => Some((63, false, true)),
        _ => None,
    }
}

pub fn decode_ed25519_pubkey_b64(raw: &str) -> Result<[u8; 32], ProtocolError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(ProtocolError::ConfigValidation(
            "peer pubkey_b64 must be a non-empty base64/base64url encoded 32-byte Ed25519 public key"
                .to_string(),
        ));
    }

    let bytes = trimmed.as_bytes();
    let pad_count = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad_count > 2 {
        return Err(ProtocolError::ConfigValidation(
            "peer pubkey_b64 has invalid base64 padding".to_string(),
        ));
    }
    if pad_count > 0 && bytes.len() % 4 != 0 {
        return Err(ProtocolError::ConfigValidation(
            "peer pubkey_b64 padded length must be a multiple of 4".to_string(),
        ));
    }
    let payload_len = bytes.len().saturating_sub(pad_count);
    let Some(payload) = bytes.get(..payload_len) else {
        return Err(ProtocolError::ConfigValidation(
            "peer pubkey_b64 has invalid length".to_string(),
        ));
    };
    if payload.len() % 4 == 1 {
        return Err(ProtocolError::ConfigValidation(
            "peer pubkey_b64 has invalid base64 length".to_string(),
        ));
    }

    let mut saw_std = false;
    let mut saw_url = false;
    let mut sextets = Vec::with_capacity(payload.len());
    for &b in payload {
        let Some((val, is_std, is_url)) = decode_base64_sextet(b) else {
            return Err(ProtocolError::ConfigValidation(
                "peer pubkey_b64 contains invalid base64 character".to_string(),
            ));
        };
        saw_std |= is_std;
        saw_url |= is_url;
        if saw_std && saw_url {
            return Err(ProtocolError::ConfigValidation(
                "peer pubkey_b64 must not mix standard and URL-safe base64 alphabets".to_string(),
            ));
        }
        sextets.push(val);
    }

    let mut decoded = Vec::with_capacity((sextets.len() * 3) / 4);
    let chunks = sextets.chunks_exact(4);
    let rem = chunks.remainder();
    for chunk in chunks {
        let [a, b, c, d] = [chunk[0], chunk[1], chunk[2], chunk[3]];
        decoded.push((a << 2) | (b >> 4));
        decoded.push(((b & 0x0f) << 4) | (c >> 2));
        decoded.push(((c & 0x03) << 6) | d);
    }
    match rem {
        [] => {}
        [a, b] => {
            if (b & 0x0f) != 0 {
                return Err(ProtocolError::ConfigValidation(
                    "peer pubkey_b64 has non-zero trailing base64 bits".to_string(),
                ));
            }
            decoded.push((a << 2) | (b >> 4));
        }
        [a, b, c] => {
            if (c & 0x03) != 0 {
                return Err(ProtocolError::ConfigValidation(
                    "peer pubkey_b64 has non-zero trailing base64 bits".to_string(),
                ));
            }
            decoded.push((a << 2) | (b >> 4));
            decoded.push(((b & 0x0f) << 4) | (c >> 2));
        }
        _ => {
            return Err(ProtocolError::ConfigValidation(
                "peer pubkey_b64 has invalid base64 tail".to_string(),
            ));
        }
    }

    decoded.try_into().map_err(|v: Vec<u8>| {
        ProtocolError::ConfigValidation(format!(
            "peer pubkey_b64 must decode to exactly 32 bytes, got {}",
            v.len()
        ))
    })
}

fn is_valid_peer_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_forbidden_metadata_hostname(host: &str) -> bool {
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "metadata.google.internal"
            | "metadata.goog"
            | "metadata"
            | "instance-data"
            | "instance-data.ec2.internal"
    )
}

fn validate_peer_endpoint(raw: &str, idx: usize) -> Result<(), ProtocolError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint must be a non-empty URL without whitespace or control characters"
        )));
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint must include http:// or https:// scheme"
        )));
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint scheme '{scheme}' is not allowed; expected http or https"
        )));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint must contain a valid host without userinfo"
        )));
    }

    if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6_host, suffix)) = after_bracket.split_once(']') else {
            return Err(ProtocolError::ConfigValidation(format!(
                "peers[{idx}].endpoint has malformed IPv6 host"
            )));
        };
        if !suffix.is_empty() {
            let Some(port_str) = suffix.strip_prefix(':') else {
                return Err(ProtocolError::ConfigValidation(format!(
                    "peers[{idx}].endpoint has malformed port separator"
                )));
            };
            let port: u16 = port_str.parse().map_err(|_| {
                ProtocolError::ConfigValidation(format!(
                    "peers[{idx}].endpoint has invalid port '{port_str}'"
                ))
            })?;
            if port == 0 {
                return Err(ProtocolError::ConfigValidation(format!(
                    "peers[{idx}].endpoint port must be > 0"
                )));
            }
        }
        let v6: Ipv6Addr = ipv6_host.parse().map_err(|_| {
            ProtocolError::ConfigValidation(format!(
                "peers[{idx}].endpoint has invalid IPv6 address '{ipv6_host}'"
            ))
        })?;
        if is_forbidden_peer_ip(IpAddr::V6(v6)) {
            return Err(ProtocolError::ConfigValidation(format!(
                "peers[{idx}].endpoint targets forbidden metadata or link-local address '{ipv6_host}'"
            )));
        }
        return Ok(());
    }

    let host = if let Some((h, port_str)) = authority.rsplit_once(':') {
        let port: u16 = port_str.parse().map_err(|_| {
            ProtocolError::ConfigValidation(format!(
                "peers[{idx}].endpoint has invalid port '{port_str}'"
            ))
        })?;
        if port == 0 {
            return Err(ProtocolError::ConfigValidation(format!(
                "peers[{idx}].endpoint port must be > 0"
            )));
        }
        h
    } else {
        authority
    };

    if host.is_empty() {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint host cannot be empty"
        )));
    }
    if is_forbidden_metadata_hostname(host) {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint targets forbidden cloud metadata host '{host}'"
        )));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_forbidden_peer_ip(ip) {
            return Err(ProtocolError::ConfigValidation(format!(
                "peers[{idx}].endpoint targets forbidden metadata, unspecified, or link-local IP '{host}'"
            )));
        }
        return Ok(());
    }
    if host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
    {
        return Err(ProtocolError::ConfigValidation(format!(
            "peers[{idx}].endpoint contains invalid hostname '{host}'"
        )));
    }
    Ok(())
}

pub fn validate_static_peers(peers: &[StaticPeerConfig]) -> Result<(), ProtocolError> {
    let mut seen_ids = BTreeSet::new();
    for (idx, peer) in peers.iter().enumerate() {
        let id = peer.id.trim();
        if !is_valid_peer_id(id) {
            return Err(ProtocolError::ConfigValidation(format!(
                "peers[{idx}].id '{}' must be a non-empty identifier (<= 128 chars, [A-Za-z0-9._-])",
                peer.id
            )));
        }
        if !seen_ids.insert(id.to_string()) {
            return Err(ProtocolError::ConfigValidation(format!(
                "peers[{idx}].id '{id}' is duplicated"
            )));
        }
        decode_ed25519_pubkey_b64(&peer.pubkey_b64).map_err(|err| {
            ProtocolError::ConfigValidation(format!("peers[{idx}] ({id}): {err}"))
        })?;
        validate_peer_endpoint(&peer.endpoint, idx)?;
        for cap in &peer.capabilities {
            let norm = cap.trim().to_ascii_lowercase();
            if !ALLOWED_PEER_CAPABILITIES.contains(&norm.as_str()) {
                return Err(ProtocolError::ConfigValidation(format!(
                    "peers[{idx}].capabilities contains unsupported capability '{cap}'; expected one of: {}",
                    ALLOWED_PEER_CAPABILITIES.join(", ")
                )));
            }
        }
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct A2aRelayConfig {
    pub enabled: bool,
    pub agent_name: String,
    pub agent_description: String,
    pub relay_url: String,
    pub relay_auth_token: String,
    pub reconnect_backoff_ms: u64,
}

impl Default for A2aRelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            agent_name: "animus-harness".to_string(),
            agent_description: "Self-evolving Generative UI & ACP agent harness".to_string(),
            relay_url: "wss://app.animus.wiki/relay/v1/connect".to_string(),
            relay_auth_token: "@secret:animus_relay_token".to_string(),
            reconnect_backoff_ms: 2000,
        }
    }
}

impl std::fmt::Debug for A2aRelayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("A2aRelayConfig")
            .field("enabled", &self.enabled)
            .field("agent_name", &self.agent_name)
            .field("relay_url", &self.relay_url)
            .field("relay_auth_token", &"[REDACTED]")
            .field("reconnect_backoff_ms", &self.reconnect_backoff_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SecurityConfig {
    pub varlock: VarlockProxyConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VarlockProxyConfig {
    pub enabled: bool,
    pub placeholder_prefix: String,
    pub scrub_env: bool,
    pub allowed_routes: Vec<VarlockRoute>,
}

impl Default for VarlockProxyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: Vec::new(),
        }
    }
}

fn is_safe_route_path(path: &str) -> bool {
    if !path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.split('/').any(|seg| seg == "..")
    {
        return false;
    }
    let path_lc = path.to_ascii_lowercase();
    !(path_lc.contains("%2e")
        || path_lc.contains("%2f")
        || path_lc.contains("%5c")
        || path_lc.contains("%00"))
}

fn path_matches_segment_prefix(path: &str, path_prefix: &str) -> bool {
    if path_prefix == "/" {
        return true;
    }
    let norm_prefix = path_prefix.trim_end_matches('/');
    if norm_prefix.is_empty() || !norm_prefix.starts_with('/') {
        return false;
    }
    path == norm_prefix
        || path
            .strip_prefix(norm_prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl VarlockProxyConfig {
    pub fn is_placeholder(&self, value: &str) -> bool {
        self.extract_secret_name(value).is_some()
    }

    pub fn extract_secret_name<'a>(&self, value: &'a str) -> Option<&'a str> {
        let rest = value.strip_prefix(&self.placeholder_prefix)?;
        if rest.is_empty() || rest.chars().any(char::is_whitespace) {
            None
        } else {
            Some(rest)
        }
    }

    pub fn is_route_allowed(
        &self,
        secret_name: &str,
        domain: &str,
        path: &str,
        method: &str,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let norm_domain = domain.trim_end_matches('.');
        if norm_domain.is_empty() || !is_safe_route_path(path) {
            return false;
        }
        let method_uc = method.to_ascii_uppercase();
        self.allowed_routes.iter().any(|route| {
            let norm_route_domain = route.domain.trim_end_matches('.');
            !norm_route_domain.is_empty()
                && route.secret_name == secret_name
                && norm_route_domain.eq_ignore_ascii_case(norm_domain)
                && path_matches_segment_prefix(path, &route.path_prefix)
                && route
                    .methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&method_uc))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VarlockRoute {
    pub secret_name: String,
    pub domain: String,
    pub path_prefix: String,
    pub methods: Vec<String>,
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    use base64::Engine as _;

    use super::*;

    fn sample_config(path_prefix: &str) -> VarlockProxyConfig {
        VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "repo_tok".to_string(),
                domain: "api.example.com".to_string(),
                path_prefix: path_prefix.to_string(),
                methods: vec!["GET".to_string(), "POST".to_string()],
            }],
        }
    }

    fn sample_peer(id: &str, endpoint: &str, key_byte: u8) -> StaticPeerConfig {
        StaticPeerConfig {
            id: id.to_string(),
            endpoint: endpoint.to_string(),
            pubkey_b64: URL_SAFE_NO_PAD.encode([key_byte; 32]),
            capabilities: vec!["mesh".to_string(), "noema".to_string()],
        }
    }

    #[test]
    fn peer_bind_addr_allows_loopback_cgnat_and_rfc1918_and_rejects_wildcards() {
        let cgnat_sample = format!("{}:17421", Ipv4Addr::new(100, 64, 1, 2));
        let cgnat_upper = format!("{}:17421", Ipv4Addr::new(100, 127, 255, 254));
        for valid in [
            "127.0.0.1:17421",
            "[::1]:17421",
            "10.0.0.5:17421",
            "172.16.10.2:17421",
            "192.168.1.42:17421",
            cgnat_sample.as_str(),
            cgnat_upper.as_str(),
        ] {
            assert!(
                validate_peer_bind_addr(valid).is_ok(),
                "expected valid peer_bind_addr: {valid}"
            );
        }

        let cgnat_below = format!("{}:17421", Ipv4Addr::new(100, 63, 255, 254));
        let cgnat_above = format!("{}:17421", Ipv4Addr::new(100, 128, 0, 1));
        for invalid in [
            "",
            "0.0.0.0:17421",
            "[::]:17421",
            "::",
            "0.0.0.0",
            "127.0.0.1:0",
            "8.8.8.8:17421",
            "169.254.169.254:17421",
            "224.0.0.1:17421",
            "255.255.255.255:17421",
            "localhost:17421",
            cgnat_below.as_str(),
            cgnat_above.as_str(),
        ] {
            assert!(
                validate_peer_bind_addr(invalid).is_err(),
                "expected rejected peer_bind_addr: {invalid}"
            );
        }
    }

    #[test]
    fn static_peers_validation_checks_id_pubkey_endpoint_and_capabilities() {
        let mut p1 = sample_peer("node-alpha", "http://192.168.1.10:17421", 7);
        p1.pubkey_b64 = STANDARD.encode([7u8; 32]);
        let mut p2 = sample_peer("node-beta", "https://peer.example.com:8443", 9);
        p2.capabilities = vec![
            "mesh".to_string(),
            "noema".to_string(),
            "approve".to_string(),
        ];
        assert!(validate_static_peers(&[p1.clone(), p2.clone()]).is_ok());

        let mut dup = p2.clone();
        dup.id = "node-alpha".to_string();
        assert!(validate_static_peers(&[p1.clone(), dup]).is_err());

        let mut empty_id = p1.clone();
        empty_id.id = "   ".to_string();
        assert!(validate_static_peers(&[empty_id]).is_err());

        let mut short_key = p1.clone();
        short_key.pubkey_b64 = URL_SAFE_NO_PAD.encode([1u8; 31]);
        assert!(validate_static_peers(&[short_key]).is_err());

        let mut bad_b64 = p1.clone();
        bad_b64.pubkey_b64 = "not-valid-base64!!!".to_string();
        assert!(validate_static_peers(&[bad_b64]).is_err());

        let alibaba_meta = format!(
            "http://{}:80/latest/meta-data",
            Ipv4Addr::new(100, 100, 100, 200)
        );
        for bad_endpoint in [
            "http://169.254.169.254/latest/meta-data",
            "http://[fd00:ec2::254]/latest/meta-data",
            "http://[::ffff:169.254.169.254]/latest/meta-data",
            "http://[fe80::1]:17421",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://0.0.0.0:17421",
            "ftp://192.168.1.10:21",
            "file:///etc/passwd",
            "http://user:pass@192.168.1.10:17421",
            alibaba_meta.as_str(),
        ] {
            let mut bad_peer = p1.clone();
            bad_peer.endpoint = bad_endpoint.to_string();
            assert!(
                validate_static_peers(&[bad_peer]).is_err(),
                "expected rejected endpoint: {bad_endpoint}"
            );
        }

        let mut bad_cap = p1.clone();
        bad_cap.capabilities = vec!["root-shell".to_string()];
        assert!(validate_static_peers(&[bad_cap]).is_err());
    }

    #[test]
    fn route_matching_enforces_segment_boundaries_and_rejects_traversal() {
        let cfg = sample_config("/v1/repos");

        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos", "GET"));
        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/123", "GET"));
        assert!(cfg.is_route_allowed("repo_tok", "API.EXAMPLE.COM.", "/v1/repos/123", "post"));

        assert!(!cfg.is_route_allowed(
            "repo_tok",
            "api.example.com",
            "/v1/repos-evil/delete",
            "GET"
        ));
        assert!(!cfg.is_route_allowed(
            "repo_tok",
            "api.example.com",
            "/v1/repos/%2e%2e/admin",
            "GET"
        ));
        assert!(!cfg.is_route_allowed(
            "repo_tok",
            "api.example.com",
            "/v1/repos/%2E%2E/admin",
            "GET"
        ));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/%2fadmin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/%5cadmin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/%00admin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos\\admin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/../admin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/v1/repos/\nadmin", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "v1/repos", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "", "/v1/repos", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "...", "/v1/repos", "GET"));
    }

    #[test]
    fn root_prefix_allows_any_valid_slash_path() {
        let cfg = sample_config("/");
        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/", "GET"));
        assert!(cfg.is_route_allowed("repo_tok", "api.example.com", "/v2/items/42", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/../secret", "GET"));
        assert!(!cfg.is_route_allowed("repo_tok", "api.example.com", "/%2e%2e/secret", "GET"));
    }
}
