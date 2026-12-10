use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::de::DeserializeOwned;
use url::{Host, Url};

use crate::error::CoreError;

const MAX_OIDC_RESPONSE_BYTES: usize = 256 * 1024;

pub(super) fn build_discovery_url(issuer_base: &Url) -> Url {
    let mut url = issuer_base.clone();
    url.set_query(None);
    url.set_fragment(None);
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}/.well-known/openid-configuration"));
    url
}

fn invalid_url(raw: &str, reason: impl Into<String>) -> CoreError {
    CoreError::InvalidUrl {
        url: raw.to_string(),
        reason: reason.into(),
    }
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            lower == "localhost" || lower.ends_with(".localhost")
        }
    }
}

fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 192 && b == 0 && c == 0)
        || a == 0
        || a >= 240
}

fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.to_ipv4_mapped().is_some()
        || ip.to_ipv4().is_some()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0])
        || (s[0] == 0x0100 && s[1..4] == [0, 0, 0])
        || (s[0] == 0x2001 && s[1] == 0x0db8)
}

fn is_forbidden_public_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => is_forbidden_ipv4(*ip),
        Host::Ipv6(ip) => is_forbidden_ipv6(*ip),
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower == "metadata.google.internal"
                || lower == "metadata.goog"
                || lower.ends_with(".internal")
                || lower.ends_with(".local")
                || lower.parse::<IpAddr>().is_ok_and(|ip| match ip {
                    IpAddr::V4(v4) => is_forbidden_ipv4(v4),
                    IpAddr::V6(v6) => is_forbidden_ipv6(v6),
                })
        }
    }
}

pub(crate) fn validate_oidc_endpoint(issuer_base: &Url, raw: &str) -> Result<Url, CoreError> {
    let url = Url::parse(raw).map_err(|e| invalid_url(raw, e.to_string()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid_url(
            raw,
            "OIDC endpoint must not contain embedded credentials",
        ));
    }
    if url.fragment().is_some() {
        return Err(invalid_url(
            raw,
            "OIDC endpoint must not contain a fragment",
        ));
    }
    let host = url
        .host()
        .ok_or_else(|| invalid_url(raw, "OIDC endpoint missing host"))?;

    if issuer_base.scheme() == "https" {
        if url.scheme() != "https" {
            return Err(invalid_url(
                raw,
                "OIDC endpoint must use https for https issuer",
            ));
        }
        if is_forbidden_public_host(&host) {
            return Err(invalid_url(raw, "OIDC endpoint host is forbidden"));
        }
        return Ok(url);
    }

    if issuer_base.scheme() == "http" && issuer_base.host().is_some_and(|h| is_loopback_host(&h)) {
        if url.scheme() != "http" && url.scheme() != "https" {
            return Err(invalid_url(raw, "OIDC endpoint must use http or https"));
        }
        if !is_loopback_host(&host) {
            return Err(invalid_url(
                raw,
                "loopback http issuer only permits loopback endpoints",
            ));
        }
        return Ok(url);
    }

    Err(invalid_url(raw, "unsupported OIDC issuer scheme or host"))
}

pub(super) async fn fetch_json<T: DeserializeOwned>(
    http: &reqwest::Client,
    url: Url,
    label: &str,
) -> Result<T, CoreError> {
    let mut resp = http
        .get(url)
        .send()
        .await
        .map_err(|e| CoreError::Unauthorized(format!("{label} failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(CoreError::Unauthorized(format!(
            "{label} returned HTTP {}",
            resp.status()
        )));
    }
    let too_large = || {
        CoreError::Unauthorized(format!(
            "{label} response exceeds {MAX_OIDC_RESPONSE_BYTES} byte limit"
        ))
    };
    if resp
        .content_length()
        .is_some_and(|n| n > MAX_OIDC_RESPONSE_BYTES as u64)
    {
        return Err(too_large());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CoreError::Unauthorized(format!("{label} read failed: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > MAX_OIDC_RESPONSE_BYTES {
            return Err(too_large());
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|e| CoreError::Unauthorized(format!("invalid {label} JSON: {e}")))
}
