use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use animus_hook::{
    clear_policy_envelope_cache, dispatch_before_start, dispatch_hook, dispatch_post_tool_result,
    dispatch_pre_settle, dispatch_pre_tool_call, load_policy_envelope_bounded,
    load_policy_envelope_cached, MAX_HOOK_STDIN_BYTES, MAX_POLICY_ENVELOPE_BYTES,
};
use animus_protocol::hook::{
    evaluate_pre_tool_use, HookDecision, HookEvent, HookInput, HookToolCall,
};
use animus_protocol::kguard::{
    evaluate_policy_envelope_v2, sign_gate_receipt_hmac, verify_gate_receipt_hmac, GateReceipt,
    GateVerdict, PolicyEnvelopeV2, PolicyEvaluationRequest, ReceiptAlgorithm, RepoVisibility,
    DENY_INLINE_BYPASS_TOKEN, DENY_INVALID_RECEIPT_SIGNATURE, DENY_MALFORMED_INPUT,
    DENY_MISSING_TOOL_CALL, DENY_OVERSIZED_INPUT, DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO,
    DENY_RECEIPT_DIGEST_MISMATCH, DENY_RECEIPT_FAILED_PRESETS, DENY_RECEIPT_NO_PASSED_PRESETS,
    DENY_SENSITIVE_SECRET_FILE, DENY_UNAUTHORIZED_BUILD_FILE_DIFF,
};

fn build_signed_receipt(key: &[u8]) -> GateReceipt {
    let mut receipt = GateReceipt {
        algorithm: ReceiptAlgorithm::HmacSha256,
        task_id: "task-kguard-v2".to_string(),
        repo: "animus".to_string(),
        base_commit: "827d22bb86f9739d2b4cd463b893107ba492ddc3".to_string(),
        passed_presets: vec!["fast_gate".to_string(), "full_gate".to_string()],
        failed_presets: Vec::new(),
        canonical_digest_hex: String::new(),
        nonce: "nonce-deterministic-001".to_string(),
        signature_hex: String::new(),
    };
    sign_gate_receipt_hmac(&mut receipt, key);
    receipt
}

#[test]
fn adversarial_forged_tampered_and_failed_receipts_deny() {
    let key = b"kguard-v2-test-hmac-key";
    let valid = build_signed_receipt(key);
    assert_eq!(verify_gate_receipt_hmac(&valid, key), GateVerdict::Allow);

    let mut forged_sig = valid.clone();
    forged_sig.signature_hex = "a".repeat(64);
    assert_eq!(
        verify_gate_receipt_hmac(&forged_sig, key).reason_code(),
        Some(DENY_INVALID_RECEIPT_SIGNATURE)
    );

    let mut tampered_digest = valid.clone();
    tampered_digest.canonical_digest_hex = "b".repeat(64);
    assert_eq!(
        verify_gate_receipt_hmac(&tampered_digest, key).reason_code(),
        Some(DENY_RECEIPT_DIGEST_MISMATCH)
    );

    let mut failed_presets = valid.clone();
    failed_presets.failed_presets.push("full_gate".to_string());
    sign_gate_receipt_hmac(&mut failed_presets, key);
    assert_eq!(
        verify_gate_receipt_hmac(&failed_presets, key).reason_code(),
        Some(DENY_RECEIPT_FAILED_PRESETS)
    );

    let mut no_passed = valid.clone();
    no_passed.passed_presets.clear();
    sign_gate_receipt_hmac(&mut no_passed, key);
    assert_eq!(
        verify_gate_receipt_hmac(&no_passed, key).reason_code(),
        Some(DENY_RECEIPT_NO_PASSED_PRESETS)
    );
}

#[test]
fn adversarial_stdin_malformed_empty_oversized_and_pre_tool_use_guards_deny() {
    let missing_sock = Path::new("/tmp/animus-hook-missing-kguard-v2.sock");
    let timeout = Duration::from_millis(5);

    let empty = dispatch_hook(HookEvent::PreToolUse, missing_sock, timeout, "");
    assert_eq!(empty["decision"], "deny");
    assert!(empty["reason"]
        .as_str()
        .unwrap_or("")
        .contains(DENY_MALFORMED_INPUT));

    let malformed = dispatch_hook(HookEvent::PreToolUse, missing_sock, timeout, "{not-json");
    assert_eq!(malformed["decision"], "deny");
    assert!(malformed["reason"]
        .as_str()
        .unwrap_or("")
        .contains(DENY_MALFORMED_INPUT));

    let oversized = format!(
        "{{\"toolCall\":{{\"id\":\"1\",\"name\":\"bash\",\"args\":{{\"cmd\":\"{}\"}}}}}}",
        "a".repeat(MAX_HOOK_STDIN_BYTES + 64)
    );
    let over_reply = dispatch_hook(HookEvent::PreToolUse, missing_sock, timeout, &oversized);
    assert_eq!(over_reply["decision"], "deny");
    assert!(over_reply["reason"]
        .as_str()
        .unwrap_or("")
        .contains(DENY_OVERSIZED_INPUT));

    let no_tool_call = evaluate_pre_tool_use(&HookInput::default());
    assert_eq!(no_tool_call.decision, Some(HookDecision::Deny));
    assert!(no_tool_call
        .reason
        .as_deref()
        .unwrap_or("")
        .contains(DENY_MISSING_TOOL_CALL));

    let secret_target = evaluate_pre_tool_use(&HookInput {
        tool_call: Some(HookToolCall {
            id: "tc-secret".to_string(),
            name: "read_file".to_string(),
            args: serde_json::json!({ "path": "secrets/vault.toml" }),
        }),
        ..Default::default()
    });
    assert_eq!(secret_target.decision, Some(HookDecision::Deny));
    assert!(secret_target
        .reason
        .as_deref()
        .unwrap_or("")
        .contains(DENY_SENSITIVE_SECRET_FILE));

    let bypass_target = evaluate_pre_tool_use(&HookInput {
        tool_call: Some(HookToolCall {
            id: "tc-bypass".to_string(),
            name: "bash".to_string(),
            args: serde_json::json!({ "cmd": "echo kguard:bypass" }),
        }),
        ..Default::default()
    });
    assert_eq!(bypass_target.decision, Some(HookDecision::Deny));
    assert!(bypass_target
        .reason
        .as_deref()
        .unwrap_or("")
        .contains(DENY_INLINE_BYPASS_TOKEN));
}

#[test]
fn adversarial_policy_envelope_unknown_fields_unknown_repo_build_lock_and_symlink() {
    let tmp = tempfile::Builder::new()
        .prefix("ah-env-v2-")
        .tempdir_in("/tmp")
        .unwrap();
    let env_path = tmp.path().join("policy-envelope-v2.json");
    let raw = r#"{
        "schemaVersion": 2,
        "envelopeId": "env-v2-001",
        "taskId": "task-kguard-v2",
        "repoVisibility": { "animus": "public" },
        "requireSignedReceipt": true,
        "futureExtension": { "flag": true, "version": 99 },
        "unknownScalar": "accepted-cleanly"
    }"#;
    fs::write(&env_path, raw).unwrap();

    clear_policy_envelope_cache();
    let envelope: PolicyEnvelopeV2 =
        load_policy_envelope_cached(&env_path).expect("unknown fields must deserialize cleanly");
    assert_eq!(
        envelope.resolve_repo_visibility("animus"),
        RepoVisibility::Public
    );
    assert_eq!(
        envelope.resolve_repo_visibility("unknown-private-repo"),
        RepoVisibility::LocalOnly
    );

    let key = b"kguard-v2-test-hmac-key";
    let receipt = build_signed_receipt(key);

    let unknown_repo_push = PolicyEvaluationRequest {
        repo: "unregistered-repo".to_string(),
        public_egress: true,
        receipt: Some(receipt.clone()),
        ..Default::default()
    };
    assert_eq!(
        evaluate_policy_envelope_v2(&envelope, &unknown_repo_push, Some(key)).reason_code(),
        Some(DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO)
    );

    let unauthorized_build = PolicyEvaluationRequest {
        repo: "animus".to_string(),
        public_egress: true,
        modified_paths: vec!["crates/animus-protocol/Cargo.toml".to_string()],
        receipt: Some(receipt.clone()),
        ..Default::default()
    };
    assert_eq!(
        evaluate_policy_envelope_v2(&envelope, &unauthorized_build, Some(key)).reason_code(),
        Some(DENY_UNAUTHORIZED_BUILD_FILE_DIFF)
    );

    let bypass_marker = PolicyEvaluationRequest {
        repo: "animus".to_string(),
        public_egress: false,
        inline_text: Some("override via force-allow-gate".to_string()),
        receipt: Some(receipt.clone()),
        ..Default::default()
    };
    assert_eq!(
        evaluate_policy_envelope_v2(&envelope, &bypass_marker, Some(key)).reason_code(),
        Some(DENY_INLINE_BYPASS_TOKEN)
    );

    let oversized_path = tmp.path().join("oversized.json");
    fs::write(&oversized_path, " ".repeat(MAX_POLICY_ENVELOPE_BYTES + 16)).unwrap();
    assert!(load_policy_envelope_bounded(&oversized_path).is_err());

    #[cfg(unix)]
    {
        let link_path = tmp.path().join("symlink-envelope.json");
        std::os::unix::fs::symlink(&env_path, &link_path).unwrap();
        let err = load_policy_envelope_cached(&link_path)
            .expect_err("symlinked policy envelope must be rejected");
        assert!(err.contains("symlink"), "{err}");
    }

    let missing_sock = tmp.path().join("missing.sock");
    let valid_req = PolicyEvaluationRequest {
        repo: "animus".to_string(),
        public_egress: true,
        modified_paths: vec!["crates/animus-protocol/src/kguard.rs".to_string()],
        receipt: Some(receipt),
        ..Default::default()
    };
    let before = dispatch_before_start(
        &missing_sock,
        Duration::from_millis(5),
        r#"{"conversationId":"c-1"}"#,
        Some(&env_path),
        Some(&valid_req),
        Some(key),
    );
    assert!(before.is_object());

    let pre_tool = dispatch_pre_tool_call(
        &missing_sock,
        Duration::from_millis(5),
        r#"{"toolCall":{"id":"t1","name":"read_file","args":{"path":"README.md"}}}"#,
        Some(&env_path),
        Some(&valid_req),
        Some(key),
    );
    assert_eq!(pre_tool["decision"], "allow");

    let post_tool = dispatch_post_tool_result(
        &missing_sock,
        Duration::from_millis(5),
        r#"{"toolCall":{"id":"t1","name":"read_file","args":{"path":"README.md"}}}"#,
        Some(&env_path),
        Some(&valid_req),
        Some(key),
    );
    assert!(post_tool.is_object());

    let pre_settle = dispatch_pre_settle(
        &missing_sock,
        Duration::from_millis(5),
        r#"{"terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        Some(&env_path),
        Some(&valid_req),
        Some(key),
    );
    assert_eq!(pre_settle["decision"], "allow");
}

#[test]
fn synchronous_hook_and_policy_evaluations_stay_under_2ms_p95() {
    let tmp = tempfile::Builder::new()
        .prefix("ah-p95-")
        .tempdir_in("/tmp")
        .unwrap();
    let env_path = tmp.path().join("policy-envelope-v2.json");
    fs::write(
        &env_path,
        r#"{"schemaVersion":2,"envelopeId":"env-p95","taskId":"task-kguard-v2","repoVisibility":{"animus":"public"},"requireSignedReceipt":true}"#,
    )
    .unwrap();

    clear_policy_envelope_cache();
    let key = b"kguard-v2-test-hmac-key";
    let receipt = build_signed_receipt(key);
    let req = PolicyEvaluationRequest {
        repo: "animus".to_string(),
        public_egress: true,
        modified_paths: vec!["crates/animus-protocol/src/kguard.rs".to_string()],
        receipt: Some(receipt),
        ..Default::default()
    };
    let missing_sock = tmp.path().join("missing-p95.sock");
    let stdin = r#"{"toolCall":{"id":"t-p95","name":"read_file","args":{"path":"README.md"}}}"#;

    let _ = dispatch_pre_tool_call(
        &missing_sock,
        Duration::from_millis(5),
        stdin,
        Some(&env_path),
        Some(&req),
        Some(key),
    );

    const RUNS: usize = 200;
    let mut samples_us = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        let out = dispatch_pre_tool_call(
            &missing_sock,
            Duration::from_millis(5),
            stdin,
            Some(&env_path),
            Some(&req),
            Some(key),
        );
        let elapsed_us = start.elapsed().as_micros();
        assert_eq!(out["decision"], "allow");
        samples_us.push(elapsed_us);
    }

    samples_us.sort_unstable();
    let p95_idx = (RUNS * 95) / 100;
    let p95_us = samples_us[p95_idx];
    assert!(
        p95_us < 2_000,
        "p95 synchronous hook evaluation exceeded 2ms budget: {p95_us}us"
    );
}
