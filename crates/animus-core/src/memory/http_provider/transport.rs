use std::net::{Ipv4Addr, Ipv6Addr};

use animus_protocol::security::truncate_utf8_bytes;
use url::{Host, Url};

use crate::error::CoreError;
use crate::memory::spi::MemoryRecord;

pub(crate) const MAX_MEMORY_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;

pub(crate) fn validate_memory_base_url(raw: &str) -> Result<Url, CoreError> {
    let url = Url::parse(raw).map_err(|e| CoreError::InvalidUrl {
        url: raw.to_string(),
        reason: e.to_string(),
    })?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: format!("unsupported URL scheme '{scheme}'; only http and https are allowed"),
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "embedded URL credentials are not allowed".to_string(),
        });
    }
    let is_explicit_loopback = match url.host() {
        None => {
            return Err(CoreError::InvalidUrl {
                url: raw.to_string(),
                reason: "URL must specify a host".to_string(),
            });
        }
        Some(Host::Domain(domain)) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            if normalized.is_empty() {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "URL host must not be empty".to_string(),
                });
            }
            if matches!(
                normalized.as_str(),
                "metadata.google.internal"
                    | "metadata.goog"
                    | "metadata.azure.internal"
                    | "metadata"
            ) {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "cloud metadata host is blocked".to_string(),
                });
            }
            normalized == "localhost"
        }
        Some(Host::Ipv4(v4)) => {
            if v4.is_link_local() {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "link-local IPv4 host is blocked".to_string(),
                });
            }
            v4 == Ipv4Addr::LOCALHOST
        }
        Some(Host::Ipv6(v6)) => {
            if is_blocked_ipv6(v6) {
                return Err(CoreError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "link-local or metadata IPv6 host is blocked".to_string(),
                });
            }
            v6 == Ipv6Addr::LOCALHOST
        }
    };
    if scheme == "http" && !is_explicit_loopback {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "plaintext http:// is only allowed for explicit loopback hosts (localhost, 127.0.0.1, ::1)".to_string(),
        });
    }
    Ok(url)
}

fn is_blocked_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        if v4.is_link_local() {
            return true;
        }
    }
    let segs = v6.segments();
    if (segs[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
}

pub(crate) fn validate_relative_endpoint_path(path: &str) -> Result<&str, CoreError> {
    if path.trim().is_empty() {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path must not be empty".to_string(),
        });
    }
    if path.contains("://") || path.starts_with("//") {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path must be relative and must not specify a scheme or authority"
                .to_string(),
        });
    }
    if path
        .chars()
        .any(|c| matches!(c, '\r' | '\n' | '\0' | '?' | '#' | '\\') || c.is_control())
    {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path contains forbidden characters".to_string(),
        });
    }
    if path.split('/').any(|seg| seg == "..") {
        return Err(CoreError::InvalidUrl {
            url: path.to_string(),
            reason: "endpoint path must not contain '..' segments".to_string(),
        });
    }
    Ok(path)
}

pub(crate) fn join_endpoint_path(base_url: &Url, path: &str) -> Result<Url, CoreError> {
    let validated = validate_relative_endpoint_path(path)?;
    let mut joined = base_url.clone();
    let base_path = base_url.path().trim_end_matches('/');
    let rel_path = validated.trim_start_matches('/');
    let combined = if base_path.is_empty() {
        format!("/{rel_path}")
    } else if rel_path.is_empty() {
        base_path.to_string()
    } else {
        format!("{base_path}/{rel_path}")
    };
    joined.set_path(&combined);
    if joined.scheme() != base_url.scheme()
        || joined.host_str() != base_url.host_str()
        || joined.port_or_known_default() != base_url.port_or_known_default()
    {
        return Err(CoreError::InvalidUrl {
            url: joined.to_string(),
            reason: "endpoint path altered base_url origin".to_string(),
        });
    }
    Ok(joined)
}

pub(crate) async fn read_bounded_json(
    mut resp: reqwest::Response,
    max_bytes: usize,
    op: &str,
) -> Result<serde_json::Value, CoreError> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(CoreError::MemoryError(format!(
                "{op} response body exceeds maximum size of {max_bytes} bytes"
            )));
        }
    }
    let initial_cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map_or(0, |len| len.min(max_bytes));
    let mut buf = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CoreError::MemoryError(format!("failed reading {op} response body: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::MemoryError(format!(
                "{op} response body exceeds maximum size of {max_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|e| CoreError::MemoryError(format!("invalid {op} JSON: {e}")))
}

pub(crate) fn bound_recall_records(
    mut records: Vec<MemoryRecord>,
    max_active_rules: Option<usize>,
    byte_budget: Option<usize>,
) -> Vec<MemoryRecord> {
    if let Some(cap) = max_active_rules {
        records.truncate(cap);
    }
    let Some(max_b) = byte_budget else {
        return records;
    };
    let mut used = 0usize;
    let mut bounded = Vec::new();
    for mut rec in records {
        let cost = rec.title.len().saturating_add(rec.content.len());
        if used.saturating_add(cost) > max_b {
            if !bounded.is_empty() {
                break;
            }
            if rec.title.len() > max_b {
                rec.title = truncate_utf8_bytes(&rec.title, max_b).to_string();
                rec.content.clear();
            } else {
                let rem = max_b.saturating_sub(rec.title.len());
                rec.content = truncate_utf8_bytes(&rec.content, rem).to_string();
            }
        }
        let final_cost = rec.title.len().saturating_add(rec.content.len());
        used = used.saturating_add(final_cost);
        bounded.push(rec);
    }
    bounded
}
