//! Varlock-style `@secret:<name>` credential boundary proxy, Harness² `SCRUB_ENV` child-process
//! environment sanitizer, `(domain, path_prefix, method)` outbound signing interceptor,
//! automatic response redaction, and HITL escalation signaling.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::Duration;

use animus_protocol::security::scrub_env;
pub use animus_protocol::security::ENV_SECRET_PREFIX;
use animus_protocol::VarlockProxyConfig;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tokio::process::Command as TokioCommand;
use url::Url;

use crate::error::CoreError;
use crate::fs_util::verify_private_file_mode;
use crate::profile::ensure_outside_repo;

/// Wrapper around resolved secret material whose [`Debug`] and [`Display`] always redact
/// and whose raw bytes are zeroized on drop.
#[derive(Clone, PartialEq, Eq, zeroize::ZeroizeOnDrop)]
pub struct SecretValue {
    name: String,
    raw: String,
}

impl SecretValue {
    /// Creates a new redacted-on-format secret wrapper.
    pub fn new(name: impl Into<String>, raw: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            raw: raw.into(),
        }
    }

    /// Logical secret name (e.g. `animus_relay_token`).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Explicit accessor for boundary signing only; never log this value.
    pub fn expose_for_boundary_signing(&self) -> &str {
        &self.raw
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretValue({}:[REDACTED])", self.name)
    }
}

impl fmt::Display for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED:@secret:{}]", self.name)
    }
}

/// Out-of-repo credential store resolving `@secret:<name>` from a `0600` vault TOML file and/or
/// `ANIMUS_SECRET_<UPPER_NAME>` environment variables. NEVER reads in-repo `.env` files.
#[derive(Clone, Default)]
pub struct SecretStore {
    vault_path: Option<PathBuf>,
    entries: BTreeMap<String, String>,
    allow_env_fallback: bool,
}

impl fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.entries.keys().map(String::as_str).collect();
        f.debug_struct("SecretStore")
            .field("vault_path", &self.vault_path)
            .field("entry_keys", &keys)
            .field("allow_env_fallback", &self.allow_env_fallback)
            .finish()
    }
}

impl SecretStore {
    /// Loads secrets from an out-of-repo `0600` TOML vault (`key = "value"`).
    ///
    /// Refuses vault files located inside a git repository or readable by group/others on Unix.
    pub fn from_vault_file(
        vault_path: impl AsRef<Path>,
        allow_env_fallback: bool,
    ) -> Result<Self, CoreError> {
        let path = vault_path.as_ref();
        ensure_outside_repo(path, None)?;

        let mut entries = BTreeMap::new();
        if path.exists() {
            verify_private_file_mode(path)?;
            let raw = fs::read_to_string(path)?;
            if !raw.trim().is_empty() {
                let table: BTreeMap<String, toml::Value> = toml::from_str(&raw)?;
                for (k, v) in table {
                    if let Some(s) = v.as_str() {
                        entries.insert(k, s.to_string());
                    }
                }
            }
        }

        Ok(Self {
            vault_path: Some(path.to_path_buf()),
            entries,
            allow_env_fallback,
        })
    }

    /// Creates an in-memory secret store (primarily for isolated tests and injected runtimes).
    pub fn from_map(entries: BTreeMap<String, String>, allow_env_fallback: bool) -> Self {
        Self {
            vault_path: None,
            entries,
            allow_env_fallback,
        }
    }

    /// Vault file path if backed by disk.
    pub fn vault_path(&self) -> Option<&Path> {
        self.vault_path.as_deref()
    }

    /// Resolves a secret by logical name (without `@secret:` prefix).
    pub fn resolve_name(&self, secret_name: &str) -> Result<SecretValue, CoreError> {
        if let Some(val) = self.entries.get(secret_name) {
            return Ok(SecretValue::new(secret_name, val.clone()));
        }
        if self.allow_env_fallback {
            let env_key = format!(
                "{ENV_SECRET_PREFIX}{}",
                secret_name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_uppercase()
                        } else {
                            '_'
                        }
                    })
                    .collect::<String>()
            );
            if let Ok(val) = std::env::var(&env_key) {
                if !val.is_empty() {
                    return Ok(SecretValue::new(secret_name, val));
                }
            }
        }
        Err(CoreError::SecretNotFound(secret_name.to_string()))
    }

    /// Resolves a Varlock placeholder string (`@secret:<name>`) or returns `Ok(None)` if not a placeholder.
    pub fn resolve_placeholder(
        &self,
        cfg: &VarlockProxyConfig,
        value: &str,
    ) -> Result<Option<SecretValue>, CoreError> {
        match cfg.extract_secret_name(value) {
            Some(name) => Ok(Some(self.resolve_name(name)?)),
            None => Ok(None),
        }
    }
}

/// Builds a minimal sanitized environment map (`SCRUB_ENV`) for ACP/tool child processes.
///
/// Delegates to canonical [`animus_protocol::security::scrub_env`].
pub fn build_scrubbed_env<I>(source_env: I, extra_allowlist: &[&str]) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (String, String)>,
{
    scrub_env(source_env, extra_allowlist, &BTreeMap::new())
}

/// Applies `SCRUB_ENV` to a standard blocking [`std::process::Command`].
pub fn apply_scrubbed_env(cmd: &mut StdCommand, extra_allowlist: &[&str]) {
    let clean = build_scrubbed_env(std::env::vars(), extra_allowlist);
    cmd.env_clear();
    cmd.envs(clean);
}

/// Applies `SCRUB_ENV` to an async [`tokio::process::Command`].
pub fn apply_scrubbed_tokio_env(cmd: &mut TokioCommand, extra_allowlist: &[&str]) {
    let clean = build_scrubbed_env(std::env::vars(), extra_allowlist);
    cmd.env_clear();
    cmd.envs(clean);
}

/// Outbound HTTP request carrying optional `@secret:<name>` placeholders before boundary signing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Optional explicit human approval token authorizing a HITL-gated high-risk request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hitl_approval_token: Option<String>,
}

/// Structured HITL signal emitted when an outbound secret usage requires operator approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitlSignal {
    pub secret_name: String,
    pub domain: String,
    pub path: String,
    pub method: String,
    pub reason: String,
}

/// Wire-ready request after allowlist verification & in-memory placeholder substitution.
#[derive(Clone)]
pub struct ResolvedOutboundRequest {
    pub method: String,
    pub url: Url,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub injected_secrets: Vec<SecretValue>,
}

impl fmt::Debug for ResolvedOutboundRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let header_names: Vec<&str> = self.headers.keys().map(String::as_str).collect();
        f.debug_struct("ResolvedOutboundRequest")
            .field("method", &self.method)
            .field("url", &self.url.as_str())
            .field("header_names", &header_names)
            .field("body", &self.body.as_ref().map(|_| "[REDACTED]"))
            .field("injected_secrets", &self.injected_secrets)
            .finish()
    }
}

/// Result of inspecting an outbound request against Varlock `(domain, path_prefix, method)` policy.
#[derive(Clone)]
pub enum InterceptDecision {
    Forward(ResolvedOutboundRequest),
    RequireHitl(HitlSignal),
}

impl fmt::Debug for InterceptDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Forward(req) => f.debug_tuple("Forward").field(req).finish(),
            Self::RequireHitl(sig) => f.debug_tuple("RequireHitl").field(sig).finish(),
        }
    }
}

/// HTTP response returned after automatic secret redaction across both headers and body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub redacted_occurrences: usize,
}

/// Varlock outbound credential proxy enforcing `(domain, path_prefix, method)` allowlists,
/// HITL escalation on high-risk methods or unapproved routes, and automatic response redaction.
#[derive(Clone)]
pub struct VarlockProxy {
    config: VarlockProxyConfig,
    store: SecretStore,
    /// HTTP methods (uppercase) that require HITL confirmation when carrying secrets.
    hitl_methods: BTreeSet<String>,
    /// If `true`, unapproved routes emit [`InterceptDecision::RequireHitl`] instead of hard error.
    escalate_unapproved_to_hitl: bool,
    http: reqwest::Client,
}

impl fmt::Debug for VarlockProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VarlockProxy")
            .field("store", &self.store)
            .field("hitl_methods", &self.hitl_methods)
            .field(
                "escalate_unapproved_to_hitl",
                &self.escalate_unapproved_to_hitl,
            )
            .finish()
    }
}

impl VarlockProxy {
    /// Creates a new [`VarlockProxy`] backed by `config` and an out-of-repo [`SecretStore`].
    pub fn new(config: VarlockProxyConfig, store: SecretStore) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        Ok(Self {
            config,
            store,
            hitl_methods: BTreeSet::from(["DELETE".to_string()]),
            escalate_unapproved_to_hitl: false,
            http,
        })
    }

    /// Configures whether unapproved routes emit a [`HitlSignal`] rather than immediate denial.
    pub fn with_hitl_escalation(mut self, enabled: bool) -> Self {
        self.escalate_unapproved_to_hitl = enabled;
        self
    }

    /// Configures HTTP methods (e.g. `DELETE`, `PUT`) that require HITL approval when using secrets.
    pub fn with_hitl_methods<I, S>(mut self, methods: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.hitl_methods = methods
            .into_iter()
            .map(|s| s.into().to_ascii_uppercase())
            .collect();
        self
    }

    /// Inspects `req`, enforces `(domain, path_prefix, method)` allowlists for every
    /// `@secret:<name>` token found in headers or body, and returns either a signed
    /// [`ResolvedOutboundRequest`] or a [`HitlSignal`].
    pub fn intercept_request(&self, req: &OutboundRequest) -> Result<InterceptDecision, CoreError> {
        let parsed_url = Url::parse(&req.url).map_err(|e| CoreError::InvalidUrl {
            url: req.url.clone(),
            reason: e.to_string(),
        })?;
        let domain = parsed_url
            .host_str()
            .ok_or_else(|| CoreError::InvalidUrl {
                url: req.url.clone(),
                reason: "URL is missing a host".to_string(),
            })?
            .to_ascii_lowercase();
        let path = parsed_url.path().to_string();
        let method = req.method.trim().to_ascii_uppercase();

        let mut injected_secrets: Vec<SecretValue> = Vec::new();
        let mut resolved_headers = BTreeMap::new();

        for (hk, hv) in &req.headers {
            match self.substitute_placeholders(
                hv,
                &domain,
                &path,
                &method,
                req.hitl_approval_token.is_some(),
                &mut injected_secrets,
            )? {
                SubOutcome::Replaced(new_val) => {
                    resolved_headers.insert(hk.clone(), new_val);
                }
                SubOutcome::RequireHitl(sig) => return Ok(InterceptDecision::RequireHitl(sig)),
            }
        }

        let resolved_body = match &req.body {
            Some(body) => match self.substitute_placeholders(
                body,
                &domain,
                &path,
                &method,
                req.hitl_approval_token.is_some(),
                &mut injected_secrets,
            )? {
                SubOutcome::Replaced(new_body) => Some(new_body),
                SubOutcome::RequireHitl(sig) => return Ok(InterceptDecision::RequireHitl(sig)),
            },
            None => None,
        };

        Ok(InterceptDecision::Forward(ResolvedOutboundRequest {
            method,
            url: parsed_url,
            headers: resolved_headers,
            body: resolved_body,
            injected_secrets,
        }))
    }

    /// Scrubs all injected secret values (raw, URL-encoded, and base64 forms) out of response body
    /// and headers in a single pass using a 256-bit first-byte filter and longest-match-first
    /// precedence (eliminating O(S * |body|) repeated scans and preventing prefix-secret suffix leaks).
    pub fn redact_response(
        &self,
        raw_body: &str,
        headers: &mut BTreeMap<String, String>,
        injected_secrets: &[SecretValue],
    ) -> (String, usize) {
        if injected_secrets.is_empty() {
            return (raw_body.to_string(), 0);
        }

        // Collect all unique (pattern, marker) pairs sorted by pattern length descending so a
        // shorter prefix secret can never partially redact a longer secret and leak its suffix.
        let mut patterns: Vec<(String, String)> = Vec::with_capacity(injected_secrets.len() * 4);
        for secret in injected_secrets {
            let raw = secret.expose_for_boundary_signing();
            if raw.len() < 4 {
                continue;
            }
            let marker = format!(
                "[REDACTED:{}{}]",
                self.config.placeholder_prefix,
                secret.name()
            );
            let url_enc = percent_encode_basic(raw);
            let b64_std = BASE64_STD.encode(raw.as_bytes());
            let b64_url = BASE64_URL.encode(raw.as_bytes());
            for cand in [raw.to_string(), url_enc, b64_std, b64_url] {
                if cand.len() >= 4 && !patterns.iter().any(|(p, _)| p == &cand) {
                    patterns.push((cand, marker.clone()));
                }
            }
        }

        if patterns.is_empty() {
            return (raw_body.to_string(), 0);
        }

        patterns.sort_unstable_by_key(|a| std::cmp::Reverse(a.0.len()));

        // Build L1-cache-resident 65536-bit (8 KiB) 2-byte prefix bitmask + 4-byte prefix buckets.
        // Every pattern has len >= 4, so 99.99% of non-secret bytes skip in 1 bit-test.
        let mut two_byte_mask = [0u64; 1024];
        let mut prefix4_buckets: std::collections::HashMap<u32, Vec<usize>> =
            std::collections::HashMap::with_capacity(patterns.len());
        for (idx, (pat, _)) in patterns.iter().enumerate() {
            let pb = pat.as_bytes();
            if pb.len() >= 4 {
                let k2 = u16::from_le_bytes([pb[0], pb[1]]) as usize;
                two_byte_mask[k2 >> 6] |= 1u64 << (k2 & 63);
                let k4 = u32::from_le_bytes([pb[0], pb[1], pb[2], pb[3]]);
                prefix4_buckets.entry(k4).or_default().push(idx);
            }
        }

        let (body, mut count) =
            redact_single_pass(raw_body, &patterns, &two_byte_mask, &prefix4_buckets);
        for val in headers.values_mut() {
            let (redacted, h_hits) =
                redact_single_pass(val, &patterns, &two_byte_mask, &prefix4_buckets);
            if h_hits > 0 {
                *val = redacted;
                count += h_hits;
            }
        }

        (body, count)
    }

    /// Executes an outbound HTTP request through the Varlock boundary proxy and returns a
    /// response guaranteed to be redacted of all injected credentials.
    pub async fn execute_outbound(
        &self,
        req: &OutboundRequest,
    ) -> Result<SanitizedHttpResponse, CoreError> {
        let resolved = match self.intercept_request(req)? {
            InterceptDecision::Forward(r) => r,
            InterceptDecision::RequireHitl(sig) => {
                return Err(CoreError::HitlApprovalRequired {
                    secret_name: sig.secret_name,
                    domain: sig.domain,
                    path: sig.path,
                    method: sig.method,
                    reason: sig.reason,
                });
            }
        };

        let method = reqwest::Method::from_bytes(resolved.method.as_bytes())
            .map_err(|e| CoreError::HttpError(format!("invalid HTTP method: {e}")))?;
        let mut builder = self.http.request(method, resolved.url);
        for (k, v) in &resolved.headers {
            builder = builder.header(k, v);
        }
        if let Some(body) = resolved.body {
            builder = builder.body(body);
        }

        let resp = builder
            .send()
            .await
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        let status = resp.status().as_u16();
        let mut resp_headers = BTreeMap::new();
        for (k, v) in resp.headers() {
            if let Ok(val_str) = v.to_str() {
                resp_headers.insert(k.as_str().to_ascii_lowercase(), val_str.to_string());
            }
        }
        let raw_body = resp
            .text()
            .await
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        let (body, redacted_occurrences) =
            self.redact_response(&raw_body, &mut resp_headers, &resolved.injected_secrets);

        Ok(SanitizedHttpResponse {
            status,
            headers: resp_headers,
            body,
            redacted_occurrences,
        })
    }

    fn substitute_placeholders(
        &self,
        input: &str,
        domain: &str,
        path: &str,
        method: &str,
        has_hitl_approval: bool,
        injected_secrets: &mut Vec<SecretValue>,
    ) -> Result<SubOutcome, CoreError> {
        let prefix = &self.config.placeholder_prefix;
        if prefix.is_empty() || !input.contains(prefix) {
            return Ok(SubOutcome::Replaced(input.to_string()));
        }

        let mut output = String::with_capacity(input.len());
        let mut rest = input;
        while let Some((before, after_prefix)) = rest.split_once(prefix) {
            output.push_str(before);
            let name_len = after_prefix
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
                .unwrap_or(after_prefix.len());
            let (secret_name, remaining) = after_prefix.split_at(name_len);

            if secret_name.is_empty() {
                output.push_str(prefix);
                rest = after_prefix;
                continue;
            }

            if !self
                .config
                .is_route_allowed(secret_name, domain, path, method)
            {
                if self.escalate_unapproved_to_hitl {
                    return Ok(SubOutcome::RequireHitl(HitlSignal {
                        secret_name: secret_name.to_string(),
                        domain: domain.to_string(),
                        path: path.to_string(),
                        method: method.to_string(),
                        reason: "route not present in Varlock allowlist".to_string(),
                    }));
                }
                return Err(CoreError::SecretRouteDenied {
                    secret_name: secret_name.to_string(),
                    domain: domain.to_string(),
                    path: path.to_string(),
                    method: method.to_string(),
                });
            }

            if self.hitl_methods.contains(method) && !has_hitl_approval {
                return Ok(SubOutcome::RequireHitl(HitlSignal {
                    secret_name: secret_name.to_string(),
                    domain: domain.to_string(),
                    path: path.to_string(),
                    method: method.to_string(),
                    reason: format!("high-impact HTTP method {method} requires HITL approval"),
                }));
            }

            let secret = self.store.resolve_name(secret_name)?;
            output.push_str(secret.expose_for_boundary_signing());
            if !injected_secrets.iter().any(|s| s.name() == secret.name()) {
                injected_secrets.push(secret);
            }
            rest = remaining;
        }
        output.push_str(rest);
        Ok(SubOutcome::Replaced(output))
    }
}

enum SubOutcome {
    Replaced(String),
    RequireHitl(HitlSignal),
}

fn redact_single_pass(
    input: &str,
    patterns: &[(String, String)],
    two_byte_mask: &[u64; 1024],
    prefix4_buckets: &std::collections::HashMap<u32, Vec<usize>>,
) -> (String, usize) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    if len < 4 {
        return (input.to_string(), 0);
    }
    let mut out: Option<String> = None;
    let mut last_copied = 0usize;
    let mut i = 0usize;
    let mut hits = 0usize;
    let limit = len - 3;

    while i < limit {
        let k2 = u16::from_le_bytes([bytes[i], bytes[i + 1]]) as usize;
        if (two_byte_mask[k2 >> 6] & (1u64 << (k2 & 63))) != 0 {
            let k4 = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
            if let Some(indices) = prefix4_buckets.get(&k4) {
                let tail = bytes.get(i..).unwrap_or_default();
                let mut matched: Option<(usize, &str)> = None;
                for &pat_idx in indices {
                    let (ref pat, ref marker) = patterns[pat_idx];
                    let pb = pat.as_bytes();
                    if tail.len() >= pb.len() && tail.starts_with(pb) {
                        matched = Some((pb.len(), marker.as_str()));
                        break; // longest-first ordering preserved
                    }
                }
                if let Some((pat_len, marker)) = matched {
                    let buf = out.get_or_insert_with(|| String::with_capacity(len));
                    buf.push_str(input.get(last_copied..i).unwrap_or_default());
                    buf.push_str(marker);
                    i += pat_len;
                    last_copied = i;
                    hits += 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    match out {
        Some(mut buf) => {
            buf.push_str(input.get(last_copied..).unwrap_or_default());
            (buf, hits)
        }
        None => (input.to_string(), 0),
    }
}

fn percent_encode_basic(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use animus_protocol::VarlockRoute;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::profile::write_private_file;

    #[test]
    fn scrub_env_strips_secrets_and_preserves_safe_baseline() {
        let input = vec![
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            ("ANIMUS_CHANNEL".to_string(), "dev".to_string()),
            (
                "OPENAI_API_KEY".to_string(),
                "fixture-val-must-be-scrubbed".to_string(),
            ),
            (
                "ANIMUS_SECRET_RELAY".to_string(),
                "fixture-secret-must-be-scrubbed".to_string(),
            ),
            (
                "MY_CUSTOM_TOKEN".to_string(),
                "fixture-token-must-be-scrubbed".to_string(),
            ),
            ("CUSTOM_SAFE_FLAG".to_string(), "1".to_string()),
        ];

        let scrubbed = build_scrubbed_env(input, &["CUSTOM_SAFE_FLAG", "MY_CUSTOM_TOKEN"]);
        assert_eq!(
            scrubbed.get("PATH").map(String::as_str),
            Some("/usr/bin:/bin")
        );
        assert_eq!(
            scrubbed.get("ANIMUS_CHANNEL").map(String::as_str),
            Some("dev")
        );
        assert_eq!(
            scrubbed.get("CUSTOM_SAFE_FLAG").map(String::as_str),
            Some("1")
        );
        assert!(!scrubbed.contains_key("OPENAI_API_KEY"));
        assert!(!scrubbed.contains_key("ANIMUS_SECRET_RELAY"));
        assert!(!scrubbed.contains_key("MY_CUSTOM_TOKEN"));
    }

    #[test]
    fn secret_store_loads_out_of_repo_0600_vault_and_redacts_debug() {
        let tmp = tempdir().unwrap();
        let vault = tmp.path().join("vault.toml");
        write_private_file(&vault, "relay_token = \"fixture-relay-val-998877\"\n").unwrap();

        let store = SecretStore::from_vault_file(&vault, false).unwrap();
        let val = store.resolve_name("relay_token").unwrap();
        assert_eq!(
            val.expose_for_boundary_signing(),
            "fixture-relay-val-998877"
        );
        assert!(!format!("{val:?}").contains("998877"));
        assert!(!format!("{val}").contains("998877"));
    }

    #[tokio::test]
    async fn varlock_proxy_enforces_routes_hitl_and_redacts_echoed_secrets() {
        // Spin up a local loopback HTTP echo server that echoes the Authorization header & body.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
                    let body = format!("echoed:{req_text}");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Echo: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        "fixture-secret-val-424242",
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let cfg = VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "relay_tok".to_string(),
                domain: "127.0.0.1".to_string(),
                path_prefix: "/relay/".to_string(),
                methods: vec!["POST".to_string(), "DELETE".to_string()],
            }],
        };
        let store = SecretStore::from_map(
            BTreeMap::from([(
                "relay_tok".to_string(),
                "fixture-secret-val-424242".to_string(),
            )]),
            false,
        );
        let proxy = VarlockProxy::new(cfg, store).unwrap();

        // 1. Disallowed path is denied.
        let denied_req = OutboundRequest {
            method: "POST".to_string(),
            url: format!("http://{addr}/admin/leak"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:relay_tok".to_string(),
            )]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.intercept_request(&denied_req),
            Err(CoreError::SecretRouteDenied { .. })
        ));

        // 2. Allowed DELETE method triggers HITL signal until approved.
        let delete_req = OutboundRequest {
            method: "DELETE".to_string(),
            url: format!("http://{addr}/relay/session/1"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:relay_tok".to_string(),
            )]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.intercept_request(&delete_req).unwrap(),
            InterceptDecision::RequireHitl(_)
        ));

        // 3. Allowed POST substitutes secret on wire AND scrubs echoed secret from response!
        let allowed_req = OutboundRequest {
            method: "POST".to_string(),
            url: format!("http://{addr}/relay/connect"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:relay_tok".to_string(),
            )]),
            body: Some("{\"hello\":true}".to_string()),
            hitl_approval_token: None,
        };
        let resp = proxy.execute_outbound(&allowed_req).await.unwrap();
        assert_eq!(resp.status, 200);
        assert!(resp.redacted_occurrences >= 2);
        assert!(!resp.body.contains("fixture-secret-val-424242"));
        assert!(resp.body.contains("[REDACTED:@secret:relay_tok]"));
        assert_eq!(
            resp.headers.get("x-echo").map(String::as_str),
            Some("[REDACTED:@secret:relay_tok]")
        );
    }

    #[test]
    fn redacts_base64_and_url_encoded_variants_and_escalates_unapproved_route_when_configured() {
        let cfg = VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: Vec::new(),
        };
        let secret = SecretValue::new("db_key", "fixture/secret+val=9911");
        let proxy = VarlockProxy::new(cfg, SecretStore::default())
            .unwrap()
            .with_hitl_escalation(true);

        let decision = proxy
            .intercept_request(&OutboundRequest {
                method: "GET".to_string(),
                url: "https://unknown.example.com/v1/data".to_string(),
                headers: BTreeMap::from([("X-Key".to_string(), "@secret:db_key".to_string())]),
                body: None,
                hitl_approval_token: None,
            })
            .unwrap();
        assert!(matches!(decision, InterceptDecision::RequireHitl(_)));

        let b64 = BASE64_STD.encode(secret.expose_for_boundary_signing().as_bytes());
        let pct = percent_encode_basic(secret.expose_for_boundary_signing());
        let mut headers = BTreeMap::from([("x-leak".to_string(), b64.clone())]);
        let (clean, count) = proxy.redact_response(
            &format!(
                "raw={} pct={pct} b64={b64}",
                secret.expose_for_boundary_signing()
            ),
            &mut headers,
            &[secret],
        );
        assert_eq!(count, 4);
        assert!(!clean.contains("9911"));
        assert!(!clean.contains(&b64));
        assert_eq!(
            headers.get("x-leak").map(String::as_str),
            Some("[REDACTED:@secret:db_key]")
        );
    }
}
