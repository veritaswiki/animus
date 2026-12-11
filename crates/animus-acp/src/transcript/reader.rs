use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::Path;

use crate::error::AcpError;

use super::parser::parse_record;
use super::{
    TranscriptEntry, TranscriptSummary, MAX_TRANSCRIPT_ENTRIES, MAX_TRANSCRIPT_LINE_BYTES,
};

enum BoundedLineStatus {
    Eof,
    Line,
    Oversized,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<BoundedLineStatus> {
    buf.clear();
    let mut read_any = false;
    let mut oversized = false;

    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            break;
        }
        read_any = true;

        let (chunk_len, found_newline) = match available.iter().position(|&b| b == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (available.len(), false),
        };

        if !oversized {
            let mut content_len = chunk_len.saturating_sub(usize::from(found_newline));
            if found_newline && content_len > 0 && available.get(content_len - 1) == Some(&b'\r') {
                content_len -= 1;
            }
            if buf.len().saturating_add(content_len) > max_bytes {
                oversized = true;
                buf.clear();
            } else if let Some(slice) = available.get(..content_len) {
                buf.extend_from_slice(slice);
            }
        }

        reader.consume(chunk_len);
        if found_newline {
            break;
        }
    }

    if !read_any {
        return Ok(BoundedLineStatus::Eof);
    }
    if oversized {
        return Ok(BoundedLineStatus::Oversized);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(BoundedLineStatus::Line)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TranscriptReader;

impl TranscriptReader {
    pub fn read_file(path: impl AsRef<Path>) -> Result<TranscriptSummary, AcpError> {
        let file = File::open(path)?;
        Self::read_from_buf(BufReader::new(file))
    }

    pub fn parse_str(contents: &str) -> TranscriptSummary {
        Self::read_from_buf(contents.as_bytes()).unwrap_or_default()
    }

    pub(super) fn read_from_buf<R: BufRead>(mut reader: R) -> Result<TranscriptSummary, AcpError> {
        let mut summary = TranscriptSummary::default();
        let mut entries_window: VecDeque<TranscriptEntry> = VecDeque::new();
        let mut line_buf = Vec::new();
        let mut line_number: usize = 0;

        loop {
            match read_bounded_line(&mut reader, &mut line_buf, MAX_TRANSCRIPT_LINE_BYTES)? {
                BoundedLineStatus::Eof => break,
                BoundedLineStatus::Oversized => {
                    line_number = line_number.saturating_add(1);
                    continue;
                }
                BoundedLineStatus::Line => {
                    line_number = line_number.saturating_add(1);
                }
            }

            let Ok(line) = std::str::from_utf8(&line_buf) else {
                continue;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };

            if let Some(entry) = parse_record(line_number, &val) {
                record_entry(&mut summary, &mut entries_window, entry);
            }
        }

        summary.entries = Vec::from(entries_window);
        Ok(summary)
    }
}

fn record_entry(
    summary: &mut TranscriptSummary,
    entries_window: &mut VecDeque<TranscriptEntry>,
    entry: TranscriptEntry,
) {
    summary.total_input_tokens = summary
        .total_input_tokens
        .saturating_add(entry.input_tokens);
    summary.total_cache_read_tokens = summary
        .total_cache_read_tokens
        .saturating_add(entry.cache_read_tokens);
    summary.total_output_tokens = summary
        .total_output_tokens
        .saturating_add(entry.output_tokens);

    if entry.input_tokens > 0 || entry.output_tokens > 0 || entry.cache_read_tokens > 0 {
        summary.latest_input_tokens = entry.input_tokens;
        summary.latest_cache_read_tokens = entry.cache_read_tokens;
        summary.latest_output_tokens = entry.output_tokens;
    }

    let is_planner = entry
        .entry_type
        .as_deref()
        .is_some_and(|t| t.to_ascii_uppercase().contains("PLANNER_RESPONSE"))
        || entry.input_tokens > 0
        || entry.output_tokens > 0
        || !entry.tool_calls.is_empty()
        || entry.thinking.is_some();

    if is_planner {
        summary.planner_turns = summary.planner_turns.saturating_add(1);
    }

    summary.tool_call_count = summary
        .tool_call_count
        .saturating_add(entry.tool_calls.len());

    if entries_window.len() == MAX_TRANSCRIPT_ENTRIES {
        entries_window.pop_front();
    }
    entries_window.push_back(entry);
}
