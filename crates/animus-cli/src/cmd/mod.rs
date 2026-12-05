//! Subcommand modules for the `animus` CLI binary.

pub mod acp;
pub mod channel;
pub mod context;
pub mod daemon_client;
pub mod doctor;
pub mod evolve;
pub mod goal;
pub mod hot_reload;
pub mod mcp;
pub mod memory;
pub mod mesh;
pub mod noema;
pub mod profile;
pub mod rollback;

/// Returns the longest valid UTF-8 prefix of `s` with byte length at most `max_bytes`.
pub(crate) fn safe_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let end = s
        .char_indices()
        .take_while(|(idx, ch)| idx + ch.len_utf8() <= max_bytes)
        .last()
        .map(|(idx, ch)| idx + ch.len_utf8())
        .unwrap_or(0);
    s.get(..end).unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::safe_prefix;

    #[test]
    fn safe_prefix_handles_empty_and_ascii_boundaries() {
        assert_eq!(safe_prefix("", 0), "");
        assert_eq!(safe_prefix("", 12), "");
        assert_eq!(safe_prefix("abc", 0), "");
        assert_eq!(safe_prefix("abc", 2), "ab");
        assert_eq!(safe_prefix("abc", 3), "abc");
        assert_eq!(safe_prefix("abc", 12), "abc");
        assert_eq!(safe_prefix("0123456789abcdef", 12), "0123456789ab");
    }

    #[test]
    fn safe_prefix_respects_multibyte_cjk_and_emoji_boundaries() {
        // Each CJK character is 3 UTF-8 bytes.
        let cjk = "你好世界";
        assert_eq!(safe_prefix(cjk, 0), "");
        assert_eq!(safe_prefix(cjk, 1), "");
        assert_eq!(safe_prefix(cjk, 2), "");
        assert_eq!(safe_prefix(cjk, 3), "你");
        assert_eq!(safe_prefix(cjk, 4), "你");
        assert_eq!(safe_prefix(cjk, 5), "你");
        assert_eq!(safe_prefix(cjk, 6), "你好");
        assert_eq!(safe_prefix(cjk, 12), "你好世界");

        // Each crab/rocket emoji is 4 UTF-8 bytes.
        let emoji = "🦀🚀✨";
        assert_eq!(safe_prefix(emoji, 1), "");
        assert_eq!(safe_prefix(emoji, 3), "");
        assert_eq!(safe_prefix(emoji, 4), "🦀");
        assert_eq!(safe_prefix(emoji, 5), "🦀");
        assert_eq!(safe_prefix(emoji, 7), "🦀");
        assert_eq!(safe_prefix(emoji, 8), "🦀🚀");
        assert_eq!(safe_prefix(emoji, 10), "🦀🚀");
        assert_eq!(safe_prefix(emoji, 11), "🦀🚀✨");

        // Mixed ASCII + CJK + emoji.
        let mixed = "ab你🦀z";
        assert_eq!(safe_prefix(mixed, 4), "ab");
        assert_eq!(safe_prefix(mixed, 5), "ab你");
        assert_eq!(safe_prefix(mixed, 8), "ab你");
        assert_eq!(safe_prefix(mixed, 9), "ab你🦀");
        assert_eq!(safe_prefix(mixed, 10), "ab你🦀z");
    }
}
