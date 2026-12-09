use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256, Sha384};

use crate::channel::Channel;
use crate::error::ProtocolError;

pub const ENV_SECRET_PREFIX: &str = "ANIMUS_SECRET_";

pub const DEFAULT_VARLOCK_PLACEHOLDER_PREFIX: &str = "@secret:";

pub const ANIMUS_APPROVAL_ATTESTATION_DOMAIN: &str = "animus-approval-attestation-v1\n";

pub const ANIMUS_RELAY_AUTH_DOMAIN: &str = "animus-relay-auth-v1";

pub const ANIMUS_ENROLL_DOMAIN: &str = "animus-enroll-v1";

pub const SCRUB_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TZ",
    "TMPDIR",
    "TEMP",
    "TMP",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "ANIMUS_CHANNEL",
    "ANIMUS_PROFILE_DIR",
];

pub const SCRUB_ENV_ALLOW_PREFIXES: &[&str] = &["LC_", "XDG_"];

pub const SCRUB_ENV_FORBIDDEN_SUBSTRINGS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "API_KEY",
    "APIKEY",
    "PASSWORD",
    "PASSWD",
    "PRIVATE_KEY",
    "CREDENTIAL",
    "COOKIE",
    "AUTH",
    "CF_ACCESS",
    "CLOUDFLARE_",
    "OPENAI_",
    "ANTHROPIC_",
    "GEMINI_",
    "AWS_",
    "GITHUB_",
    "GH_TOKEN",
];

pub fn sha256_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

pub fn write_json_escaped_str(s: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    let bytes = s.as_bytes();
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let esc: Option<&str> = match b {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            0x08 => Some("\\b"),
            0x0c => Some("\\f"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x00..=0x1f => None,
            _ => continue,
        };
        if start < i {
            if let Some(chunk) = s.get(start..i) {
                out.push_str(chunk);
            }
        }
        if let Some(e) = esc {
            out.push_str(e);
        } else {
            out.push_str("\\u00");
            out.push(HEX[usize::from(b >> 4)] as char);
            out.push(HEX[usize::from(b & 0x0f)] as char);
        }
        start = i + 1;
    }
    if start < s.len() {
        if let Some(tail) = s.get(start..) {
            out.push_str(tail);
        }
    }
    out.push('"');
}

pub fn sha384_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha384::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(96);
    for byte in digest {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn detect_leaked_secret_in_value(value: &serde_json::Value) -> Option<&'static str> {
    match value {
        serde_json::Value::String(s) => detect_leaked_secret_in_str(s),
        serde_json::Value::Array(items) => items.iter().find_map(detect_leaked_secret_in_value),
        serde_json::Value::Object(map) => map.values().find_map(detect_leaked_secret_in_value),
        _ => None,
    }
}

pub fn detect_leaked_secret_in_str(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    if trimmed.starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
        return None;
    }

    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return Some("private_key_block");
    }

    for token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ',' | ';' | '(' | ')' | '{' | '}')
    }) {
        if token.starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
            continue;
        }
        if let Some(kind) = classify_secret_token(token) {
            return Some(kind);
        }
    }

    None
}

fn classify_secret_token(tok: &str) -> Option<&'static str> {
    if is_openai_or_anthropic_key(tok) {
        return Some("api_secret_key");
    }
    if is_github_token(tok) {
        return Some("github_token");
    }
    if is_aws_access_key(tok) {
        return Some("aws_access_key");
    }
    if is_google_api_key(tok) {
        return Some("google_api_key");
    }
    if is_slack_token(tok) {
        return Some("slack_token");
    }
    None
}

fn is_openai_or_anthropic_key(tok: &str) -> bool {
    let Some(rest) = tok.strip_prefix("sk-") else {
        return false;
    };
    let rest = rest
        .strip_prefix("proj-")
        .or_else(|| rest.strip_prefix("ant-"))
        .unwrap_or(rest);
    tok.len() >= 20
        && rest.len() >= 17
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_github_token(tok: &str) -> bool {
    if let Some(rest) = tok.strip_prefix("github_pat_") {
        return rest.len() >= 20 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    }
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return rest.len() >= 16 && rest.chars().all(|c| c.is_ascii_alphanumeric());
        }
    }
    false
}

fn is_aws_access_key(tok: &str) -> bool {
    tok.len() == 20
        && tok.strip_prefix("AKIA").is_some_and(|rest| {
            rest.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
}

fn is_google_api_key(tok: &str) -> bool {
    tok.len() >= 30
        && tok.strip_prefix("AIza").is_some_and(|rest| {
            rest.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

fn is_slack_token(tok: &str) -> bool {
    for prefix in ["xoxb-", "xoxa-", "xoxp-", "xoxr-", "xoxs-"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return rest.len() >= 10 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        }
    }
    false
}

pub struct RedactionPipeline;

impl RedactionPipeline {
    pub fn redact_text(input: &str) -> (String, usize) {
        if input.is_empty() {
            return (String::new(), 0);
        }
        let bytes = input.as_bytes();
        let has_trigger = bytes
            .iter()
            .any(|&b| matches!(b, b'@' | b'/' | b'_' | b'-' | b'.' | b' '));
        if !has_trigger {
            return (input.to_string(), 0);
        }

        let mut out = String::with_capacity(input.len());
        let mut redactions = 0usize;
        let mut idx = 0usize;

        while idx < bytes.len() {
            if bytes[idx] == b'/' {
                if let Some(tail) = input.get(idx..) {
                    let prefix_len = if tail.starts_with("/Users/") {
                        Some(7)
                    } else if tail.starts_with("/home/") {
                        Some(6)
                    } else {
                        None
                    };
                    if let Some(plen) = prefix_len {
                        if let (Some(prefix), Some(rest)) = (tail.get(..plen), tail.get(plen..)) {
                            let user_len = rest
                                .bytes()
                                .take_while(|&b| {
                                    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
                                })
                                .count();
                            if user_len > 0 {
                                out.push_str(prefix);
                                out.push_str("[REDACTED_USER]");
                                idx += plen + user_len;
                                redactions += 1;
                                continue;
                            }
                        }
                    }
                }
            }

            let is_boundary = idx == 0
                || bytes[idx - 1].is_ascii_whitespace()
                || matches!(
                    bytes[idx - 1],
                    b'"' | b'\'' | b'=' | b':' | b'(' | b'[' | b','
                );
            if is_boundary {
                if let Some(tail) = input.get(idx..) {
                    let tok_len = tail
                        .bytes()
                        .take_while(|&b| {
                            !b.is_ascii_whitespace()
                                && !matches!(
                                    b,
                                    b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}' | b'>'
                                )
                        })
                        .count();
                    if tok_len >= 6 {
                        if let Some(tok) = tail.get(..tok_len) {
                            if let Some(marker) = Self::classify_sensitive_token(tok) {
                                out.push_str(marker);
                                idx += tok_len;
                                redactions += 1;
                                continue;
                            }
                        }
                    }
                }
            }

            let Some(ch) = input.get(idx..).and_then(|s| s.chars().next()) else {
                break;
            };
            out.push(ch);
            idx += ch.len_utf8();
        }

        (out, redactions)
    }

    fn classify_sensitive_token(tok: &str) -> Option<&'static str> {
        if tok.starts_with("eyJ") && tok.len() >= 24 {
            let mut parts = tok.split('.');
            if let (Some(h), Some(p), Some(s), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            {
                if h.len() >= 8 && p.len() >= 8 && s.len() >= 8 {
                    return Some("[REDACTED_JWT]");
                }
            }
        }
        if classify_secret_token(tok).is_some() {
            return Some("[REDACTED_SECRET]");
        }
        if let Some((local, domain)) = tok.split_once('@') {
            if !local.is_empty()
                && domain.len() >= 4
                && !local.starts_with("secret")
                && local
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
                && domain.contains('.')
                && domain
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            {
                return Some("[REDACTED_EMAIL]");
            }
        }
        None
    }
}

pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input.get(..end).unwrap_or_default()
}

pub fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    if upper.starts_with(ENV_SECRET_PREFIX) {
        return true;
    }
    SCRUB_ENV_FORBIDDEN_SUBSTRINGS
        .iter()
        .any(|needle| upper.contains(needle))
}

pub fn scrub_env<I, S>(
    source_env: I,
    extra_allowlist: &[S],
    explicit_overrides: &BTreeMap<String, String>,
) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (String, String)>,
    S: AsRef<str>,
{
    let mut allowed: BTreeSet<&str> = SCRUB_ENV_ALLOWLIST.iter().copied().collect();
    for extra in extra_allowlist {
        let key = extra.as_ref();
        if !is_sensitive_env_key(key) {
            allowed.insert(key);
        }
    }

    let mut clean = BTreeMap::new();
    for (key, value) in source_env {
        if is_sensitive_env_key(&key) {
            continue;
        }
        let allowed_key = allowed.contains(key.as_str())
            || SCRUB_ENV_ALLOW_PREFIXES
                .iter()
                .any(|prefix| key.starts_with(prefix));
        if allowed_key {
            clean.insert(key, value);
        }
    }

    for (key, value) in explicit_overrides {
        if !is_sensitive_env_key(key) {
            clean.insert(key.clone(), value.clone());
        }
    }

    clean
}

pub fn validate_no_custom_agent_flag(args: &[String]) -> Result<(), ProtocolError> {
    for arg in args {
        if is_forbidden_agent_token(arg) {
            return Err(ProtocolError::ForbiddenAgentFlag(arg.clone()));
        }
    }
    Ok(())
}

pub fn contains_forbidden_agent_flag_in_text(text: &str) -> Option<String> {
    for token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '[' | ']' | '(' | ')')
    }) {
        if is_forbidden_agent_token(token) {
            return Some(token.to_string());
        }
    }
    None
}

fn is_forbidden_agent_token(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    lower == "--agent"
        || lower.starts_with("--agent=")
        || lower == "-agent"
        || lower.starts_with("-agent=")
}

pub fn canonicalize_json_jcs(value: &serde_json::Value) -> String {
    let mut out = String::new();
    write_jcs(value, &mut out);
    out
}

fn write_jcs(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                if f == 0.0 {
                    out.push('0');
                } else {
                    out.push_str(&serde_json::to_string(&f).unwrap_or_else(|_| n.to_string()));
                }
            } else {
                out.push_str(&n.to_string());
            }
        }
        serde_json::Value::String(s) => {
            out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()));
        }
        serde_json::Value::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_jcs(item, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            out.push('{');
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            for (i, (k, v)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string()));
                out.push(':');
                write_jcs(v, out);
            }
            out.push('}');
        }
    }
}

pub fn format_relay_auth_transcript(
    hub_origin: &str,
    harness_id: &str,
    channel: Channel,
    nonce: &str,
    ts: i64,
) -> String {
    format!(
        "{ANIMUS_RELAY_AUTH_DOMAIN}\n{hub_origin}\n{harness_id}\n{}\n{nonce}\n{ts}",
        channel.as_str()
    )
}

pub fn format_enroll_pop_transcript(
    token: &str,
    harness_id: &str,
    channel: Channel,
    key_id: &str,
) -> String {
    format!(
        "{ANIMUS_ENROLL_DOMAIN}\n{token}\n{harness_id}\n{}\n{key_id}",
        channel.as_str()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_matches_rfc_test_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn truncate_utf8_bytes_never_panics_on_multibyte_boundaries() {
        let cjk = "你好世界Animus🚀";
        assert_eq!(truncate_utf8_bytes(cjk, 0), "");
        assert_eq!(truncate_utf8_bytes(cjk, 1), "");
        assert_eq!(truncate_utf8_bytes(cjk, 2), "");
        assert_eq!(truncate_utf8_bytes(cjk, 3), "你");
        assert_eq!(truncate_utf8_bytes(cjk, 5), "你");
        assert_eq!(truncate_utf8_bytes(cjk, 6), "你好");
        assert_eq!(truncate_utf8_bytes(cjk, 100), cjk);

        let long = format!("{}中end", "a".repeat(2047));
        let truncated = truncate_utf8_bytes(&long, 2048);
        assert_eq!(truncated.len(), 2047);
        assert!(truncated.is_char_boundary(truncated.len()));
    }

    #[test]
    fn scrub_env_filters_sensitive_keys_even_in_overrides_and_extra_allowlist() {
        let source = vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            (
                "ALL_PROXY".to_string(),
                "socks5://127.0.0.1:1080".to_string(),
            ),
            ("TEMP".to_string(), "/tmp".to_string()),
            ("XDG_CONFIG_HOME".to_string(), "/tmp/cfg".to_string()),
            ("LC_MESSAGES".to_string(), "C".to_string()),
            ("GEMINI_API_KEY".to_string(), "secret-1".to_string()),
            ("GEMINI_OAUTH".to_string(), "secret-2".to_string()),
            ("GOOGLE_AUTH_MODE".to_string(), "secret-3".to_string()),
            ("CF_ACCESS_CLIENT_ID".to_string(), "secret-4".to_string()),
            ("ANIMUS_SECRET_RELAY".to_string(), "secret-5".to_string()),
            ("OPENAI_KEY".to_string(), "secret-6".to_string()),
            ("CUSTOM_SAFE".to_string(), "ok".to_string()),
        ];

        let extra = vec!["CUSTOM_SAFE", "GEMINI_OAUTH", "GOOGLE_AUTH_MODE"];
        let mut overrides = BTreeMap::new();
        overrides.insert("ANIMUS_CHANNEL".to_string(), "dev".to_string());
        overrides.insert("GEMINI_API_KEY".to_string(), "leaked-override".to_string());
        overrides.insert("AUTH_TOKEN".to_string(), "leaked-token".to_string());

        let clean = scrub_env(source, &extra, &overrides);
        assert_eq!(clean.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(
            clean.get("ALL_PROXY").map(String::as_str),
            Some("socks5://127.0.0.1:1080")
        );
        assert_eq!(clean.get("TEMP").map(String::as_str), Some("/tmp"));
        assert_eq!(
            clean.get("XDG_CONFIG_HOME").map(String::as_str),
            Some("/tmp/cfg")
        );
        assert_eq!(clean.get("LC_MESSAGES").map(String::as_str), Some("C"));
        assert_eq!(clean.get("CUSTOM_SAFE").map(String::as_str), Some("ok"));
        assert_eq!(clean.get("ANIMUS_CHANNEL").map(String::as_str), Some("dev"));

        for forbidden in [
            "GEMINI_API_KEY",
            "GEMINI_OAUTH",
            "GOOGLE_AUTH_MODE",
            "CF_ACCESS_CLIENT_ID",
            "ANIMUS_SECRET_RELAY",
            "OPENAI_KEY",
            "AUTH_TOKEN",
        ] {
            assert!(
                !clean.contains_key(forbidden),
                "sensitive key '{forbidden}' must be stripped"
            );
        }
    }

    #[test]
    fn validate_no_custom_agent_flag_catches_all_variants() {
        assert!(validate_no_custom_agent_flag(&[
            "acp".to_string(),
            "--process-per-session".to_string()
        ])
        .is_ok());

        for bad in [
            "--agent",
            "--agent=custom",
            "-agent",
            "-AGENT=foo",
            " --Agent ",
        ] {
            let err = validate_no_custom_agent_flag(&["acp".to_string(), bad.to_string()])
                .expect_err("must reject custom agent flag");
            assert!(matches!(err, ProtocolError::ForbiddenAgentFlag(_)));
        }

        assert!(contains_forbidden_agent_flag_in_text("agy acp --process-per-session").is_none());
        assert!(contains_forbidden_agent_flag_in_text("args = [\"--AGENT=custom\"]").is_some());
        assert!(contains_forbidden_agent_flag_in_text("run agy -agent").is_some());
    }

    #[test]
    fn jcs_canonicalizes_nested_keys_and_negative_zero() {
        let value = serde_json::json!({
            "z": -0.0,
            "a": { "d": true, "b": [3, 2, 1], "c": null },
            "m": "hello"
        });
        assert_eq!(
            canonicalize_json_jcs(&value),
            r#"{"a":{"b":[3,2,1],"c":null,"d":true},"m":"hello","z":0}"#
        );
    }

    #[test]
    fn truncate_utf8_bytes_and_redactor_preserve_multibyte_boundaries() {
        let sample = "中文🚀边界test";
        for max_bytes in 0..=sample.len() + 2 {
            let prefix = truncate_utf8_bytes(sample, max_bytes);
            assert!(prefix.len() <= max_bytes);
            assert!(sample.starts_with(prefix));
        }

        let input = format!(
            "前置中文 {}user@example.com 后置🚀",
            ["/Us", "ers/alice/work "].concat()
        );
        let (redacted, count) = RedactionPipeline::redact_text(&input);
        assert_eq!(count, 2);
        assert!(redacted.contains("[REDACTED_USER]"));
        assert!(redacted.contains("[REDACTED_EMAIL]"));
        assert!(redacted.starts_with("前置中文 "));
        assert!(redacted.ends_with(" 后置🚀"));
    }

    #[test]
    fn ssot_secret_scanner_detects_tokens_and_ignores_varlock_placeholders() {
        let fake_sk = ["sk-", "1234567890abcdef1234567890"].concat();
        assert_eq!(
            detect_leaked_secret_in_str(&fake_sk),
            Some("api_secret_key")
        );
        let (redacted, hits) = RedactionPipeline::redact_text(&format!("key={fake_sk}"));
        assert_eq!(hits, 1);
        assert!(redacted.contains("[REDACTED_SECRET]"));
        assert_eq!(
            detect_leaked_secret_in_str("@secret:animus_relay_token"),
            None
        );
    }
}
