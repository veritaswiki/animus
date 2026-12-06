//! Simon Willison Lethal Trifecta egress guard, Anthropic-style actionable MCP errors
//! (valid options + remediation, zero secret echo), and structured tool-result clearing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use animus_protocol::security::RedactionPipeline;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::context::{spill_and_truncate_output, truncate_middle};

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
            if let Some(host) = url.host_str() {
                let lower = host.to_ascii_lowercase();
                if is_blocked_metadata_host(&lower)
                    && !policy.allowed_egress_domains.contains(&lower)
                {
                    return Err(ActionableMcpError {
                        code: "TRIFECTA_EGRESS_BLOCKED".to_string(),
                        summary: format!(
                            "MCP call {server}/{tool} blocked: target host {lower} is a restricted metadata/link-local endpoint"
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
                let lower = host.to_ascii_lowercase();
                if !policy.allowed_egress_domains.contains(&lower) {
                    return Err(ActionableMcpError {
                        code: "EGRESS_DOMAIN_DENIED".to_string(),
                        summary: format!(
                            "MCP call {server}/{tool} denied: outbound host {lower} is not in allowed_egress_domains"
                        ),
                        valid_options: policy.allowed_egress_domains.iter().cloned().collect(),
                        remediation: "Route outbound requests through an allowlisted domain or update TrifectaEgressPolicy.allowed_egress_domains.".to_string(),
                    });
                }
            }
        }
    }

    if policy.block_secret_with_egress && !urls.is_empty() {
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

fn collect_urls_from_json(value: &serde_json::Value, out: &mut Vec<Url>) {
    match value {
        serde_json::Value::String(s) => {
            for token in s.split_whitespace() {
                let trimmed =
                    token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | ',' | ';'));
                if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                    if let Ok(u) = Url::parse(trimmed) {
                        out.push(u);
                    }
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_urls_from_json(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values() {
                collect_urls_from_json(v, out);
            }
        }
        _ => {}
    }
}

fn is_blocked_metadata_host(host: &str) -> bool {
    host == "169.254.169.254"
        || host == "metadata.google.internal"
        || host == "metadata.goog"
        || host.starts_with("169.254.")
        || host.starts_with("fe80:")
        || host.starts_with("[fe80:")
}
