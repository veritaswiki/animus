pub(super) fn redact_single_pass(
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

pub(super) fn percent_encode_basic(raw: &str) -> String {
    percent_encode_with_case(raw, true)
}

pub(super) fn percent_encode_basic_lower(raw: &str) -> String {
    percent_encode_with_case(raw, false)
}

fn percent_encode_with_case(raw: &str, uppercase_hex: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            if uppercase_hex {
                let _ = write!(&mut out, "%{b:02X}");
            } else {
                let _ = write!(&mut out, "%{b:02x}");
            }
        }
    }
    out
}
