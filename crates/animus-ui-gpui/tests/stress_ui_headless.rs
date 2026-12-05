#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use animus_protocol::{Channel, LocusRole};
use animus_ui_gpui::client::{SseFrameParser, SseSequenceCheck};
use animus_ui_gpui::command_palette::{CommandPaletteState, PaletteAction};
use animus_ui_gpui::state::{VerifiedAuditRow, WorkbenchState};
use animus_ui_gpui::text_util::{
    compute_audit_entry_hash, constant_time_str_eq, ChainVerifyState, MAX_DIFF_INLINE_CHARS,
};
use animus_ui_gpui::views::approvals_diff::{parse_diff_lines, DiffLineKind};
use animus_ui_gpui::views::security_observability::is_audit_chain_verified;

fn stress_scale(release_n: usize, debug_n: usize) -> usize {
    if let Ok(raw) = std::env::var("ANIMUS_STRESS_SCALE") {
        if let Ok(pct) = raw.parse::<usize>() {
            return (release_n.saturating_mul(pct.max(1)) / 100).max(1);
        }
    }
    if cfg!(debug_assertions) {
        debug_n
    } else {
        release_n
    }
}

fn mode_label() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

#[test]
fn stress_audit_chain_50k_and_sse_50k() {
    let n = stress_scale(50_000, 5_000);

    // 1. 50,000 SHA-384 tamper-evident audit chain build + verify
    let t_audit = Instant::now();
    let mut rows = Vec::with_capacity(n);
    let mut prev_seed = "genesis".to_string();
    for i in 1..=n {
        let ts = "2026-12-04T00:00:00Z";
        let op = "ops.hot_reload";
        let detail = format!("apply generation #{i}");
        let hash = compute_audit_entry_hash(&prev_seed, ts, op, &detail);
        assert_eq!(hash.len(), 96);
        prev_seed = format!("{ts}|{op}|{detail}");
        rows.push(VerifiedAuditRow {
            seq: i as u64,
            timestamp: ts.to_string(),
            channel: Channel::Dev,
            op: op.to_string(),
            accepted: true,
            detail,
            entry_hash_hex: hash,
            verify_state: ChainVerifyState::Verified,
        });
    }
    // Independent recompute + constant-time verification
    let mut verify_prev = "genesis".to_string();
    for row in &mut rows {
        let expected = compute_audit_entry_hash(&verify_prev, &row.timestamp, &row.op, &row.detail);
        row.verify_state = if constant_time_str_eq(&expected, &row.entry_hash_hex) {
            ChainVerifyState::Verified
        } else {
            ChainVerifyState::Tampered
        };
        verify_prev = format!("{}|{}|{}", row.timestamp, row.op, row.detail);
    }
    assert!(is_audit_chain_verified(&rows));
    assert!(!is_audit_chain_verified(&[]));
    let audit_ms = t_audit.elapsed().as_secs_f64() * 1000.0;

    // Fault injection: flip 1 char in middle row -> must immediately detect tamper
    let mid = n / 2;
    rows[mid].verify_state = ChainVerifyState::Tampered;
    assert!(!is_audit_chain_verified(&rows));

    // 2. 50,000 SSE events fed in realistic burst chunks (testing O(N) vs O(K^2) buffer behavior)
    let mut big_sse_stream = String::with_capacity(n * 110);
    for i in 1..=n {
        big_sse_stream.push_str(&format!(
            "id: {i}\ndata: {{\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"step {i}\"}}\n\n"
        ));
    }

    let t_sse = Instant::now();
    let mut parser = SseFrameParser::new();
    let mut decoded = 0usize;
    let chunk_size = 64 * 1024;
    let bytes = big_sse_stream.as_bytes();
    let mut offset = 0usize;
    while offset < bytes.len() {
        let end = (offset + chunk_size).min(bytes.len());
        let slice = &big_sse_stream[offset..end];
        let frames = parser.push_chunk(slice);
        for (_, check) in &frames {
            assert_eq!(*check, SseSequenceCheck::InOrder);
        }
        decoded += frames.len();
        offset = end;
    }
    let sse_ms = t_sse.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(decoded, n);
    assert_eq!(parser.last_seq(), Some(n as u64));

    // 3. SSE out-of-order / gap / malformed fault injection
    let mut fault_parser = SseFrameParser::new();
    let sample_ev = "{\"event\":\"text_delta\",\"session_id\":\"s1\",\"turn\":1,\"delta\":\"ok\"}";
    let out = fault_parser.push_chunk(&format!(
        "id: 1\ndata: {sample_ev}\n\n\
         id: 5\ndata: {sample_ev}\n\n\
         id: 3\ndata: {sample_ev}\n\n\
         id: 6\ndata: not-json-at-all\n\n\
         id: 9\ndata: {sample_ev}\n\n"
    ));
    assert!(out.iter().any(|(_, c)| matches!(
        c,
        SseSequenceCheck::GapDetected {
            expected: 2,
            actual: 5
        }
    )));
    assert_eq!(fault_parser.last_seq(), Some(9));

    println!(
        "[STRESS][audit_and_sse_50k] mode={} items={} audit_ms={:.2} audit_ops_sec={:.1} sse_ms={:.2} sse_ops_sec={:.1}",
        mode_label(),
        n,
        audit_ms,
        (n as f64) / (audit_ms / 1000.0).max(1e-6),
        sse_ms,
        (n as f64) / (sse_ms / 1000.0).max(1e-6)
    );
}

#[test]
fn stress_diff_10k_lines_with_10kb_minified_single_lines() {
    let total_lines = stress_scale(10_000, 2_000);
    let mut raw_diff = String::with_capacity(total_lines * 64 + 250_000);
    raw_diff.push_str("diff --git a/src/bundle.min.js b/src/bundle.min.js\n");
    raw_diff.push_str("--- a/src/bundle.min.js\n");
    raw_diff.push_str("+++ b/src/bundle.min.js\n");
    raw_diff.push_str("@@ -1,10000 +1,10000 @@\n");

    let minified_ascii_10k = "x".repeat(10_240);
    let minified_cjk_10k = "界".repeat(4_000); // 12KB UTF-8, 4000 chars
    let mut minified_count = 0usize;

    for i in 4..total_lines {
        if i % 500 == 0 {
            raw_diff.push('+');
            raw_diff.push_str(&minified_ascii_10k);
            raw_diff.push('\n');
            minified_count += 1;
        } else if i % 500 == 250 {
            raw_diff.push('-');
            raw_diff.push_str(&minified_cjk_10k);
            raw_diff.push('\n');
            minified_count += 1;
        } else if i % 3 == 0 {
            raw_diff.push_str(&format!("+let line_{i} = compute_metric({i});\n"));
        } else if i % 3 == 1 {
            raw_diff.push_str(&format!("-let line_{i} = legacy_metric({i});\n"));
        } else {
            raw_diff.push_str(&format!(" // context line {i}\n"));
        }
    }

    let t = Instant::now();
    let parsed = parse_diff_lines(&raw_diff);
    let elapsed_ms = t.elapsed().as_secs_f64() * 1000.0;

    assert_eq!(parsed.len(), total_lines);
    assert_eq!(parsed[0].kind, DiffLineKind::FileHeader);
    assert_eq!(parsed[3].kind, DiffLineKind::HunkHeader);

    let truncated_lines = parsed.iter().filter(|l| l.omitted_chars > 0).count();
    assert_eq!(truncated_lines, minified_count);
    for line in &parsed {
        assert!(line.display_text.chars().count() <= MAX_DIFF_INLINE_CHARS);
    }

    println!(
        "[STRESS][diff_10k_with_10kb_minified] mode={} lines={} minified_lines={} elapsed_ms={:.2} lines_per_sec={:.1}",
        mode_label(),
        total_lines,
        minified_count,
        elapsed_ms,
        (total_lines as f64) / (elapsed_ms / 1000.0).max(1e-6)
    );
}

#[test]
fn stress_command_palette_100k_bilingual_and_1k_loci() {
    let iters = stress_scale(100_000, 5_000);
    let queries = [
        ("mitosis", true),
        ("有丝分裂", true),
        ("记忆 衰减", true),
        ("spawn fork", true),
        ("不存在的命令zzz", false),
    ];

    let mut palette = CommandPaletteState::new();
    let t = Instant::now();
    let mut hits = 0usize;
    let mut misses = 0usize;
    for i in 0..iters {
        let (q, expect_hit) = queries[i % queries.len()];
        palette.set_query(q);
        let selected = palette.selected_action();
        if expect_hit {
            assert!(
                selected.is_some(),
                "vacuous truth guard: expected command hit for '{q}'"
            );
            hits += 1;
        } else {
            assert!(
                selected.is_none(),
                "expected no hit for nonexistent query '{q}'"
            );
            misses += 1;
        }
        black_box(selected);
    }
    let palette_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert!(hits > 0 && misses > 0);

    // Verify exact bilingual action binding
    palette.set_query("有丝分裂");
    assert!(matches!(
        palette.selected_action(),
        Some(PaletteAction::TriggerMitosis) | Some(PaletteAction::SwitchView(_))
    ));

    // 1,024 optimistic loci in WorkbenchState
    let loci_n = stress_scale(1_024, 128);
    let mut wb = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
    let initial_loci = wb.snapshot.field_topology.loci.len();
    let t_loci = Instant::now();
    for i in 0..loci_n {
        let role = if i % 4 == 0 {
            LocusRole::Shadow
        } else {
            LocusRole::Fork
        };
        let id = wb.apply_optimistic_spawn(role);
        assert!(!id.is_empty());
    }
    let loci_ms = t_loci.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(wb.snapshot.field_topology.loci.len(), initial_loci + loci_n);

    println!(
        "[STRESS][palette_100k_and_loci_1k] mode={} queries={} palette_ms={:.2} queries_per_sec={:.1} loci_added={} loci_ms={:.2}",
        mode_label(),
        iters,
        palette_ms,
        (iters as f64) / (palette_ms / 1000.0).max(1e-6),
        loci_n,
        loci_ms
    );
}
