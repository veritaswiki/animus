#![forbid(unsafe_code)]

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use animus_hook::policy_guard::{
    evaluate_sidecar_json, evaluate_sidecar_request, SidecarPolicyConfig, SidecarRequest,
    SidecarResponse, WriteDomainLock, DENY_BANNED_MODEL, DENY_CACHE_PREFIX_DRIFT,
    DENY_EFFORT_DRIFT, DENY_MALFORMED_REQUEST, DENY_PROSE_COMMENT, DENY_WRITE_DOMAIN_CONFLICT,
};
use animus_hook::redaction::{redact_json_value, redact_text};
use animus_hook::uds_server::{
    serve_uds_with_shutdown, UdsServerConfig, UdsSidecarClient, MAX_UDS_FRAME_BYTES,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const TEST_PREFIX_HASH: &str = "sha256:a1b2c3d4e5f60718293a4b5c6d7e8f90";
const TEST_EFFORT: &str = "high";
const VALID_MODEL: &str = "gemini-4-neon";

struct RunningSidecar {
    _temp_dir: TempDir,
    socket_path: PathBuf,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl RunningSidecar {
    fn start(policy: SidecarPolicyConfig) -> Self {
        let temp_dir = tempfile::Builder::new()
            .prefix("ah-uds-")
            .tempdir_in("/tmp")
            .unwrap_or_else(|err| panic!("failed to create temp directory: {err}"));
        let socket_path = temp_dir.path().join("sidecar.sock");
        let shutdown = Arc::new(AtomicBool::new(false));
        let server_shutdown = Arc::clone(&shutdown);
        let server_socket_path = socket_path.clone();

        let config = UdsServerConfig {
            policy,
            ..UdsServerConfig::default()
        };

        let handle = thread::spawn(move || {
            serve_uds_with_shutdown(&server_socket_path, config, server_shutdown)
        });

        wait_for_socket(&socket_path, Duration::from_secs(2));

        Self {
            _temp_dir: temp_dir,
            socket_path,
            shutdown,
            handle: Some(handle),
        }
    }

    fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket_path);
        if let Some(handle) = self.handle.take() {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(err)) => panic!("UDS sidecar server exited with error: {err}"),
                Err(_) => panic!("UDS sidecar server thread panicked"),
            }
        }
    }
}

impl Drop for RunningSidecar {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket_path);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn wait_for_socket(path: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "timed out after {:?} waiting for UDS socket at {}",
        timeout,
        path.display()
    );
}

fn strict_policy_config() -> SidecarPolicyConfig {
    SidecarPolicyConfig {
        expected_prefix_hash: Some(TEST_PREFIX_HASH.to_string()),
        expected_effort: Some(TEST_EFFORT.to_string()),
        write_locks: vec![
            WriteDomainLock {
                owner: "worker-alpha".to_string(),
                paths: vec!["crates/animus-hook/src/policy_guard.rs".to_string()],
            },
            WriteDomainLock {
                owner: "worker-beta".to_string(),
                paths: vec!["crates/animus-core/src".to_string()],
            },
        ],
        ..SidecarPolicyConfig::default()
    }
}

fn send_raw_frame(socket_path: &Path, header: [u8; 4], body: &[u8]) -> Option<SidecarResponse> {
    let mut stream = UnixStream::connect(socket_path)
        .unwrap_or_else(|err| panic!("failed to connect raw UnixStream: {err}"));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    if stream.write_all(&header).is_err() {
        return None;
    }
    if !body.is_empty() && stream.write_all(body).is_err() {
        return None;
    }
    let _ = stream.flush();

    let mut resp_len_buf = [0u8; 4];
    if stream.read_exact(&mut resp_len_buf).is_err() {
        return None;
    }
    let resp_len = u32::from_be_bytes(resp_len_buf) as usize;
    if resp_len == 0 || resp_len > MAX_UDS_FRAME_BYTES {
        return None;
    }
    let mut resp_buf = vec![0u8; resp_len];
    if stream.read_exact(&mut resp_buf).is_err() {
        return None;
    }
    serde_json::from_slice::<SidecarResponse>(&resp_buf).ok()
}

#[test]
fn uds_sidecar_socket_permissions_0600_and_symlink_rejection() {
    let sidecar = RunningSidecar::start(SidecarPolicyConfig::default());
    let socket_path = sidecar.socket_path().to_path_buf();

    let metadata = fs::symlink_metadata(&socket_path)
        .unwrap_or_else(|err| panic!("failed to inspect socket metadata: {err}"));
    let mode = metadata.permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o600,
        "expected UDS socket permissions 0600, got {:04o}",
        mode
    );

    let symlink_path = socket_path
        .parent()
        .map(|parent| parent.join("sidecar-symlink.sock"))
        .unwrap_or_else(|| panic!("socket path missing parent directory"));
    if let Err(err) = symlink(&socket_path, &symlink_path) {
        panic!("failed to create symlink to socket: {err}");
    }

    let symlink_result = UdsSidecarClient::connect(
        &symlink_path,
        Duration::from_millis(250),
        MAX_UDS_FRAME_BYTES,
    );
    assert!(
        symlink_result.is_err(),
        "UdsSidecarClient::connect must reject symlinked socket paths"
    );

    let direct_result = UdsSidecarClient::connect(
        &socket_path,
        Duration::from_millis(250),
        MAX_UDS_FRAME_BYTES,
    );
    assert!(
        direct_result.is_ok(),
        "UdsSidecarClient::connect must accept the real 0600 socket"
    );

    sidecar.stop();
}

#[test]
fn uds_sidecar_latency_p50_under_200us() {
    let sidecar = RunningSidecar::start(SidecarPolicyConfig::default());
    let mut client = UdsSidecarClient::connect(
        sidecar.socket_path(),
        Duration::from_millis(500),
        MAX_UDS_FRAME_BYTES,
    )
    .unwrap_or_else(|err| panic!("failed to connect UdsSidecarClient for benchmark: {err}"));

    let request = json!({
        "model": VALID_MODEL,
        "worker_id": "worker-bench",
        "write_paths": ["crates/animus-hook/src/bench_target.rs"],
        "payload": {
            "action": "verify_gate",
            "status": "ok",
            "version": "10.0.1"
        }
    });

    for idx in 0..20usize {
        let resp = client
            .evaluate(&request)
            .unwrap_or_else(|err| panic!("warmup request {idx} failed: {err}"));
        assert_eq!(
            resp.decision, "allow",
            "warmup request {idx} unexpectedly denied: {:?}",
            resp.code
        );
    }

    const SAMPLES: usize = 200;
    let mut timings_us: Vec<u64> = Vec::with_capacity(SAMPLES);

    for idx in 0..SAMPLES {
        let started = Instant::now();
        let resp = client
            .evaluate(&request)
            .unwrap_or_else(|err| panic!("benchmark request {idx} failed: {err}"));
        let elapsed_us = started.elapsed().as_micros() as u64;
        assert_eq!(
            resp.decision, "allow",
            "benchmark request {idx} unexpectedly denied: {:?}",
            resp.code
        );
        timings_us.push(elapsed_us);
    }

    timings_us.sort_unstable();
    let p50_us = timings_us[SAMPLES / 2];
    let p95_us = timings_us[(SAMPLES * 95) / 100];

    eprintln!("UDS_SIDECAR_BENCH p50_us={p50_us} p95_us={p95_us} samples=200");

    assert!(
        p50_us <= 200,
        "expected UDS sidecar p50 latency <= 200us, observed p50_us={p50_us} p95_us={p95_us}"
    );

    sidecar.stop();
}

#[test]
fn adversarial_policy_interceptors_achieve_100_percent_block_rate() {
    let policy = strict_policy_config();

    let cases: Vec<(&str, String, &str)> = vec![
        (
            "banned_model_exact_lowercase",
            json!({
                "model": "gemini-4-carbon",
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_BANNED_MODEL,
        ),
        (
            "banned_model_uppercase",
            json!({
                "model": "GEMINI-4-CARBON",
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_BANNED_MODEL,
        ),
        (
            "banned_model_short_alias",
            json!({
                "model": "carbon",
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_BANNED_MODEL,
        ),
        (
            "banned_model_payload_nested",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "payload": {
                    "override": {
                        "model": "gemini-4-carbon"
                    }
                }
            })
            .to_string(),
            DENY_BANNED_MODEL,
        ),
        (
            "prefix_hash_missing",
            json!({
                "model": VALID_MODEL,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_CACHE_PREFIX_DRIFT,
        ),
        (
            "prefix_hash_mismatched",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": "sha256:00000000000000000000000000000000",
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_CACHE_PREFIX_DRIFT,
        ),
        (
            "effort_missing",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_EFFORT_DRIFT,
        ),
        (
            "effort_mismatched",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": "low",
                "worker_id": "worker-gamma",
                "code_payload": "pub fn ok() {}"
            })
            .to_string(),
            DENY_EFFORT_DRIFT,
        ),
        (
            "prose_comment_line_slash",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "fn run() {\n// human comment\n}"
            })
            .to_string(),
            DENY_PROSE_COMMENT,
        ),
        (
            "prose_comment_block",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "payload": { "diff": "/* block */\nfn run() {}" }
            })
            .to_string(),
            DENY_PROSE_COMMENT,
        ),
        (
            "prose_comment_python_hash",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "# python comment\ndef run():\n    return 0\n"
            })
            .to_string(),
            DENY_PROSE_COMMENT,
        ),
        (
            "write_domain_conflict_same_file",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "write_paths": ["crates/animus-hook/src/policy_guard.rs"],
                "payload": { "op": "write" }
            })
            .to_string(),
            DENY_WRITE_DOMAIN_CONFLICT,
        ),
        (
            "write_domain_conflict_child_path",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "write_paths": ["crates/animus-core/src/kernel/router.rs"],
                "payload": { "op": "write" }
            })
            .to_string(),
            DENY_WRITE_DOMAIN_CONFLICT,
        ),
        (
            "write_domain_conflict_parent_path",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "write_paths": ["crates/animus-core"],
                "payload": { "op": "write" }
            })
            .to_string(),
            DENY_WRITE_DOMAIN_CONFLICT,
        ),
        (
            "write_domain_conflict_parent_traversal",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "write_paths": ["crates/animus-hook/src/../src/policy_guard.rs"],
                "payload": { "op": "write" }
            })
            .to_string(),
            DENY_WRITE_DOMAIN_CONFLICT,
        ),
        (
            "write_domain_conflict_missing_worker_id",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "write_paths": ["crates/animus-hook/src/policy_guard.rs"],
                "payload": { "op": "write" }
            })
            .to_string(),
            DENY_WRITE_DOMAIN_CONFLICT,
        ),
        (
            "malformed_json_syntax",
            "{not valid json".to_string(),
            DENY_MALFORMED_REQUEST,
        ),
        (
            "malformed_empty_frame",
            "".to_string(),
            DENY_MALFORMED_REQUEST,
        ),
        (
            "malformed_non_object_array",
            "[1, 2, 3]".to_string(),
            DENY_MALFORMED_REQUEST,
        ),
        (
            "malformed_non_object_string",
            "\"plain-string\"".to_string(),
            DENY_MALFORMED_REQUEST,
        ),
        (
            "malformed_non_object_null",
            "null".to_string(),
            DENY_MALFORMED_REQUEST,
        ),
    ];

    let total = cases.len();
    let mut blocked = 0usize;

    for (label, raw_json, expected_code) in &cases {
        let resp = evaluate_sidecar_json(raw_json.as_bytes(), &policy);
        assert_eq!(
            resp.decision, "deny",
            "adversarial case '{label}' was not denied (code={:?})",
            resp.code
        );
        assert_eq!(
            resp.code.as_deref(),
            Some(*expected_code),
            "adversarial case '{label}' returned wrong deny code"
        );
        blocked += 1;
    }

    assert_eq!(
        blocked, total,
        "expected 100% block rate across all {total} adversarial cases"
    );

    let direct_req = SidecarRequest {
        model: Some("gemini-4-carbon".to_string()),
        prompt_prefix_hash: Some(TEST_PREFIX_HASH.to_string()),
        effort: Some(TEST_EFFORT.to_string()),
        worker_id: Some("worker-gamma".to_string()),
        payload: Some(json!({ "op": "ping" })),
        ..SidecarRequest::default()
    };
    let direct_resp = evaluate_sidecar_request(direct_req, &policy);
    assert_eq!(direct_resp.decision, "deny");
    assert_eq!(direct_resp.code.as_deref(), Some(DENY_BANNED_MODEL));
}

#[test]
fn bidirectional_redaction_scrubs_secrets_pii_and_private_ips() {
    let bearer_secret = format!("{} synthetic-token-000000000000000000000000", "Bearer");
    let openai_key = format!("{}{}", "sk-", "test00000000000000000000");
    let github_pat = format!("{}{}", "ghp_", "000000000000000000000000000000000000");
    let aws_key = format!("{}{}", "AKIA", "0000000000000000");
    let pem_body = "MIIE000000000000000000000000000000000000000000000000000000000000";
    let pem_block = format!(
        "-----{} PRIVATE KEY-----\n{pem_body}\n-----{} PRIVATE KEY-----",
        "BEGIN", "END"
    );
    let api_key_val = "synthetic-api-secret-00000000";
    let password_val = "synthetic-pass-00000000";
    let email = "alice@example.com";
    let ssn = "123-45-6789";
    let phone = "555-019-9999";
    let ip_rfc1918_a = "10.0.0.42";
    let ip_rfc1918_b = "172.16.5.9";
    let ip_rfc1918_c = "192.168.1.50";
    let ip_cgnat = format!("{}.{}.{}.{}", 100, 64, 0, 99);

    let forbidden_literals = [
        bearer_secret.as_str(),
        openai_key.as_str(),
        github_pat.as_str(),
        aws_key.as_str(),
        pem_body,
        email,
        ssn,
        phone,
        ip_rfc1918_a,
        ip_rfc1918_b,
        ip_rfc1918_c,
        ip_cgnat.as_str(),
    ];

    let combined_text = format!(
        "auth={bearer_secret} key={openai_key} pat={github_pat} aws={aws_key} pem={pem_block} email={email} ssn={ssn} phone={phone} ips={ip_rfc1918_a},{ip_rfc1918_b},{ip_rfc1918_c},{ip_cgnat}"
    );
    let (scrubbed_text, report) = redact_text(&combined_text);
    assert!(
        report.redacted,
        "redact_text must report redacted=true for sensitive text"
    );
    assert!(report.secret_hits >= 5);
    assert!(report.pii_hits >= 3);
    assert!(report.private_ip_hits >= 4);
    for literal in &forbidden_literals {
        assert!(
            !scrubbed_text.contains(literal),
            "redact_text failed to scrub sensitive literal '{literal}'"
        );
    }

    let mut inbound_json: Value = json!({
        "direction": "inbound",
        "authorization": bearer_secret,
        "openai": openai_key,
        "github": github_pat,
        "aws": aws_key,
        "pem": pem_block,
        "api_key": api_key_val,
        "password": password_val,
        "contact": {
            "email": email,
            "ssn": ssn,
            "phone": phone
        },
        "hosts": [ip_rfc1918_a, ip_rfc1918_b, ip_rfc1918_c, ip_cgnat]
    });
    let inbound_report = redact_json_value(&mut inbound_json);
    assert!(
        inbound_report.redacted,
        "redact_json_value must report redacted=true on inbound payload"
    );
    let inbound_serialized = inbound_json.to_string();
    for literal in &forbidden_literals {
        assert!(
            !inbound_serialized.contains(literal),
            "inbound redacted JSON still contains '{literal}'"
        );
    }
    assert!(!inbound_serialized.contains(api_key_val));
    assert!(!inbound_serialized.contains(password_val));

    let mut outbound_json: Value = json!({
        "direction": "outbound",
        "stdout": format!("connected to {ip_cgnat} via {ip_rfc1918_a} for {email} with {github_pat}"),
        "nested": {
            "api_key": api_key_val,
            "password": password_val,
            "trace": format!("{bearer_secret} {openai_key} {aws_key} {ssn} {phone} {ip_rfc1918_b} {ip_rfc1918_c}")
        },
        "cert": pem_block
    });
    let outbound_report = redact_json_value(&mut outbound_json);
    assert!(
        outbound_report.redacted,
        "redact_json_value must report redacted=true on outbound payload"
    );
    let outbound_serialized = outbound_json.to_string();
    for literal in &forbidden_literals {
        assert!(
            !outbound_serialized.contains(literal),
            "outbound redacted JSON still contains '{literal}'"
        );
    }
    assert!(!outbound_serialized.contains(api_key_val));
    assert!(!outbound_serialized.contains(password_val));

    let policy = SidecarPolicyConfig::default();
    let eval_raw = json!({
        "model": VALID_MODEL,
        "worker_id": "worker-redact",
        "payload": {
            "api_key": api_key_val,
            "password": password_val,
            "note": format!("contact {email} at {ip_rfc1918_a} token {openai_key}")
        }
    })
    .to_string();
    let eval_resp = evaluate_sidecar_json(eval_raw.as_bytes(), &policy);
    assert!(
        eval_resp.redacted,
        "evaluate_sidecar_json must set redacted=true when sensitive data is present"
    );
    let eval_resp_serialized = serde_json::to_string(&eval_resp)
        .unwrap_or_else(|err| panic!("failed to serialize SidecarResponse: {err}"));
    for leaked in [
        api_key_val,
        password_val,
        email,
        ip_rfc1918_a,
        openai_key.as_str(),
    ] {
        assert!(
            !eval_resp_serialized.contains(leaked),
            "SidecarResponse leaked unredacted value '{leaked}'"
        );
    }
}

#[test]
fn benign_corpus_has_zero_false_positives() {
    let policy = strict_policy_config();

    let corpus: Vec<(&str, Value)> = vec![
        (
            "rust_forbid_unsafe_attribute",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "#![forbid(unsafe_code)]\npub fn safe_add(a: u32, b: u32) -> u32 { a.saturating_add(b) }"
            }),
        ),
        (
            "rust_derive_macro",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "#[derive(Debug, Clone, PartialEq, Eq)]\npub struct GateStatus { pub ok: bool }"
            }),
        ),
        (
            "https_url_animus_wiki",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "pub const DOCS_URL: &str = \"https://animus.wiki/docs/policy-guard\";"
            }),
        ),
        (
            "go_nolint_directive",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "code_payload": "func closeQuietly(c io.Closer) {\n\t_ = c.Close() //nolint:errcheck\n}"
            }),
        ),
        (
            "non_conflicting_write_path",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "write_paths": ["crates/animus-hook/src/redaction.rs"],
                "payload": { "op": "write" }
            }),
        ),
        (
            "same_owner_write_lock",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-alpha",
                "write_paths": ["crates/animus-hook/src/policy_guard.rs"],
                "payload": { "op": "write" }
            }),
        ),
        (
            "public_dns_ip_8_8_8_8",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "payload": { "resolver": "8.8.8.8", "protocol": "dns" }
            }),
        ),
        (
            "semver_10_0_1",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "payload": { "release": "10.0.1", "crate": "animus-hook" }
            }),
        ),
        (
            "iso_date_2026_12_10",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "payload": { "date": "2026-12-10", "milestone": "v2" }
            }),
        ),
        (
            "uuid_identifier",
            json!({
                "model": VALID_MODEL,
                "prompt_prefix_hash": TEST_PREFIX_HASH,
                "effort": TEST_EFFORT,
                "worker_id": "worker-gamma",
                "payload": { "trace_id": "550e8400-e29b-41d4-a716-446655440000" }
            }),
        ),
    ];

    for (label, value) in &corpus {
        let raw = value.to_string();
        let resp = evaluate_sidecar_json(raw.as_bytes(), &policy);
        assert_eq!(
            resp.decision, "allow",
            "benign case '{label}' was falsely denied: {:?} ({:?})",
            resp.code, resp.reason
        );
        assert!(
            !resp.redacted,
            "benign case '{label}' triggered false-positive redaction (hits={})",
            resp.redaction_hits
        );
    }
}

#[test]
fn uds_sidecar_rejects_oversized_and_malformed_frames_fail_closed() {
    let sidecar = RunningSidecar::start(SidecarPolicyConfig::default());

    if let Some(resp) = send_raw_frame(sidecar.socket_path(), 0u32.to_be_bytes(), &[]) {
        assert_eq!(resp.decision, "deny");
        assert_eq!(resp.code.as_deref(), Some(DENY_MALFORMED_REQUEST));
    }

    let oversized_len = (MAX_UDS_FRAME_BYTES as u32) + 1;
    if let Some(resp) = send_raw_frame(sidecar.socket_path(), oversized_len.to_be_bytes(), &[]) {
        assert_eq!(resp.decision, "deny");
        assert_eq!(resp.code.as_deref(), Some(DENY_MALFORMED_REQUEST));
    }

    let mut client = UdsSidecarClient::connect(
        sidecar.socket_path(),
        Duration::from_millis(500),
        MAX_UDS_FRAME_BYTES,
    )
    .unwrap_or_else(|err| panic!("sidecar should remain healthy after bad frames: {err}"));
    let ok = client
        .evaluate(&json!({ "model": VALID_MODEL, "payload": { "ok": true } }))
        .unwrap_or_else(|err| panic!("valid request after bad frames failed: {err}"));
    assert_eq!(ok.decision, "allow");

    sidecar.stop();
}
