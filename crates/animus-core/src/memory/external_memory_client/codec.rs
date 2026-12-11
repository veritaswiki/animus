use animus_protocol::security::truncate_utf8_bytes;
use chrono::Utc;

use crate::error::CoreError;
use crate::memory::spi::MemoryRecord;

const MAX_MCP_SESSION_ID_BYTES: usize = 256;
const DEFAULT_RECALL_SCORE: f64 = 0.8;

pub(super) fn validate_mcp_session_id(raw: &str) -> Result<String, CoreError> {
    let valid = !raw.is_empty()
        && raw.len() <= MAX_MCP_SESSION_ID_BYTES
        && raw.bytes().all(|b| (0x21..=0x7E).contains(&b));
    if !valid {
        return Err(CoreError::MemoryError(
            "external memory mcp initialize returned invalid Mcp-Session-Id".to_string(),
        ));
    }
    Ok(raw.to_string())
}

pub(super) fn inspect_mcp_response(
    tool_name: &str,
    attempt: usize,
    body: serde_json::Value,
) -> Result<Option<serde_json::Value>, CoreError> {
    if let Some(err) = body.get("error") {
        let code = err.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("external memory mcp tool error");
        if attempt == 0 && msg.to_ascii_lowercase().contains("session") {
            return Ok(None);
        }
        if code == -32003 {
            return Err(CoreError::Unauthorized(format!(
                "external memory {tool_name}: {msg}"
            )));
        }
        return Err(CoreError::MemoryError(format!(
            "external memory {tool_name} error ({code}): {msg}"
        )));
    }
    if body
        .get("result")
        .and_then(|r| r.get("isError"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Err(CoreError::MemoryError(format!(
            "external memory {tool_name} returned isError=true"
        )));
    }
    Ok(Some(body))
}

pub(super) fn clamp_recall_score(score: Option<f64>) -> f64 {
    match score {
        Some(v) if v.is_finite() => v.clamp(0.0, 1.0),
        _ => DEFAULT_RECALL_SCORE,
    }
}

pub(crate) fn parse_recall_hits(
    body: &serde_json::Value,
    space: &str,
    limit: usize,
) -> Vec<MemoryRecord> {
    body.get("hits")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .take(limit)
        .map(|h| {
            let id = h
                .get("atom_id")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let raw = h
                .get("clause")
                .or_else(|| h.get("summary"))
                .or_else(|| h.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            MemoryRecord {
                id: id.clone(),
                title: format!("memory:{id}"),
                content: truncate_utf8_bytes(raw, 1024).to_string(),
                space_id: Some(space.to_string()),
                confidence: clamp_recall_score(h.get("score").and_then(|v| v.as_f64())),
                cas_hash: None,
                tags: vec!["external-memory".to_string()],
                created_at: Utc::now(),
            }
        })
        .collect()
}
