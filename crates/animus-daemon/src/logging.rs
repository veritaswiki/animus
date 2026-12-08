use std::io::{self, Write};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

pub const ENV_ANIMUS_LOG_FORMAT: &str = "ANIMUS_LOG_FORMAT";
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";
pub const DEFAULT_SERVICE_NAME: &str = "animus-daemon";
pub const REPO_NAME: &str = "animus";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogOutputFormat {
    Text,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredLogEvent {
    pub ts: String,
    pub service: String,
    pub repo: String,
    pub level: String,
    pub event: String,
    pub task_id: Option<String>,
    pub latency_ms: Option<u64>,
    pub error_code: Option<String>,
}

impl StructuredLogEvent {
    pub fn new(level: impl Into<String>, event: impl Into<String>) -> Self {
        Self {
            ts: Utc::now().to_rfc3339(),
            service: DEFAULT_SERVICE_NAME.to_string(),
            repo: REPO_NAME.to_string(),
            level: level.into(),
            event: event.into(),
            task_id: None,
            latency_ms: None,
            error_code: None,
        }
    }

    pub fn with_service(mut self, service: impl Into<String>) -> Self {
        self.service = service.into();
        self
    }

    pub fn with_task_id(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }

    pub fn with_latency_ms(mut self, latency_ms: u64) -> Self {
        self.latency_ms = Some(latency_ms);
        self
    }

    pub fn with_error_code(mut self, error_code: impl Into<String>) -> Self {
        self.error_code = Some(error_code.into());
        self
    }
}

pub fn parse_log_format(raw: Option<&str>) -> LogOutputFormat {
    match raw.map(str::trim) {
        Some(value) if value.eq_ignore_ascii_case("json") => LogOutputFormat::Json,
        _ => LogOutputFormat::Text,
    }
}

pub fn log_format_from_env() -> LogOutputFormat {
    let raw = std::env::var(ENV_ANIMUS_LOG_FORMAT).ok();
    parse_log_format(raw.as_deref())
}

pub fn redact_log_text(input: &str) -> String {
    let step1 = redact_pem_blocks(input);
    let step2 = redact_cookie_headers(&step1);
    let step3 = redact_auth_schemes(&step2);
    let step4 = redact_kv_secrets(&step3);
    redact_prefixed_tokens(&step4)
}

pub fn format_structured_event_json(event: &StructuredLogEvent) -> String {
    let sanitized = StructuredLogEvent {
        ts: redact_log_text(&event.ts),
        service: redact_log_text(&event.service),
        repo: REPO_NAME.to_string(),
        level: redact_log_text(&event.level),
        event: redact_log_text(&event.event),
        task_id: event.task_id.as_deref().map(redact_log_text),
        latency_ms: event.latency_ms,
        error_code: event.error_code.as_deref().map(redact_log_text),
    };
    let serialized = serde_json::to_string(&sanitized).unwrap_or_else(|_| {
        format!(
            r#"{{"ts":"{}","service":"{}","repo":"{}","level":"ERROR","event":"log.serialization_failed","task_id":null,"latency_ms":null,"error_code":"LOG_SERIALIZATION_FAILED"}}"#,
            Utc::now().to_rfc3339(),
            DEFAULT_SERVICE_NAME,
            REPO_NAME
        )
    });
    redact_log_text(&serialized)
}

pub fn emit_structured_event(event: &StructuredLogEvent) {
    let line = format_structured_event_json(event);
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "{line}");
}

#[derive(Debug, Clone, Copy)]
pub struct RedactingStderrWriter {
    format: LogOutputFormat,
}

impl RedactingStderrWriter {
    pub fn new(format: LogOutputFormat) -> Self {
        Self { format }
    }

    pub fn from_env() -> Self {
        Self::new(log_format_from_env())
    }

    pub fn format(&self) -> LogOutputFormat {
        self.format
    }

    pub fn transform_line(&self, raw: &str) -> String {
        let redacted = redact_log_text(raw);
        match self.format {
            LogOutputFormat::Text => redacted,
            LogOutputFormat::Json => {
                let trimmed = redacted.trim();
                if trimmed.is_empty() {
                    return String::new();
                }
                if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
                    return trimmed.to_string();
                }
                let level = infer_log_level(trimmed);
                let event = StructuredLogEvent::new(level, trimmed);
                format_structured_event_json(&event)
            }
        }
    }
}

pub struct RedactingStderrGuard {
    writer: RedactingStderrWriter,
    buf: Vec<u8>,
}

impl RedactingStderrGuard {
    fn new(format: LogOutputFormat) -> Self {
        Self {
            writer: RedactingStderrWriter::new(format),
            buf: Vec::new(),
        }
    }

    fn flush_complete_lines(&mut self) -> io::Result<()> {
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            let raw = String::from_utf8_lossy(&line_bytes);
            let without_nl = raw.trim_end_matches(['\r', '\n']);
            let out = self.writer.transform_line(without_nl);
            let mut stderr = io::stderr().lock();
            writeln!(stderr, "{out}")?;
        }
        Ok(())
    }

    fn flush_remaining(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let remaining = std::mem::take(&mut self.buf);
        let raw = String::from_utf8_lossy(&remaining);
        let out = self.writer.transform_line(&raw);
        let mut stderr = io::stderr().lock();
        write!(stderr, "{out}")?;
        stderr.flush()
    }
}

impl Write for RedactingStderrGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        self.flush_complete_lines()?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_complete_lines()?;
        self.flush_remaining()
    }
}

impl Drop for RedactingStderrGuard {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

impl<'a> MakeWriter<'a> for RedactingStderrWriter {
    type Writer = RedactingStderrGuard;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingStderrGuard::new(self.format)
    }
}

pub fn init_daemon_logging(default_level: &str) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));
    let writer = RedactingStderrWriter::from_env();
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(writer)
        .try_init();
}

fn infer_log_level(line: &str) -> &'static str {
    if line.contains(" ERROR ") || line.starts_with("ERROR") {
        "ERROR"
    } else if line.contains(" WARN ") || line.starts_with("WARN") {
        "WARN"
    } else if line.contains(" DEBUG ") || line.starts_with("DEBUG") {
        "DEBUG"
    } else if line.contains(" TRACE ") || line.starts_with("TRACE") {
        "TRACE"
    } else {
        "INFO"
    }
}

fn is_word_boundary_before(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    match bytes.get(idx.saturating_sub(1)) {
        Some(b) => !(b.is_ascii_alphanumeric() || *b == b'_'),
        None => true,
    }
}

fn starts_with_ignore_ascii_case(bytes: &[u8], idx: usize, pattern: &[u8]) -> bool {
    match bytes.get(idx..idx.saturating_add(pattern.len())) {
        Some(slice) => slice.eq_ignore_ascii_case(pattern),
        None => false,
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=' | b'~' | b':')
}

fn redact_pem_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let bytes = input.as_bytes();
    while cursor < bytes.len() {
        let Some(rest) = input.get(cursor..) else {
            break;
        };
        let Some(rel_begin) = rest.find("-----BEGIN ") else {
            out.push_str(rest);
            break;
        };
        let begin_idx = cursor.saturating_add(rel_begin);
        let Some(after_begin) = input.get(begin_idx..) else {
            out.push_str(rest);
            break;
        };
        let after_marker = after_begin.get(11..).unwrap_or("");
        let Some(rel_tail) = after_marker.find("PRIVATE KEY-----") else {
            let advance = begin_idx.saturating_add(11);
            if let Some(chunk) = input.get(cursor..advance) {
                out.push_str(chunk);
            }
            cursor = advance;
            continue;
        };
        let header_prefix = after_marker.get(..rel_tail).unwrap_or("");
        if header_prefix.contains('\n') || header_prefix.contains('\r') {
            let advance = begin_idx.saturating_add(11);
            if let Some(chunk) = input.get(cursor..advance) {
                out.push_str(chunk);
            }
            cursor = advance;
            continue;
        }
        if let Some(prefix) = input.get(cursor..begin_idx) {
            out.push_str(prefix);
        }
        out.push_str(REDACTED_PLACEHOLDER);
        let body_start = begin_idx
            .saturating_add(11)
            .saturating_add(rel_tail)
            .saturating_add("PRIVATE KEY-----".len());
        let Some(after_header) = input.get(body_start..) else {
            break;
        };
        if let Some(rel_end) = after_header.find("-----END ") {
            let end_start = body_start.saturating_add(rel_end);
            let after_end_marker = input.get(end_start.saturating_add(9)..).unwrap_or("");
            if let Some(rel_end_tail) = after_end_marker.find("PRIVATE KEY-----") {
                cursor = end_start
                    .saturating_add(9)
                    .saturating_add(rel_end_tail)
                    .saturating_add("PRIVATE KEY-----".len());
                continue;
            }
        }
        cursor = bytes.len();
    }
    out
}

fn redact_cookie_headers(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;
    while i < bytes.len() {
        let matched_len = if is_word_boundary_before(bytes, i) {
            if starts_with_ignore_ascii_case(bytes, i, b"set-cookie:") {
                Some(11usize)
            } else if starts_with_ignore_ascii_case(bytes, i, b"cookie:") {
                Some(7usize)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(hdr_len) = matched_len {
            let val_start = i.saturating_add(hdr_len);
            let mut ws_end = val_start;
            while let Some(b) = bytes.get(ws_end) {
                if *b == b' ' || *b == b'\t' {
                    ws_end = ws_end.saturating_add(1);
                } else {
                    break;
                }
            }
            let mut val_end = ws_end;
            while let Some(b) = bytes.get(val_end) {
                if matches!(*b, b'\r' | b'\n' | b'"') {
                    break;
                }
                val_end = val_end.saturating_add(1);
            }
            if let Some(prefix) = input.get(last..ws_end) {
                out.push_str(prefix);
            }
            out.push_str(REDACTED_PLACEHOLDER);
            last = val_end;
            i = val_end;
            continue;
        }
        i = i.saturating_add(1);
    }
    if let Some(tail) = input.get(last..) {
        out.push_str(tail);
    }
    out
}

fn redact_auth_schemes(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;
    while i < bytes.len() {
        let scheme_len = if is_word_boundary_before(bytes, i) {
            if starts_with_ignore_ascii_case(bytes, i, b"bearer ") {
                Some(7usize)
            } else if starts_with_ignore_ascii_case(bytes, i, b"basic ") {
                Some(6usize)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(len) = scheme_len {
            let mut tok_start = i.saturating_add(len);
            while let Some(b) = bytes.get(tok_start) {
                if *b == b' ' || *b == b'\t' {
                    tok_start = tok_start.saturating_add(1);
                } else {
                    break;
                }
            }
            let mut tok_end = tok_start;
            while let Some(b) = bytes.get(tok_end) {
                if b.is_ascii_whitespace()
                    || matches!(*b, b'"' | b'\'' | b',' | b';' | b'}' | b']' | b')')
                {
                    break;
                }
                tok_end = tok_end.saturating_add(1);
            }
            if tok_end > tok_start {
                if let Some(prefix) = input.get(last..tok_start) {
                    out.push_str(prefix);
                }
                out.push_str(REDACTED_PLACEHOLDER);
                last = tok_end;
                i = tok_end;
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    if let Some(tail) = input.get(last..) {
        out.push_str(tail);
    }
    out
}

fn redact_kv_secrets(input: &str) -> String {
    const KEYS: [&[u8]; 9] = [
        b"access_token",
        b"refresh_token",
        b"client_secret",
        b"private_key",
        b"password",
        b"api_key",
        b"apikey",
        b"secret",
        b"token",
    ];
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;
    while i < bytes.len() {
        let mut matched_key: Option<usize> = None;
        if is_word_boundary_before(bytes, i) {
            for key in KEYS {
                if starts_with_ignore_ascii_case(bytes, i, key) {
                    matched_key = Some(key.len());
                    break;
                }
            }
        }
        if let Some(key_len) = matched_key {
            let mut pos = i.saturating_add(key_len);
            if matches!(bytes.get(pos), Some(b'"' | b'\'')) {
                pos = pos.saturating_add(1);
            }
            while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
                pos = pos.saturating_add(1);
            }
            if matches!(bytes.get(pos), Some(b'=' | b':')) {
                pos = pos.saturating_add(1);
                while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
                    pos = pos.saturating_add(1);
                }
                let quote = match bytes.get(pos) {
                    Some(b'"') => {
                        pos = pos.saturating_add(1);
                        Some(b'"')
                    }
                    Some(b'\'') => {
                        pos = pos.saturating_add(1);
                        Some(b'\'')
                    }
                    _ => None,
                };
                let val_start = pos;
                let mut val_end = val_start;
                if let Some(q) = quote {
                    while let Some(b) = bytes.get(val_end) {
                        if *b == q || *b == b'\r' || *b == b'\n' {
                            break;
                        }
                        val_end = val_end.saturating_add(1);
                    }
                } else {
                    while let Some(b) = bytes.get(val_end) {
                        if b.is_ascii_whitespace()
                            || matches!(
                                *b,
                                b'&' | b';' | b',' | b'}' | b']' | b')' | b'"' | b'\''
                            )
                        {
                            break;
                        }
                        val_end = val_end.saturating_add(1);
                    }
                }
                if val_end > val_start {
                    if let Some(prefix) = input.get(last..val_start) {
                        out.push_str(prefix);
                    }
                    out.push_str(REDACTED_PLACEHOLDER);
                    last = val_end;
                    i = val_end;
                    continue;
                }
            }
        }
        i = i.saturating_add(1);
    }
    if let Some(tail) = input.get(last..) {
        out.push_str(tail);
    }
    out
}

fn redact_prefixed_tokens(input: &str) -> String {
    const PREFIXES: [&[u8]; 8] = [
        b"sk-",
        b"ghp_",
        b"gho_",
        b"ghu_",
        b"ghs_",
        b"AIza",
        b"xoxb-",
        b"xoxp-",
    ];
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;
    while i < bytes.len() {
        let mut matched_prefix: Option<usize> = None;
        if is_word_boundary_before(bytes, i) {
            for prefix in PREFIXES {
                if bytes
                    .get(i..i.saturating_add(prefix.len()))
                    .is_some_and(|s| s == prefix)
                {
                    matched_prefix = Some(prefix.len());
                    break;
                }
            }
        }
        if let Some(prefix_len) = matched_prefix {
            let body_start = i.saturating_add(prefix_len);
            let mut end = body_start;
            while let Some(b) = bytes.get(end) {
                if is_token_char(*b) {
                    end = end.saturating_add(1);
                } else {
                    break;
                }
            }
            if end.saturating_sub(body_start) >= 4 {
                if let Some(prefix) = input.get(last..i) {
                    out.push_str(prefix);
                }
                out.push_str(REDACTED_PLACEHOLDER);
                last = end;
                i = end;
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    if let Some(tail) = input.get(last..) {
        out.push_str(tail);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_auth_headers_and_cookies() {
        let raw = format!(
            "Authorization: Bearer {} | Basic {} | Cookie: session=abc123; theme=dark\nSet-Cookie: sid=xyz789",
            "tok_demo_987654321", "dXNlcjpwYXNz"
        );
        let out = redact_log_text(&raw);
        assert!(!out.contains("tok_demo_987654321"));
        assert!(!out.contains("dXNlcjpwYXNz"));
        assert!(!out.contains("session=abc123"));
        assert!(!out.contains("sid=xyz789"));
        assert!(out.contains("Bearer [REDACTED]"));
        assert!(out.contains("Basic [REDACTED]"));
        assert!(out.contains("Cookie: [REDACTED]"));
        assert!(out.contains("Set-Cookie: [REDACTED]"));
    }

    #[test]
    fn redacts_prefixed_keys_and_kv_pairs() {
        let sk = concat!("sk-", "proj_demo_1234567890");
        let ghp = concat!("ghp_", "demoToken0123456789");
        let gho = concat!("gho_", "oauthDemo0123456789");
        let aiza = concat!("AIza", "SyDemoKey0123456789");
        let xoxb = concat!("xoxb-", "12345-demo-slack");
        let raw = format!(
            "keys {sk} {ghp} {gho} {aiza} {xoxb} password=hunter2 token=abc999 secret=\"s3cr3t\" api_key=mykey42"
        );
        let out = redact_log_text(&raw);
        for forbidden in [
            sk, ghp, gho, aiza, xoxb, "hunter2", "abc999", "s3cr3t", "mykey42",
        ] {
            assert!(!out.contains(forbidden), "leaked secret: {forbidden}");
        }
        assert!(out.contains("password=[REDACTED]"));
        assert!(out.contains("token=[REDACTED]"));
        assert!(out.contains("secret=\"[REDACTED]\""));
        assert!(out.contains("api_key=[REDACTED]"));
    }

    #[test]
    fn redacts_pem_private_key_blocks_closed_and_truncated() {
        let pem = format!(
            "before {}RSA {}MIIEowIBAAKCAQEAdemo{}RSA {} after",
            "-----BEGIN ", "PRIVATE KEY-----\n", "\n-----END ", "PRIVATE KEY-----"
        );
        let out = redact_log_text(&pem);
        assert!(!out.contains("MIIEowIBAAKCAQEAdemo"));
        assert_eq!(out, "before [REDACTED] after");

        let truncated = format!(
            "prefix {}EC {}MHcCAQEEIdemoTruncated",
            "-----BEGIN ", "PRIVATE KEY-----\n"
        );
        let out_trunc = redact_log_text(&truncated);
        assert!(!out_trunc.contains("MHcCAQEEIdemoTruncated"));
        assert_eq!(out_trunc, "prefix [REDACTED]");
    }

    #[test]
    fn formats_structured_event_json_with_required_fields_and_redaction() {
        let leaked_token = concat!("sk-", "leak_test_999999");
        let ev = StructuredLogEvent::new("ERROR", format!("auth failed with {leaked_token}"))
            .with_task_id("task-42")
            .with_latency_ms(128)
            .with_error_code("DAEMON_AUTH_FAILED");
        let json_line = format_structured_event_json(&ev);
        assert!(!json_line.contains(leaked_token));

        let parsed: serde_json::Value =
            serde_json::from_str(&json_line).expect("structured log must be valid JSON");
        assert!(parsed.get("ts").and_then(|v| v.as_str()).is_some());
        assert_eq!(
            parsed.get("service").and_then(|v| v.as_str()),
            Some("animus-daemon")
        );
        assert_eq!(parsed.get("repo").and_then(|v| v.as_str()), Some("animus"));
        assert_eq!(parsed.get("level").and_then(|v| v.as_str()), Some("ERROR"));
        assert_eq!(
            parsed.get("event").and_then(|v| v.as_str()),
            Some("auth failed with [REDACTED]")
        );
        assert_eq!(
            parsed.get("task_id").and_then(|v| v.as_str()),
            Some("task-42")
        );
        assert_eq!(parsed.get("latency_ms").and_then(|v| v.as_u64()), Some(128));
        assert_eq!(
            parsed.get("error_code").and_then(|v| v.as_str()),
            Some("DAEMON_AUTH_FAILED")
        );
    }

    #[test]
    fn parses_log_format_env_with_text_fallback() {
        assert_eq!(parse_log_format(Some("json")), LogOutputFormat::Json);
        assert_eq!(parse_log_format(Some(" JSON ")), LogOutputFormat::Json);
        assert_eq!(parse_log_format(Some("text")), LogOutputFormat::Text);
        assert_eq!(parse_log_format(Some("unknown")), LogOutputFormat::Text);
        assert_eq!(parse_log_format(None), LogOutputFormat::Text);
    }

    #[test]
    fn writer_transforms_lines_in_text_and_json_modes() {
        let token = concat!("ghp_", "writerToken999999");
        let text_writer = RedactingStderrWriter::new(LogOutputFormat::Text);
        let text_out = text_writer.transform_line(&format!("INFO sync token={token}"));
        assert!(!text_out.contains(token));
        assert!(text_out.contains("[REDACTED]"));

        let json_writer = RedactingStderrWriter::new(LogOutputFormat::Json);
        let json_out = json_writer.transform_line(&format!("ERROR failed Bearer {token}"));
        assert!(!json_out.contains(token));
        let parsed: serde_json::Value =
            serde_json::from_str(&json_out).expect("json mode output must be valid JSON");
        assert_eq!(parsed.get("repo").and_then(|v| v.as_str()), Some("animus"));
        assert_eq!(parsed.get("level").and_then(|v| v.as_str()), Some("ERROR"));
    }
}
