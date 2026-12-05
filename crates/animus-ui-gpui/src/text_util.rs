//! UTF-8 safe truncation, formatting, and tamper-evident SHA-384 audit chain
//! verification utilities for `break-ui` resilience.

use sha2::{Digest, Sha384};

/// Default inline character ceiling for diff lines to protect GPUI text shaping
/// and GPU glyph atlases against 100KB minified single-line blobs.
pub const MAX_DIFF_INLINE_CHARS: usize = 512;

/// UTF-8 safe middle truncation preserving both prefix and suffix
/// (e.g., `locus-d2-…a1b2c3d4`).
pub fn truncate_middle(input: &str, head_chars: usize, tail_chars: usize) -> String {
    let char_count = input.chars().count();
    let budget = head_chars.saturating_add(tail_chars).saturating_add(1);
    if char_count <= budget {
        return input.to_string();
    }
    let head: String = input.chars().take(head_chars).collect();
    let tail: String = input
        .chars()
        .skip(char_count.saturating_sub(tail_chars))
        .collect();
    format!("{head}…{tail}")
}

/// UTF-8 safe trailing truncation with ellipsis.
pub fn truncate_end(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let char_count = input.chars().count();
    if char_count <= max_chars {
        return input.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let prefix: String = input.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

/// Truncates a single diff or code line safely on a UTF-8 char boundary,
/// returning `(display_slice, omitted_char_count)`.
///
/// Uses an `O(1)` byte-length fast path when `line.len() <= max_chars` (since UTF-8
/// scalar count is always `<=` byte length) and avoids scanning the kept prefix twice.
pub fn truncate_diff_line(line: &str, max_chars: usize) -> (String, usize) {
    if line.len() <= max_chars {
        return (line.to_string(), 0);
    }
    match line.char_indices().nth(max_chars) {
        None => (line.to_string(), 0),
        Some((cut_byte, _)) => {
            let kept = line.get(..cut_byte).unwrap_or(line).to_string();
            let rest = line.get(cut_byte..).unwrap_or("");
            let omitted = if rest.is_ascii() {
                rest.len()
            } else {
                rest.chars().count()
            };
            (kept, omitted)
        }
    }
}

/// Formats byte sizes compactly for tabular display.
pub fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Formats large counts compactly (`1.2k`, `3.4M`) so million-scale numbers
/// never break fixed-width columns.
pub fn format_compact_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

/// Verification status of a single SHA-384 tamper-evident ops audit record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainVerifyState {
    Genesis,
    Verified,
    SeqGap,
    Tampered,
}

/// Computes the canonical SHA-384 audit entry digest matching
/// `animus-daemon`'s `ops-audit.jsonl` writer:
/// `SHA-384(prev_seed | "|" | timestamp | "|" | op | "|" | detail)`.
pub fn compute_audit_entry_hash(prev_seed: &str, timestamp: &str, op: &str, detail: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha384::new();
    hasher.update(prev_seed.as_bytes());
    hasher.update(b"|");
    hasher.update(timestamp.as_bytes());
    hasher.update(b"|");
    hasher.update(op.as_bytes());
    hasher.update(b"|");
    hasher.update(detail.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(96);
    for byte in digest {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

/// Constant-time ASCII byte comparison for hex digest checks.
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_middle_handles_long_unbroken_ids_and_cjk() {
        let long_id = format!("locus-d2-{}-tail9999", "a".repeat(160));
        let short = truncate_middle(&long_id, 10, 8);
        assert_eq!(short.chars().count(), 19);
        assert!(short.starts_with("locus-d2-a"));
        assert!(short.ends_with("tail9999"));

        let cjk = "多中心活拓扑节点超长标识符测试数据零截断崩溃验证";
        let cjk_short = truncate_middle(cjk, 4, 4);
        assert_eq!(cjk_short.chars().count(), 9);
        assert!(cjk_short.starts_with("多中心活"));
        assert!(cjk_short.ends_with("崩溃验证"));
    }

    #[test]
    fn truncate_diff_line_caps_minified_blobs_safely() {
        let blob = "x".repeat(10_000);
        let (kept, omitted) = truncate_diff_line(&blob, MAX_DIFF_INLINE_CHARS);
        assert_eq!(kept.chars().count(), MAX_DIFF_INLINE_CHARS);
        assert_eq!(omitted, 10_000 - MAX_DIFF_INLINE_CHARS);
    }

    #[test]
    fn compact_counts_and_bytes_format_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(3072), "3.0 KB");
        assert_eq!(format_compact_count(999), "999");
        assert_eq!(format_compact_count(125_400), "125.4k");
        assert_eq!(format_compact_count(2_500_000), "2.5M");
    }

    #[test]
    fn sha384_audit_hash_is_96_hex_and_detects_tampering() {
        let h1 = compute_audit_entry_hash("genesis", "2026-12-04T00:00:00Z", "ops.status", "ok");
        assert_eq!(h1.len(), 96);
        assert!(constant_time_str_eq(&h1, &h1));
        let h2 = compute_audit_entry_hash("genesis", "2026-12-04T00:00:00Z", "ops.status", "tampered");
        assert!(!constant_time_str_eq(&h1, &h2));
    }
}
