//! Simon Willison Lethal Trifecta egress guard, Anthropic-style actionable MCP errors
//! (valid options + remediation, zero secret echo), and structured tool-result clearing.

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use animus_protocol::security::RedactionPipeline;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::context::{spill_and_truncate_output, truncate_middle};

const OUTBOUND_SCHEMES: &[&str] = &["https", "http", "wss", "ws", "ftp"];

/// Configurable Lethal Trifecta egress guard policy for [`super::McpGatewayRegistry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrifectaEgressPolicy {
    /// Explicit allowlist of external hosts permitted in MCP tool arguments.
    /// Empty means non-secret external URLs are permitted unless hitting blocked metadata/SSRF hosts.
    #[serde(default)]
    pub allowed_egress_domains: BTreeSet<String>,
    /// Block tool calls whose arguments combine secret-like tokens with outbound URLs.
    #[serde(default = "default_true")]
    pub block_secret_with_egress: bool,
    /// Block SSRF/cloud-metadata URLs (`169.254.169.254`, `metadata.google.internal`) unless allowlisted.
    #[serde(default = "default_true")]
    pub block_ssrf_metadata: bool,
    /// Scrub every tool output through [`RedactionPipeline`] before spilling or returning.
    #[serde(default = "default_true")]
    pub sanitize_tool_outputs: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for TrifectaEgressPolicy {
    fn default() -> Self {
        Self {
            allowed_egress_domains: BTreeSet::new(),
            block_secret_with_egress: true,
            block_ssrf_metadata: true,
            sanitize_tool_outputs: true,
        }
    }
}

/// Anthropic-style actionable MCP error with legal enum choices and exact remediation guidance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionableMcpError {
    pub code: String,
    pub summary: String,
    pub valid_options: Vec<String>,
    pub remediation: String,
}

impl ActionableMcpError {
    /// Renders a concise, model-actionable error string (never echoes raw secrets).
    pub fn format_message(&self) -> String {
        let mut msg = self.summary.clone();
        if !self.valid_options.is_empty() {
            msg.push_str(&format!(
                " | valid_options=[{}]",
                self.valid_options.join(", ")
            ));
        }
        if !self.remediation.trim().is_empty() {
            msg.push_str(&format!(" | fix: {}", self.remediation.trim()));
        }
        let (redacted, _) = RedactionPipeline::redact_text(&msg);
        redacted
    }
}

/// Bounded and sanitized tool output produced by [`clear_or_bound_tool_result`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedToolResult {
    pub content: String,
    pub truncated: bool,
    pub artifact_path: Option<PathBuf>,
    pub total_chars: usize,
    pub redactions: usize,
}

/// Evaluates Lethal Trifecta & SSRF egress guards on outgoing MCP tool call arguments.
pub fn evaluate_egress_guard(
    policy: &TrifectaEgressPolicy,
    server: &str,
    tool: &str,
    arguments: &serde_json::Value,
) -> Result<(), ActionableMcpError> {
    let mut urls = Vec::new();
    collect_urls_from_json(arguments, &mut urls);

    if policy.block_ssrf_metadata {
        for url in &urls {
            if let Some(host) = url.host() {
                let normalized = normalize_host(url.host_str().unwrap_or_default());
                if is_blocked_ssrf_host(&host) && !is_host_allowlisted(policy, &normalized) {
                    return Err(ActionableMcpError {
                        code: "TRIFECTA_EGRESS_BLOCKED".to_string(),
                        summary: format!(
                            "MCP call {server}/{tool} blocked: target host {normalized} is a restricted metadata/link-local endpoint"
                        ),
                        valid_options: policy.allowed_egress_domains.iter().cloned().collect(),
                        remediation: "Use an allowlisted external endpoint or remove link-local/metadata URLs from arguments.".to_string(),
                    });
                }
            }
        }
    }

    if !policy.allowed_egress_domains.is_empty() {
        for url in &urls {
            if let Some(host) = url.host_str() {
                let normalized = normalize_host(host);
                if !is_host_allowlisted(policy, &normalized) {
                    return Err(ActionableMcpError {
                        code: "EGRESS_DOMAIN_DENIED".to_string(),
                        summary: format!(
                            "MCP call {server}/{tool} denied: outbound host {normalized} is not in allowed_egress_domains"
                        ),
                        valid_options: policy.allowed_egress_domains.iter().cloned().collect(),
                        remediation: "Route outbound requests through an allowlisted domain or update TrifectaEgressPolicy.allowed_egress_domains.".to_string(),
                    });
                }
            }
        }
    }

    if policy.block_secret_with_egress && !urls.is_empty() {
        let embedded_cred_urls = urls
            .iter()
            .filter(|url| has_embedded_credentials(url))
            .count();
        if embedded_cred_urls > 0 {
            return Err(ActionableMcpError {
                code: "TRIFECTA_EGRESS_BLOCKED".to_string(),
                summary: format!(
                    "MCP call {server}/{tool} blocked by Lethal Trifecta guard: detected {embedded_cred_urls} outbound URL(s) containing embedded credentials"
                ),
                valid_options: vec![
                    "clavis://<service>/<cred>?mode=proxy".to_string(),
                    "@secret:<name>".to_string(),
                ],
                remediation: "Never embed credentials in outbound URLs; substitute a Varlock @secret:<name> placeholder or Clavis blind-proxy ref.".to_string(),
            });
        }

        let serialized = serde_json::to_string(arguments).unwrap_or_default();
        let (_, secret_hits) = RedactionPipeline::redact_text(&serialized);
        if secret_hits > 0 {
            return Err(ActionableMcpError {
                code: "TRIFECTA_EGRESS_BLOCKED".to_string(),
                summary: format!(
                    "MCP call {server}/{tool} blocked by Lethal Trifecta guard: detected {secret_hits} credential-like token(s) alongside outbound URL(s)"
                ),
                valid_options: vec![
                    "clavis://<service>/<cred>?mode=proxy".to_string(),
                    "@secret:<name>".to_string(),
                ],
                remediation: "Never pass raw secrets with outbound URLs; substitute a Varlock @secret:<name> placeholder or Clavis blind-proxy ref.".to_string(),
            });
        }
    }

    Ok(())
}

/// Sanitizes tool output and applies Anthropic-style structured tool-result clearing when oversized.
pub fn clear_or_bound_tool_result(
    raw_output: &str,
    sanitize: bool,
    truncate_chars: usize,
    spill_root: &Path,
    turn: u32,
    call_idx: u32,
) -> BoundedToolResult {
    let (clean_output, redactions) = if sanitize {
        RedactionPipeline::redact_text(raw_output)
    } else {
        (raw_output.to_string(), 0)
    };
    let total_chars = clean_output.chars().count();

    if total_chars > truncate_chars && truncate_chars > 0 {
        match spill_and_truncate_output(spill_root, turn, call_idx, &clean_output, truncate_chars) {
            Ok(spilled) => {
                let cleared = format!(
                    "[TOOL_RESULT_CLEARED total_chars={} redactions={} artifact={}]\n{}",
                    spilled.total_chars,
                    redactions,
                    spilled.artifact_path.display(),
                    spilled.display_text
                );
                BoundedToolResult {
                    content: cleared,
                    truncated: true,
                    artifact_path: Some(spilled.artifact_path),
                    total_chars: spilled.total_chars,
                    redactions,
                }
            }
            Err(_) => {
                let (preview, _) = truncate_middle(&clean_output, truncate_chars, None);
                let cleared = format!(
                    "[TOOL_RESULT_CLEARED total_chars={total_chars} redactions={redactions}]\n{preview}"
                );
                BoundedToolResult {
                    content: cleared,
                    truncated: true,
                    artifact_path: None,
                    total_chars,
                    redactions,
                }
            }
        }
    } else {
        BoundedToolResult {
            content: clean_output,
            truncated: false,
            artifact_path: None,
            total_chars,
            redactions,
        }
    }
}

fn normalize_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn is_host_allowlisted(policy: &TrifectaEgressPolicy, normalized_target: &str) -> bool {
    policy
        .allowed_egress_domains
        .iter()
        .any(|allowed| normalize_host(allowed) == normalized_target)
}

fn has_embedded_credentials(url: &Url) -> bool {
    !url.username().is_empty() || matches!(url.password(), Some(password) if !password.is_empty())
}

fn collect_urls_from_json(value: &serde_json::Value, out: &mut Vec<Url>) {
    match value {
        serde_json::Value::String(s) => extract_urls_from_str(s, out),
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_urls_from_json(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                extract_urls_from_str(k, out);
                collect_urls_from_json(v, out);
            }
        }
        _ => {}
    }
}

fn extract_urls_from_str(input: &str, out: &mut Vec<Url>) {
    let lower = input.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search_from = 0;

    while let Some(rel) = lower.get(search_from..).and_then(|slice| slice.find("://")) {
        let sep = search_from + rel;
        if let Some(prefix) = lower.get(..sep) {
            if let Some(scheme) = OUTBOUND_SCHEMES
                .iter()
                .copied()
                .find(|scheme| prefix.ends_with(scheme))
            {
                let start = sep - scheme.len();
                let boundary_ok = start == 0
                    || !matches!(bytes.get(start - 1), Some(b) if b.is_ascii_alphanumeric());
                if boundary_ok {
                    if let Some(rest) = input.get(start..) {
                        let end = rest
                            .find(|c: char| {
                                c.is_whitespace()
                                    || matches!(c, '"' | '\'' | '<' | '>' | '`' | '{' | '}' | '\\')
                            })
                            .unwrap_or(rest.len());
                        if let Some(raw) = rest.get(..end) {
                            if let Some(url) = parse_candidate_url(raw) {
                                out.push(url);
                            }
                        }
                    }
                }
            }
        }
        search_from = sep + 3;
    }
}

fn parse_candidate_url(raw: &str) -> Option<Url> {
    let mut candidate = raw.trim_end_matches(['"', '\'', ')', '>', ',', ';', '}']);
    if let Ok(url) = Url::parse(candidate) {
        return Some(url);
    }

    while let Some(stripped) = candidate.strip_suffix(['"', '\'', ')', ']', '>', ',', ';', '}']) {
        candidate = stripped;
        if let Ok(url) = Url::parse(candidate) {
            return Some(url);
        }
    }

    if let Some(cut) = candidate.find([',', ';', ')', ']']) {
        if let Some(prefix) = candidate.get(..cut) {
            if let Ok(url) = Url::parse(prefix) {
                return Some(url);
            }
        }
    }

    None
}

fn is_blocked_ssrf_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => is_blocked_ipv4(*ip),
        Host::Ipv6(ip) => is_blocked_ipv6(*ip),
        Host::Domain(domain) => is_blocked_domain(domain),
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    let is_cgnat = a == 100 && (b & 0b1100_0000) == 64;
    let is_reserved = a >= 240;
    let is_current_network = a == 0;

    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || is_cgnat
        || is_reserved
        || is_current_network
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        if is_blocked_ipv4(v4) {
            return true;
        }
    }
    if let Some(v4) = ip.to_ipv4() {
        if is_blocked_ipv4(v4) {
            return true;
        }
    }

    let [s0, s1, s2, s3, s4, s5, ..] = ip.segments();
    let is_link_local = (s0 & 0xffc0) == 0xfe80;
    let is_unique_local = (s0 & 0xfe00) == 0xfc00;
    let is_nat64 = s0 == 0x0064 && s1 == 0xff9b && s2 == 0 && s3 == 0 && s4 == 0 && s5 == 0;
    let is_blocked_6to4 = s0 == 0x2002
        && is_blocked_ipv4(Ipv4Addr::new(
            (s1 >> 8) as u8,
            s1 as u8,
            (s2 >> 8) as u8,
            s2 as u8,
        ));

    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_link_local
        || is_unique_local
        || is_nat64
        || is_blocked_6to4
}

fn is_blocked_domain(domain: &str) -> bool {
    let normalized = normalize_host(domain);
    normalized == "localhost"
        || normalized.ends_with(".localhost")
        || normalized == "metadata.google.internal"
        || normalized == "metadata.goog"
        || normalized == "metadata.azure.internal"
        || normalized == "metadata"
        || normalized.ends_with(".internal")
        || normalized.ends_with(".local")
}
