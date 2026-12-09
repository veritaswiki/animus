use std::net::SocketAddr;

fn split_host_port_valid(trimmed: &str) -> Option<&str> {
    let (hostname, port_valid) = match trimmed.rsplit_once(':') {
        Some((h, p)) => (h, !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        None => (trimmed, true),
    };
    if port_valid {
        Some(hostname)
    } else {
        None
    }
}

pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let Some(addr) = rest.get(..end) else {
                return false;
            };
            let Some(port_part) = rest.get(end + 1..) else {
                return false;
            };
            let valid_port = port_part.is_empty()
                || port_part
                    .strip_prefix(':')
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
            return addr == "::1" && valid_port;
        }
        return false;
    }
    let Some(hostname) = split_host_port_valid(trimmed) else {
        return false;
    };
    hostname.eq_ignore_ascii_case("localhost") || hostname == "127.0.0.1"
}

pub fn is_allowed_host(host: &str, is_uds: bool) -> bool {
    if is_loopback_host(host) {
        return true;
    }
    if !is_uds {
        return false;
    }
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.starts_with('[') {
        return false;
    }
    split_host_port_valid(trimmed)
        .is_some_and(|hostname| hostname.eq_ignore_ascii_case("animus.local"))
}

pub fn is_allowed_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    let rest = match trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    {
        Some(r) => r,
        None => return false,
    };
    if rest.contains('/') || rest.contains('@') || rest.contains('?') || rest.contains('#') {
        return false;
    }
    is_loopback_host(rest)
}

pub fn is_peer_bind_host(host: &str, peer_bind_addr: Option<&str>) -> bool {
    let Some(raw_bind) = peer_bind_addr.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(bind_addr) = raw_bind.parse::<SocketAddr>() else {
        return false;
    };
    if bind_addr.ip().is_loopback() || bind_addr.ip().is_unspecified() || bind_addr.port() == 0 {
        return false;
    }
    let trimmed_host = host.trim();
    if trimmed_host.is_empty() {
        return false;
    }
    if let Ok(req_addr) = trimmed_host.parse::<SocketAddr>() {
        return req_addr == bind_addr;
    }
    if matches!(bind_addr.port(), 80 | 443) {
        let stripped = trimmed_host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed_host);
        if let Ok(req_ip) = stripped.parse::<std::net::IpAddr>() {
            return req_ip == bind_addr.ip();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_validation_blocks_dns_rebinding() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.0.1:17420"));
        assert!(is_loopback_host("localhost:17421"));
        assert!(is_loopback_host("LOCALHOST"));
        assert!(is_loopback_host("[::1]:17420"));
        assert!(is_loopback_host("[::1]"));
        assert!(!is_loopback_host("evil.attacker.com:17420"));
        assert!(!is_loopback_host("127.0.0.1.evil.com"));
        assert!(!is_loopback_host("192.168.1.10:17420"));
        assert!(!is_loopback_host(""));
    }

    #[test]
    fn host_and_origin_guards_reject_subdomain_spoofing_and_non_loopback_ips() {
        assert!(is_loopback_host("127.0.0.1:4800"));
        assert!(is_loopback_host("localhost:4800"));
        assert!(is_loopback_host("[::1]:4800"));
        assert!(!is_loopback_host("localhost.evil.com:4800"));
        assert!(!is_loopback_host("127.0.0.2:4800"));
        assert!(!is_loopback_host("169.254.169.254"));
        assert!(!is_loopback_host(""));

        assert!(is_allowed_origin("http://127.0.0.1:17420"));
        assert!(is_allowed_origin("http://localhost:3000"));
        assert!(is_allowed_origin("https://[::1]:8443"));
        assert!(!is_allowed_origin("https://example.com"));
        assert!(!is_allowed_origin("http://127.0.0.1@example.com"));
        assert!(!is_allowed_origin("https://localhost.evil.com"));
        assert!(!is_allowed_origin("null"));
        assert!(!is_allowed_origin("javascript:alert(1)"));
    }

    #[test]
    fn animus_local_is_uds_only() {
        assert!(!is_loopback_host("animus.local"));
        assert!(!is_allowed_host("animus.local", false));
        assert!(is_allowed_host("animus.local", true));
        assert!(is_allowed_host("animus.local:80", true));
        assert!(!is_allowed_origin("http://animus.local"));
        assert!(!is_allowed_origin("https://animus.local"));
    }
}
