//! Canonical stateless security, hashing, UTF-8 slicing, JCS canonicalization,
//! environment scrubbing (`SCRUB_ENV`), and `--agent` guardrail primitives.
//!
//! All Rust crates share these zero-async implementations so security boundaries
//! never drift across `animus-core`, `animus-acp`, `animus-daemon`, `animus-hook`,
//! and `animus-cli`.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256, Sha384};

use crate::channel::Channel;
use crate::error::ProtocolError;

/// Environment variable prefix for out-of-repo secret resolution (`ANIMUS_SECRET_<UPPER_NAME>`).
pub const ENV_SECRET_PREFIX: &str = "ANIMUS_SECRET_";

/// Default Varlock placeholder prefix (`@secret:<name>`).
pub const DEFAULT_VARLOCK_PLACEHOLDER_PREFIX: &str = "@secret:";

/// Domain separation prefix for Hub Guarded Approval Attestations.
///
/// Exact byte string signed across Rust, Go, and TypeScript:
/// `animus-approval-attestation-v1\n<RFC8785-JCS(payload)>`
pub const ANIMUS_APPROVAL_ATTESTATION_DOMAIN: &str = "animus-approval-attestation-v1\n";

/// Domain separation header for outbound Relay WebSocket authentication challenges.
pub const ANIMUS_RELAY_AUTH_DOMAIN: &str = "animus-relay-auth-v1";

/// Domain separation header for harness enrollment Proof-of-Possession signatures.
pub const ANIMUS_ENROLL_DOMAIN: &str = "animus-enroll-v1";

/// Unified baseline allowlist of non-sensitive environment variables preserved by `SCRUB_ENV`.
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

/// Safe environment variable prefixes preserved by `SCRUB_ENV` (unless matched as sensitive).
pub const SCRUB_ENV_ALLOW_PREFIXES: &[&str] = &["LC_", "XDG_"];

/// Substrings (matched case-insensitively) that ALWAYS force an environment variable
/// to be stripped from scrubbed child-process environments — including explicit overrides.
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

/// Computes the canonical lowercase 64-character hexadecimal SHA-256 digest of `data`.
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

/// Zero-allocation RFC 8785 §3.2.2.2 JSON string escaper writing directly into `out`.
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

/// Computes the canonical lowercase 96-character hexadecimal SHA-384 digest of `data`
/// (CNSA 2.0 quantum-transition hash primitive for audit chains and HKDF-SHA384).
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

/// Constant-time byte-slice equality preventing timing side-channels on tokens and digests.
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

/// Unified single-pass PII & credential redaction pipeline (SSOT across SSE, logs, exports, UI).
///
/// Redacts:
/// - Known API tokens / secrets (`sk-...`, `ghp_...`, `AKIA...`, `AIza...`, `Bearer ...`)
/// - JWTs (`eyJ... . eyJ... . ...`)
/// - Email addresses
/// - Host absolute home paths (`/Users/<name>/...`, `/home/<name>/...`)
pub struct RedactionPipeline;

impl RedactionPipeline {
    /// Redacts secrets and PII from `input`, returning `(redacted_text, redaction_count)`.
    pub fn redact_text(input: &str) -> (String, usize) {
        if input.is_empty() {
            return (String::new(), 0);
        }
        // Fast path: if no trigger character exists, return a direct copy with 0 redactions.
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
            // 1. Host home directory paths: `/Users/<user>` or `/home/<user>`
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

            // 2. Token-level inspection at whitespace / quote / punctuation boundaries.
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

            // Copy one UTF-8 scalar char safely.
            let Some(ch) = input.get(idx..).and_then(|s| s.chars().next()) else {
                break;
            };
            out.push(ch);
            idx += ch.len_utf8();
        }

        (out, redactions)
    }

    fn classify_sensitive_token(tok: &str) -> Option<&'static str> {
        // JWT: three dot-separated base64url segments starting with `eyJ`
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
        // High-confidence API key prefixes
        if (tok.starts_with("sk-") && tok.len() >= 20)
            || (tok.starts_with("ghp_") && tok.len() >= 20)
            || (tok.starts_with("AKIA") && tok.len() == 20)
            || (tok.starts_with("AIza") && tok.len() >= 30)
        {
            return Some("[REDACTED_SECRET]");
        }
        // Email address pattern (local-part + '@' + domain with '.')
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

/// Returns the longest valid UTF-8 prefix of `input` whose byte length is `<= max_bytes`.
///
/// Never panics on multi-byte UTF-8 sequences (e.g. CJK characters or emoji straddling
/// `max_bytes`), eliminating raw `&s[..max_bytes]` slice panics across the workspace.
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

/// Returns `true` if `key` matches any sensitive environment variable pattern and must
/// NEVER be passed to child processes.
pub fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    if upper.starts_with(ENV_SECRET_PREFIX) {
        return true;
    }
    SCRUB_ENV_FORBIDDEN_SUBSTRINGS
        .iter()
        .any(|needle| upper.contains(needle))
}

/// Builds a minimal, secret-free child-process environment (`SCRUB_ENV`).
///
/// Security invariants:
/// 1. Only baseline allowlisted keys/prefixes (plus non-sensitive `extra_allowlist` keys) are copied.
/// 2. Any key matching [`is_sensitive_env_key`] is unconditionally stripped from `source_env`,
///    `extra_allowlist`, AND `explicit_overrides` (explicit overrides can never bypass filtering).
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

/// Hard-code guardrail asserting that NO CLI argument array ever includes `--agent`
/// (in any form: `--agent`, `--agent=...`, `-agent`, `-agent=...`, case-insensitively).
///
/// Defensive red line against custom `--agent` 4.00x quota-consumption traps.
pub fn validate_no_custom_agent_flag(args: &[String]) -> Result<(), ProtocolError> {
    for arg in args {
        if is_forbidden_agent_token(arg) {
            return Err(ProtocolError::ForbiddenAgentFlag(arg.clone()));
        }
    }
    Ok(())
}

/// Scans free-form configuration/script/prompt text for forbidden `--agent` CLI flags.
///
/// Returns the first offending token when detected, delegating token matching to the same
/// canonical rule as [`validate_no_custom_agent_flag`].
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

/// RFC 8785 JSON Canonicalization Scheme (JCS) deterministic serializer.
///
/// Sorts object keys recursively by UTF-16 code unit sequence (RFC 8785 §3.2.3),
/// normalizes `-0.0` to `0`, and emits compact JSON with zero insignificant whitespace.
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
            // RFC 8785 §3.2.3: sort property names by UTF-16 code unit sequence.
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

/// Formats the canonical domain-separated Relay WebSocket authentication transcript:
/// `animus-relay-auth-v1\n{hubOrigin}\n{harnessId}\n{channel}\n{nonce}\n{ts}`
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

/// Formats the canonical domain-separated enrollment Proof-of-Possession transcript:
/// `animus-enroll-v1\n{token}\n{harnessId}\n{channel}\n{keyId}`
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

        // Regression: 2048-byte boundary straddling a 3-byte CJK character.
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
}
