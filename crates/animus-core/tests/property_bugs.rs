//! Property-Based Regression Suite: every historical bug class turned into deterministic
//! high-iteration randomized property tests (zero external proptest crate bloat, `#![forbid(unsafe_code)]`).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};

use animus_core::dag::{BlastRadiusSpec, DagNodeSpec, HeterogeneousDag};
use animus_core::error::CoreError;
use animus_core::fs_util::sanitize_identifier;
use animus_core::secret_proxy::{build_scrubbed_env, SecretStore, SecretValue, VarlockProxy};
use animus_protocol::security::{canonicalize_json_jcs, sha256_hex, truncate_utf8_bytes};
use animus_protocol::{DagNodeKind, VarlockProxyConfig};
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use base64::Engine as _;

/// Deterministic xorshift64* PRNG so every property test is 100% reproducible across platforms & CI.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }

    fn gen_ascii_token(&mut self, min_len: usize, max_len: usize) -> String {
        const ALPHABET: &[u8] =
            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-+=";
        let len = min_len + self.gen_range(max_len.saturating_sub(min_len) + 1);
        let mut out = String::with_capacity(len);
        for _ in 0..len {
            out.push(ALPHABET[self.gen_range(ALPHABET.len())] as char);
        }
        out
    }

    fn gen_unicode_string(&mut self, max_chars: usize) -> String {
        const POOL: &[char] = &[
            'a', 'Z', '0', '/', '.', '-', '_', ' ', '\n', '中', '文', '测', '试', '🦀', '⚡', '🔒',
            'é', 'ß', 'Ω', 'א', '\u{200D}',
        ];
        let len = self.gen_range(max_chars + 1);
        let mut out = String::with_capacity(len * 2);
        for _ in 0..len {
            out.push(POOL[self.gen_range(POOL.len())]);
        }
        out
    }
}

/// Property 1 (Regression + Counterexample Fix):
/// Secret redaction MUST remove every registered secret (raw, base64-std, base64-url) even when
/// a shorter secret is a prefix of a longer secret and appears earlier in the secret list,
/// AND redaction MUST be strictly idempotent: `redact(redact(x)) == redact(x)`.
#[test]
fn prop_secret_redaction_completeness_prefix_safety_and_idempotence() {
    let proxy = VarlockProxy::new(
        VarlockProxyConfig::default(),
        SecretStore::from_map(BTreeMap::new(), false),
    )
    .expect("proxy");
    let mut rng = Rng::new(0xA11C_E5E0_0001);

    // Explicit regression for discovered counterexample: shorter prefix secret listed BEFORE longer secret
    {
        let short = SecretValue::new("short_tok", "tok_prefix_1234");
        let long = SecretValue::new("long_tok", "tok_prefix_1234_super_secret_suffix");
        let body = "header tok_prefix_1234_super_secret_suffix footer";
        let mut hdrs = BTreeMap::new();
        let (out, hits) = proxy.redact_response(body, &mut hdrs, &[short, long]);
        assert_eq!(hits, 1);
        assert!(
            !out.contains("super_secret_suffix"),
            "counterexample regressed: suffix leaked in '{out}'"
        );
        assert!(out.contains("[REDACTED:@secret:long_tok]"));
    }

    // 500 randomized multi-secret + overlapping prefix-extension cases
    for case in 0..500 {
        let base = rng.gen_ascii_token(6, 12);
        let ext = format!("{base}_{}", rng.gen_ascii_token(6, 12));
        let other = rng.gen_ascii_token(8, 16);
        let secrets = vec![
            SecretValue::new("s_base", base.clone()),
            SecretValue::new("s_ext", ext.clone()),
            SecretValue::new("s_other", other.clone()),
        ];

        let ext_b64 = BASE64_STD.encode(ext.as_bytes());
        let other_b64u = BASE64_URL.encode(other.as_bytes());
        let pad1 = rng.gen_ascii_token(4, 24);
        let pad2 = rng.gen_ascii_token(4, 24);
        let body = format!("{pad1} {ext} {pad2} {base} {ext_b64} {other_b64u} {other}");

        let mut hdrs = BTreeMap::from([("x-echo".to_string(), format!("bearer {ext} / {other}"))]);
        let (redacted1, hits1) = proxy.redact_response(&body, &mut hdrs, &secrets);

        assert!(
            hits1 >= 5,
            "case {case}: expected >=5 redactions, got {hits1}"
        );
        for forbidden in [&base, &ext, &other, &ext_b64, &other_b64u] {
            assert!(
                !redacted1.contains(forbidden.as_str()),
                "case {case}: leaked '{forbidden}' in body '{redacted1}'"
            );
            assert!(
                !hdrs["x-echo"].contains(forbidden.as_str()),
                "case {case}: leaked '{forbidden}' in header"
            );
        }

        // Idempotence: second pass must change nothing and record 0 hits
        let mut hdrs2 = hdrs.clone();
        let (redacted2, hits2) = proxy.redact_response(&redacted1, &mut hdrs2, &secrets);
        assert_eq!(hits2, 0, "case {case}: redaction not idempotent");
        assert_eq!(redacted2, redacted1);
        assert_eq!(hdrs2, hdrs);
    }
}

/// Property 2 (Regression): `truncate_utf8_bytes` is a total function over all Unicode strings
/// and all byte budgets: never panics, always <= max_bytes, valid UTF-8 prefix, and maximal.
#[test]
fn prop_utf8_truncation_total_maximal_and_boundary_safe() {
    let mut rng = Rng::new(0xA11C_E5E0_0002);
    for case in 0..2_000 {
        let input = rng.gen_unicode_string(64);
        let max_bytes = rng.gen_range(input.len() + 10);
        let out = truncate_utf8_bytes(&input, max_bytes);

        assert!(
            out.len() <= max_bytes,
            "case {case}: out.len()={} > max_bytes={max_bytes}",
            out.len()
        );
        assert!(
            input.starts_with(out),
            "case {case}: truncated output is not a prefix of input"
        );
        // Maximality: if truncated strictly shorter than input, the next char would exceed max_bytes
        if out.len() < input.len() {
            let next_char = input[out.len()..].chars().next().expect("next char exists");
            assert!(
                out.len() + next_char.len_utf8() > max_bytes,
                "case {case}: truncation not maximal (could fit '{}')",
                next_char
            );
        }
    }
}

/// Property 3 (Regression): `HeterogeneousDag::topological_waves()` rejects every cyclic graph
/// (including self-loops) and produces a strict topological wave partition for every acyclic graph.
#[test]
fn prop_dag_acyclicity_and_strict_topological_waves() {
    let mut rng = Rng::new(0xA11C_E5E0_0003);
    for case in 0..1_000 {
        let n = 1 + rng.gen_range(12);
        let force_acyclic = case % 2 == 0;
        let mut nodes = Vec::with_capacity(n);
        for i in 0..n {
            let mut deps = Vec::new();
            for j in 0..n {
                if force_acyclic && j >= i {
                    continue;
                }
                if rng.gen_range(5) == 0 {
                    deps.push(format!("n{j:02}"));
                }
            }
            nodes.push(DagNodeSpec {
                id: format!("n{i:02}"),
                label: format!("Node {i}"),
                kind: DagNodeKind::Code,
                dependencies: deps,
                blast_radius: BlastRadiusSpec::default(),
                gate_name: "g".to_string(),
                payload: serde_json::Value::Null,
            });
        }
        let dag = HeterogeneousDag {
            dag_id: format!("prop-dag-{case}"),
            nodes: nodes.clone(),
        };

        let result = dag.topological_waves();
        if force_acyclic {
            let waves = result.expect("acyclic DAG must succeed");
            let mut wave_of: HashMap<&str, usize> = HashMap::new();
            for (w_idx, wave) in waves.iter().enumerate() {
                for id in wave {
                    assert!(
                        wave_of.insert(id.as_str(), w_idx).is_none(),
                        "case {case}: duplicate node {id} in waves"
                    );
                }
            }
            assert_eq!(wave_of.len(), n, "case {case}: missing nodes in waves");
            for node in &nodes {
                let nw = wave_of[node.id.as_str()];
                for dep in &node.dependencies {
                    let dw = wave_of[dep.as_str()];
                    assert!(
                        dw < nw,
                        "case {case}: topological order violated: dep {dep} (wave {dw}) not < {id} (wave {nw})",
                        id = node.id
                    );
                }
            }
        } else if let Ok(waves) = result {
            // If random general graph happened to be acyclic, verify strict topological validity too
            let mut wave_of: HashMap<&str, usize> = HashMap::new();
            for (w_idx, wave) in waves.iter().enumerate() {
                for id in wave {
                    wave_of.insert(id.as_str(), w_idx);
                }
            }
            assert_eq!(wave_of.len(), n);
            for node in &nodes {
                for dep in &node.dependencies {
                    assert!(wave_of[dep.as_str()] < wave_of[node.id.as_str()]);
                }
            }
        } else {
            assert!(matches!(result, Err(CoreError::DagCycleDetected(_))));
        }
    }
}

/// Property 4 (Regression for `serde_json/preserve_order` golden contract drift):
/// RFC 8785 canonical JSON serialization is strictly invariant under arbitrary object key permutations.
#[test]
fn prop_canonical_json_key_order_invariance() {
    let mut rng = Rng::new(0xA11C_E5E0_0004);
    for case in 0..1_000 {
        let mut keys: Vec<String> = (0..8)
            .map(|i| format!("k_{i}_{}", rng.gen_ascii_token(2, 5)))
            .collect();
        let vals: Vec<serde_json::Value> = (0..8)
            .map(|i| serde_json::json!({"v": i, "s": rng.gen_ascii_token(1, 8)}))
            .collect();

        let mut map_a = serde_json::Map::new();
        for (k, v) in keys.iter().zip(vals.iter()) {
            map_a.insert(k.clone(), v.clone());
        }

        // Fisher-Yates shuffle into map_b
        let mut order: Vec<usize> = (0..keys.len()).collect();
        for i in (1..order.len()).rev() {
            let j = rng.gen_range(i + 1);
            order.swap(i, j);
        }
        let mut map_b = serde_json::Map::new();
        for idx in order {
            map_b.insert(keys[idx].clone(), vals[idx].clone());
        }
        keys.clear();

        let jcs_a = canonicalize_json_jcs(&serde_json::Value::Object(map_a));
        let jcs_b = canonicalize_json_jcs(&serde_json::Value::Object(map_b));
        assert_eq!(
            jcs_a, jcs_b,
            "case {case}: JCS output differed by key order"
        );
        assert_eq!(sha256_hex(jcs_a.as_bytes()), sha256_hex(jcs_b.as_bytes()));
    }
}

/// Property 5 (Regression): `build_scrubbed_env` NEVER forwards sensitive keys even if explicitly
/// requested in `extra_allowlist`.
#[test]
fn prop_scrub_env_never_leaks_secret_keys() {
    let mut rng = Rng::new(0xA11C_E5E0_0005);
    const SENSITIVE_SUFFIXES: &[&str] = &["_API_KEY", "_TOKEN", "_SECRET", "_PASSWORD"];
    for case in 0..1_000 {
        let prefix = rng.gen_ascii_token(3, 8).to_ascii_uppercase();
        let suffix = SENSITIVE_SUFFIXES[rng.gen_range(SENSITIVE_SUFFIXES.len())];
        let secret_key = format!("{prefix}{suffix}");
        let animus_secret = format!("ANIMUS_SECRET_{prefix}");
        let safe_key = format!("ANIMUS_SAFE_FLAG_{case}");

        let env_pairs = vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            (safe_key.clone(), "ok".to_string()),
            (secret_key.clone(), "sensitive-val".to_string()),
            (animus_secret.clone(), "sensitive-val-2".to_string()),
        ];

        // Even if caller maliciously passes secret_key in extra_allowlist, it MUST be stripped
        let scrubbed = build_scrubbed_env(
            env_pairs,
            &[
                safe_key.as_str(),
                secret_key.as_str(),
                animus_secret.as_str(),
            ],
        );
        assert!(
            !scrubbed.contains_key(&secret_key),
            "case {case}: secret key '{secret_key}' leaked through scrub_env"
        );
        assert!(
            !scrubbed.contains_key(&animus_secret),
            "case {case}: '{animus_secret}' leaked through scrub_env"
        );
        assert_eq!(scrubbed.get(&safe_key).map(String::as_str), Some("ok"));
    }
}

/// Property 6 (Regression): `sanitize_identifier` is total and path-traversal-safe for all inputs.
#[test]
fn prop_sanitize_identifier_total_and_path_safe() {
    let mut rng = Rng::new(0xA11C_E5E0_0006);
    for case in 0..2_000 {
        let raw = if case % 5 == 0 {
            format!("../../etc/{}/../passwd", rng.gen_unicode_string(16))
        } else {
            rng.gen_unicode_string(48)
        };
        let out = sanitize_identifier(&raw, "fallback");
        assert!(!out.is_empty(), "case {case}: empty sanitized id");
        assert!(!out.contains('/'), "case {case}: '/' in '{out}'");
        assert!(!out.contains('\\'), "case {case}: '\\' in '{out}'");
        assert!(!out.contains(".."), "case {case}: '..' in '{out}'");
        assert!(!out.contains('\0'), "case {case}: NUL in '{out}'");
    }
}
