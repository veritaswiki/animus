use super::*;
use crate::hook::HookDecision;

fn sample_signed_receipt(key: &[u8]) -> GateReceipt {
    let mut receipt = GateReceipt {
        algorithm: ReceiptAlgorithm::HmacSha256,
        task_id: "task-001".to_string(),
        repo: "animus".to_string(),
        base_commit: "1c310f3b30f3".to_string(),
        passed_presets: vec!["fast_gate".to_string(), "cargo_test".to_string()],
        failed_presets: Vec::new(),
        canonical_digest_hex: String::new(),
        nonce: "nonce-xyz".to_string(),
        signature_hex: String::new(),
    };
    sign_gate_receipt_hmac(&mut receipt, key);
    receipt
}

#[test]
fn rfc4231_hmac_sha256_test_vectors_short_and_long_keys() {
    assert_eq!(
        hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    let long_key = [0xaau8; 131];
    assert_eq!(
        hmac_sha256_hex(
            &long_key,
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
    let exact_block_key = [0x0bu8; 64];
    assert_eq!(hmac_sha256_hex(&exact_block_key, b"").len(), 64);
}

#[test]
fn receipt_sign_verify_and_tamper_boundaries() {
    let key = b"test-hmac-key";
    let receipt = sample_signed_receipt(key);
    assert!(verify_gate_receipt_hmac(&receipt, key).is_allow());
    assert_eq!(
        receipt.canonical_digest_hex,
        compute_receipt_digest_hex(&receipt)
    );

    assert_eq!(
        verify_gate_receipt_hmac(&receipt, b"").reason_code(),
        Some(DENY_RECEIPT_MISSING_FIELDS)
    );

    let mut missing = receipt.clone();
    missing.nonce = "   ".to_string();
    assert_eq!(
        verify_gate_receipt_hmac(&missing, key).reason_code(),
        Some(DENY_RECEIPT_MISSING_FIELDS)
    );

    let mut ed = receipt.clone();
    ed.algorithm = ReceiptAlgorithm::Ed25519;
    assert_eq!(
        verify_gate_receipt_hmac(&ed, key).reason_code(),
        Some(DENY_RECEIPT_UNSUPPORTED_ALGORITHM)
    );

    let mut failed = receipt.clone();
    failed.failed_presets.push("arch_check".to_string());
    assert_eq!(
        verify_gate_receipt_hmac(&failed, key).reason_code(),
        Some(DENY_RECEIPT_FAILED_PRESETS)
    );

    let mut blank_presets = receipt.clone();
    blank_presets.passed_presets = vec!["   ".to_string()];
    assert_eq!(
        verify_gate_receipt_hmac(&blank_presets, key).reason_code(),
        Some(DENY_RECEIPT_NO_PASSED_PRESETS)
    );

    let mut bad_digest = receipt.clone();
    bad_digest.canonical_digest_hex = "0".repeat(64);
    assert_eq!(
        verify_gate_receipt_hmac(&bad_digest, key).reason_code(),
        Some(DENY_RECEIPT_DIGEST_MISMATCH)
    );

    let mut tampered = receipt.clone();
    tampered.repo = "other-repo".to_string();
    assert_eq!(
        verify_gate_receipt_hmac(&tampered, key).reason_code(),
        Some(DENY_RECEIPT_DIGEST_MISMATCH)
    );

    assert_eq!(
        verify_gate_receipt_hmac(&receipt, b"wrong-key").reason_code(),
        Some(DENY_INVALID_RECEIPT_SIGNATURE)
    );
}

#[test]
fn build_file_lock_blocks_traversal_bare_dirs_and_respects_overrides() {
    let policy = BuildFileLockPolicy::default();
    for locked in [
        "Cargo.toml",
        "./Cargo.toml",
        "/Cargo.toml",
        "/./Cargo.toml",
        "crates/foo/Cargo.toml",
        "crates/../Cargo.toml",
        "sub\\Cargo.lock",
        ".github",
        ".github/workflows/ci.yml",
        "sub/.github/ci.yml",
        "../.github/workflows/ci.yml",
        "Cargo.toml/.",
    ] {
        assert!(policy.is_path_locked(locked), "expected locked: {locked}");
    }
    assert!(!policy.is_path_locked("src/lib.rs"));
    assert!(!policy.is_path_locked("   "));

    let mut overridden = policy.clone();
    overridden.allow_unlocked_paths = vec!["./Cargo.toml".to_string()];
    assert!(!overridden.is_path_locked("Cargo.toml"));
    assert!(overridden.is_path_locked("Cargo.lock"));

    let mut disabled = policy.clone();
    disabled.enforce_fail_closed = false;
    assert!(!disabled.is_path_locked("Cargo.toml"));

    let mut empty_patterns = policy;
    empty_patterns.locked_patterns.clear();
    assert!(empty_patterns.is_path_locked("Cargo.toml"));
}

#[test]
fn inline_bypass_detection_is_case_insensitive_and_ignores_blank_markers() {
    assert_eq!(
        contains_inline_bypass_token("please KGUARD:BYPASS now", &[]),
        Some("kguard:bypass".to_string())
    );
    let extra = vec!["  ".to_string(), "Custom-Override".to_string()];
    assert_eq!(
        contains_inline_bypass_token("using custom-override flag", &extra),
        Some("custom-override".to_string())
    );
    assert_eq!(
        contains_inline_bypass_token("normal commit text", &extra),
        None
    );
}

#[test]
fn evaluate_policy_envelope_v2_covers_expiry_egress_locks_and_receipts() {
    let key = b"envelope-secret-key";
    let mut env = PolicyEnvelopeV2 {
        task_id: "task-001".to_string(),
        expires_at_utc: Some("2026-12-10T12:00:00Z".to_string()),
        ..PolicyEnvelopeV2::default()
    };
    env.repo_visibility
        .insert("animus".to_string(), RepoVisibility::Public);
    env.allowed_public_egress_repos = vec!["animus".to_string()];

    let base_req = PolicyEvaluationRequest {
        repo: "animus".to_string(),
        public_egress: true,
        modified_paths: vec!["crates/animus-protocol/src/kguard.rs".to_string()],
        inline_text: Some("clean diff".to_string()),
        receipt: Some(sample_signed_receipt(key)),
        now_utc: Some("2026-12-10T11:59:59Z".to_string()),
    };
    assert!(evaluate_policy_envelope_v2(&env, &base_req, Some(key)).is_allow());

    let mut at_expiry = base_req.clone();
    at_expiry.now_utc = Some("2026-12-10T12:00:00Z".to_string());
    assert_eq!(
        evaluate_policy_envelope_v2(&env, &at_expiry, Some(key)).reason_code(),
        Some(DENY_ENVELOPE_EXPIRED)
    );

    let mut bad_now = base_req.clone();
    bad_now.now_utc = Some("not-a-timestamp".to_string());
    assert_eq!(
        evaluate_policy_envelope_v2(&env, &bad_now, Some(key)).reason_code(),
        Some(DENY_ENVELOPE_EXPIRED)
    );

    let mut bypass = base_req.clone();
    bypass.inline_text = Some("skip-kguard please".to_string());
    assert_eq!(
        evaluate_policy_envelope_v2(&env, &bypass, Some(key)).reason_code(),
        Some(DENY_INLINE_BYPASS_TOKEN)
    );

    let mut bad_egress = base_req.clone();
    bad_egress.repo = "private-repo".to_string();
    assert_eq!(
        evaluate_policy_envelope_v2(&env, &bad_egress, Some(key)).reason_code(),
        Some(DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO)
    );

    let mut locked_diff = base_req.clone();
    locked_diff.modified_paths = vec!["/./Cargo.toml".to_string()];
    assert_eq!(
        evaluate_policy_envelope_v2(&env, &locked_diff, Some(key)).reason_code(),
        Some(DENY_UNAUTHORIZED_BUILD_FILE_DIFF)
    );

    let mut no_receipt = base_req.clone();
    no_receipt.receipt = None;
    assert_eq!(
        evaluate_policy_envelope_v2(&env, &no_receipt, Some(key)).reason_code(),
        Some(DENY_MISSING_RECEIPT)
    );

    let mut wrong_task = env.clone();
    wrong_task.task_id = "task-999".to_string();
    assert_eq!(
        evaluate_policy_envelope_v2(&wrong_task, &base_req, Some(key)).reason_code(),
        Some(DENY_RECEIPT_TASK_MISMATCH)
    );

    assert_eq!(
        evaluate_policy_envelope_v2(&env, &base_req, None).reason_code(),
        Some(DENY_INVALID_RECEIPT_SIGNATURE)
    );
}

#[test]
fn gate_verdict_hook_outputs_and_reason_codes() {
    assert_eq!(GateVerdict::Allow.reason_code(), None);
    assert_eq!(
        GateVerdict::Allow.to_hook_output().decision,
        Some(HookDecision::Allow)
    );

    let deny = GateVerdict::deny("C1", "r1");
    assert_eq!(deny.reason_code(), Some("C1"));
    assert_eq!(deny.to_hook_output().decision, Some(HookDecision::Deny));

    let approve = GateVerdict::require_approval("C2", "r2");
    assert_eq!(approve.reason_code(), Some("C2"));
    assert_eq!(
        approve.to_hook_output().decision,
        Some(HookDecision::RequireApproval)
    );

    let halt = GateVerdict::halt("C3", "r3");
    assert_eq!(halt.reason_code(), Some("C3"));
    assert_eq!(halt.to_hook_output().decision, Some(HookDecision::Halt));
}
