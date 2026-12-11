#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::super::*;

    #[test]
    fn parse_str_skips_oversized_line_and_preserves_surrounding_records() {
        let oversized_thinking = "x".repeat(MAX_TRANSCRIPT_LINE_BYTES + 1024);
        let jsonl = format!(
            "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":100,\"cache_read_tokens\":80,\"output_tokens\":20}}\n\
             {{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":9999,\"thinking\":\"{oversized_thinking}\"}}\n\
             {{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":250,\"cache_read_tokens\":200,\"output_tokens\":40}}\n"
        );

        let summary = TranscriptReader::parse_str(&jsonl);
        assert_eq!(summary.entries.len(), 2);
        assert_eq!(summary.entries[0].line_number, 1);
        assert_eq!(summary.entries[1].line_number, 3);
        assert_eq!(summary.total_input_tokens, 350);
        assert_eq!(summary.total_cache_read_tokens, 280);
        assert_eq!(summary.total_output_tokens, 60);
        assert_eq!(summary.latest_input_tokens, 250);
        assert_eq!(summary.latest_cache_read_tokens, 200);
        assert_eq!(summary.latest_output_tokens, 40);
        assert_eq!(summary.planner_turns, 2);
    }

    #[test]
    fn parse_str_caps_retained_entries_while_preserving_exact_totals_and_latest() {
        let total_records = MAX_TRANSCRIPT_ENTRIES + 250;
        let mut jsonl = String::with_capacity(total_records * 96);
        for i in 1..=total_records {
            let input = 10 + (i as u64);
            let cache = 5 + (i as u64);
            let output = 2;
            jsonl.push_str(&format!(
                "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":{input},\"cache_read_tokens\":{cache},\"output_tokens\":{output}}}\n"
            ));
        }

        let summary = TranscriptReader::parse_str(&jsonl);
        assert_eq!(summary.entries.len(), MAX_TRANSCRIPT_ENTRIES);
        assert_eq!(summary.entries.first().map(|e| e.line_number), Some(251));
        assert_eq!(
            summary.entries.last().map(|e| e.line_number),
            Some(total_records)
        );

        let n = total_records as u64;
        let expected_input = 10 * n + n * (n + 1) / 2;
        let expected_cache = 5 * n + n * (n + 1) / 2;
        let expected_output = 2 * n;

        assert_eq!(summary.total_input_tokens, expected_input);
        assert_eq!(summary.total_cache_read_tokens, expected_cache);
        assert_eq!(summary.total_output_tokens, expected_output);
        assert_eq!(summary.latest_input_tokens, 10 + n);
        assert_eq!(summary.latest_cache_read_tokens, 5 + n);
        assert_eq!(summary.latest_output_tokens, 2);
        assert_eq!(summary.planner_turns, total_records as u32);
    }

    #[test]
    fn crlf_malformed_json_invalid_utf8_and_variants_are_handled_safely() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(
            br#"{"stepType":"PLANNER_RESPONSE","plannerResponse":{"model":"gemini","usageMetadata":{"promptTokenCount":120,"cachedContentTokenCount":90,"candidatesTokenCount":30},"toolCalls":[{"toolCallId":"tc-1","toolName":"read","arguments":{"p":"a.rs"}}]}}"#,
        );
        bytes.extend_from_slice(b"\r\n");
        bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
        bytes.extend_from_slice(b"not-json\n[]\n\"str\"\n123\n{}\n");
        bytes.extend_from_slice(
            br#"{"step_type":"planner_response","usage":{"inputTokens":80,"cacheReadTokens":40,"outputTokens":10},"thinking":"ok"}"#,
        );

        let summary = TranscriptReader::read_from_buf(Cursor::new(bytes)).unwrap();
        assert_eq!(summary.entries.len(), 2);
        assert_eq!(summary.entries[0].line_number, 1);
        assert_eq!(summary.entries[0].model.as_deref(), Some("gemini"));
        assert_eq!(
            summary.entries[0].tool_calls,
            vec![TranscriptToolCall {
                id: "tc-1".to_string(),
                name: "read".to_string(),
                args: json!({"p": "a.rs"}),
            }]
        );
        assert_eq!(summary.entries[1].line_number, 8);
        assert_eq!(summary.total_input_tokens, 200);
        assert_eq!(summary.total_cache_read_tokens, 130);
        assert_eq!(summary.total_output_tokens, 40);
        assert_eq!(summary.planner_turns, 2);
        assert_eq!(summary.tool_call_count, 1);
    }

    #[test]
    fn exact_max_line_bytes_crlf_and_saturating_totals_preserve_invariants() {
        let prefix = r#"{"type":"PLANNER_RESPONSE","thinking":""#;
        let suffix = r#""}"#;
        let pad_len = MAX_TRANSCRIPT_LINE_BYTES - prefix.len() - suffix.len();
        let exact_crlf = format!("{prefix}{}{suffix}\r\n", "a".repeat(pad_len));
        assert_eq!(exact_crlf.len() - 2, MAX_TRANSCRIPT_LINE_BYTES);
        let summary = TranscriptReader::parse_str(&exact_crlf);
        assert_eq!(summary.entries.len(), 1);

        let max_u64 = u64::MAX;
        let overflow_jsonl = format!(
            "{{\"input_tokens\":{max_u64},\"output_tokens\":{max_u64}}}\n\
             {{\"input_tokens\":10,\"output_tokens\":10}}\n"
        );
        let saturated = TranscriptReader::parse_str(&overflow_jsonl);
        assert_eq!(saturated.total_input_tokens, u64::MAX);
        assert_eq!(saturated.total_output_tokens, u64::MAX);
    }

    #[test]
    fn to_context_meter_tracks_consecutive_low_cache_and_read_file_propagates_errors() {
        let low_cache =
            "{\"input_tokens\":1000,\"cache_read_tokens\":10,\"output_tokens\":10}\n".repeat(16);
        let summary = TranscriptReader::parse_str(&low_cache);
        let meter = summary.to_context_meter("sess-1", 1_000_000, 100_000);
        assert_eq!(meter.input_tokens, 1000);
        assert_eq!(meter.cache_read_tokens, 10);
        assert!(meter.rollover_recommended);

        let zero_window = summary.to_context_meter("sess-zero", 0, 100_000);
        assert_eq!(zero_window.context_window_tokens, 0);

        let reset_cache = format!(
            "{low_cache}{{\"input_tokens\":1000,\"cache_read_tokens\":950,\"output_tokens\":10}}\n"
        );
        let reset_meter = TranscriptReader::parse_str(&reset_cache)
            .to_context_meter("sess-2", 1_000_000, 100_000);
        assert!(!reset_meter.rollover_recommended);

        assert!(TranscriptReader::read_file("/nonexistent/animus/transcript.jsonl").is_err());
    }
}
