use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use animus_protocol::security::sha256_hex;
use animus_protocol::{DefectSeverity, DefectSource, SelfCritiqueDefect};

use crate::error::CoreError;
use crate::evolution::{EvolutionEngine, ImpossibleRegistry, ImpossibleStatus, TraceOutcome};
use crate::self_improve::ui_visual_gate::UiVisualAuditEvidence;

const MAX_TRANSCRIPT_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TRANSCRIPT_LINE_BYTES: usize = 256 * 1024;
const MAX_TRANSCRIPT_LINES: usize = 50_000;

#[derive(Debug, Clone, Default)]
pub struct SelfCritiqueInput {
    pub workspace_root: Option<PathBuf>,
    pub transcript_paths: Vec<PathBuf>,
    pub arch_check_output: Option<String>,
    pub manual_defects: Vec<SelfCritiqueDefect>,
    pub ui_visual_audit: Option<UiVisualAuditEvidence>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SelfCritiqueScanner;

#[derive(Debug, Clone)]
struct RawDefect {
    source: DefectSource,
    severity: DefectSeverity,
    title: String,
    description: String,
    file_hint: Option<String>,
    line_hint: Option<u32>,
    definition_of_done: String,
    recurrence_count: u32,
}

impl SelfCritiqueScanner {
    pub fn scan(
        input: &SelfCritiqueInput,
        evolution: Option<&EvolutionEngine>,
    ) -> Result<Vec<SelfCritiqueDefect>, CoreError> {
        let mut raw = Vec::new();

        for path in &input.transcript_paths {
            match std::fs::symlink_metadata(path) {
                Ok(_) => scan_transcript_file(path, &mut raw)?,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(CoreError::Io(err)),
            }
        }

        if let Some(engine) = evolution {
            scan_evolution_engine(engine, &mut raw)?;
        }

        if let Some(ref output) = input.arch_check_output {
            scan_arch_check_output(output, &mut raw);
        }

        for manual in &input.manual_defects {
            raw.push(RawDefect {
                source: manual.source,
                severity: manual.severity,
                title: manual.title.clone(),
                description: manual.description.clone(),
                file_hint: manual.file_hint.clone(),
                line_hint: manual.line_hint,
                definition_of_done: manual.definition_of_done.clone(),
                recurrence_count: manual.recurrence_count.max(1),
            });
        }

        Ok(deduplicate_and_rank(raw))
    }
}

fn scan_transcript_file(path: &Path, out: &mut Vec<RawDefect>) -> Result<(), CoreError> {
    let link_meta = std::fs::symlink_metadata(path)?;
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("transcript path is not a regular file: {}", path.display()),
        )));
    }

    let file = File::open(path)?;
    let handle_meta = file.metadata()?;
    if !handle_meta.file_type().is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "transcript handle is not a regular file: {}",
                path.display()
            ),
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (handle_meta.dev(), handle_meta.ino()) != (link_meta.dev(), link_meta.ino()) {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("transcript file changed during open: {}", path.display()),
            )));
        }
    }

    if handle_meta.len() > MAX_TRANSCRIPT_FILE_BYTES {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "transcript file exceeds maximum size of {} bytes",
                MAX_TRANSCRIPT_FILE_BYTES
            ),
        )));
    }

    let bounded = std::io::Read::take(file, MAX_TRANSCRIPT_FILE_BYTES.saturating_add(1));
    let mut reader = BufReader::new(bounded);
    let mut line_buf = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut line_count: usize = 0;
    let max_line_read = u64::try_from(MAX_TRANSCRIPT_LINE_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);

    loop {
        line_buf.clear();
        let bytes_read = reader
            .by_ref()
            .take(max_line_read)
            .read_until(b'\n', &mut line_buf)?;
        if bytes_read == 0 {
            break;
        }

        if bytes_read > MAX_TRANSCRIPT_LINE_BYTES {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "transcript line exceeds maximum length of {} bytes",
                    MAX_TRANSCRIPT_LINE_BYTES
                ),
            )));
        }

        total_bytes = total_bytes.saturating_add(u64::try_from(bytes_read).unwrap_or(u64::MAX));
        if total_bytes > MAX_TRANSCRIPT_FILE_BYTES {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "transcript file exceeds maximum size of {} bytes",
                    MAX_TRANSCRIPT_FILE_BYTES
                ),
            )));
        }

        line_count = line_count.saturating_add(1);
        if line_count > MAX_TRANSCRIPT_LINES {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "transcript exceeds maximum line count of {}",
                    MAX_TRANSCRIPT_LINES
                ),
            )));
        }

        let line = std::str::from_utf8(&line_buf).map_err(|err| {
            CoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if let Some(defect) = parse_transcript_failure(&val) {
            out.push(defect);
        }
    }
    Ok(())
}

fn parse_transcript_failure(val: &serde_json::Value) -> Option<RawDefect> {
    let obj = val.as_object()?;
    let event_type = obj
        .get("type")
        .or_else(|| obj.get("event"))
        .or_else(|| obj.get("stepType"))
        .or_else(|| obj.get("step_type"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let status = obj
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let ok_false = obj.get("ok").and_then(serde_json::Value::as_bool) == Some(false);
    let timed_out = obj
        .get("timedOut")
        .or_else(|| obj.get("timed_out"))
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    let exit_nonzero = obj
        .get("exitCode")
        .or_else(|| obj.get("exit_code"))
        .and_then(serde_json::Value::as_i64)
        .is_some_and(|code| code != 0);

    let error_msg = extract_error_message(obj);
    let status_bad = matches!(
        status.to_ascii_lowercase().as_str(),
        "error" | "failed" | "timeout" | "timed_out" | "crashed"
    );
    let event_bad = {
        let lower = event_type.to_ascii_lowercase();
        lower.contains("error") || lower.contains("fail") || lower.contains("timeout")
    };

    if !(ok_false || timed_out || exit_nonzero || status_bad || event_bad || error_msg.is_some()) {
        return None;
    }

    let detail = error_msg.unwrap_or_else(|| {
        if timed_out {
            "transcript operation timed out".to_string()
        } else if !status.is_empty() {
            format!("transcript step exited with status '{status}'")
        } else {
            format!("transcript failure in event '{event_type}'")
        }
    });

    let detail_lower = detail.to_ascii_lowercase();
    let is_timeout =
        timed_out || detail_lower.contains("timeout") || detail_lower.contains("timed out");
    let is_panic = detail_lower.contains("panic") || detail_lower.contains("fatal");
    let severity = if is_panic {
        DefectSeverity::P0
    } else if is_timeout || exit_nonzero {
        DefectSeverity::P1
    } else {
        DefectSeverity::P2
    };

    let (file_hint, line_hint) = extract_file_and_line_hint(&detail)
        .or_else(|| {
            obj.get("file")
                .or_else(|| obj.get("path"))
                .and_then(serde_json::Value::as_str)
                .map(|f| {
                    let ln = obj
                        .get("line")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|v| u32::try_from(v).ok());
                    (Some(f.to_string()), ln)
                })
        })
        .unwrap_or((None, None));

    let title = if is_timeout {
        format!(
            "Resolve transcript timeout: {}",
            summarize_headline(&detail)
        )
    } else {
        format!("Fix transcript failure: {}", summarize_headline(&detail))
    };

    let dod = match &file_hint {
        Some(f) => {
            format!("Add regression test covering '{f}' and verify zero transcript failures")
        }
        None => "Add regression test proving failure no longer reproduces in transcript replay"
            .to_string(),
    };

    Some(RawDefect {
        source: DefectSource::TranscriptFailure,
        severity,
        title,
        description: detail,
        file_hint,
        line_hint,
        definition_of_done: dod,
        recurrence_count: 1,
    })
}

fn extract_error_message(obj: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    if let Some(err) = obj.get("error") {
        if let Some(s) = err.as_str() {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
        if let Some(err_obj) = err.as_object() {
            if let Some(msg) = err_obj.get("message").and_then(serde_json::Value::as_str) {
                if !msg.trim().is_empty() {
                    return Some(msg.trim().to_string());
                }
            }
        }
    }
    for key in ["errorMessage", "error_message", "stderr"] {
        if let Some(s) = obj.get(key).and_then(serde_json::Value::as_str) {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
    }
    None
}

fn scan_evolution_engine(
    engine: &EvolutionEngine,
    out: &mut Vec<RawDefect>,
) -> Result<(), CoreError> {
    let telemetry = engine.revert_telemetry_report(20)?;
    if telemetry.step_down_triggered || telemetry.reverted_changes > 0 {
        let severity = if telemetry.revert_rate > telemetry.threshold {
            DefectSeverity::P0
        } else if telemetry.step_down_triggered {
            DefectSeverity::P1
        } else {
            DefectSeverity::P2
        };
        let description = telemetry.alert.clone().unwrap_or_else(|| {
            format!(
                "Observed {}/{} reverted changes ({:.1}% vs {:.1}% cap)",
                telemetry.reverted_changes,
                telemetry.total_changes,
                telemetry.revert_rate * 100.0,
                telemetry.threshold * 100.0
            )
        });
        out.push(RawDefect {
            source: DefectSource::RevertTelemetry,
            severity,
            title: "Reduce elevated evolution revert rate".to_string(),
            description,
            file_hint: Some("crates/animus-core/src/evolution.rs".to_string()),
            line_hint: None,
            definition_of_done: format!(
                "Bring rolling revert rate strictly below {:.1}% across shadow replay",
                telemetry.threshold * 100.0
            ),
            recurrence_count: u32::try_from(telemetry.reverted_changes.max(1)).unwrap_or(u32::MAX),
        });
    }

    for trace in engine.read_traces()? {
        if matches!(trace.outcome, TraceOutcome::Failed | TraceOutcome::Reverted) {
            let gates = if trace.failed_gates.is_empty() {
                "runtime".to_string()
            } else {
                trace.failed_gates.join(", ")
            };
            let sev = if trace.outcome == TraceOutcome::Reverted || trace.rework_rounds >= 2 {
                DefectSeverity::P1
            } else {
                DefectSeverity::P2
            };
            out.push(RawDefect {
                source: DefectSource::RevertTelemetry,
                severity: sev,
                title: format!("Stabilize failing gate(s): {gates}"),
                description: format!(
                    "Task '{}' ended as {:?} after {} rework round(s) (failed gates: {gates})",
                    trace.task_summary, trace.outcome, trace.rework_rounds
                ),
                file_hint: None,
                line_hint: None,
                definition_of_done: format!(
                    "Eliminate rework on gate(s) [{gates}] and verify clean shadow replay"
                ),
                recurrence_count: u32::from(trace.rework_rounds).max(1),
            });
        }
    }

    let impossible = ImpossibleRegistry::load(engine.impossible_file_path())?;
    for entry in impossible.entries() {
        match entry.status {
            ImpossibleStatus::NewlySolvable => {
                if let Some(ref crutch) = entry.crutch_asset_path {
                    out.push(RawDefect {
                        source: DefectSource::ImpossibleLog,
                        severity: DefectSeverity::P2,
                        title: format!("Prune obsolete harness crutch for {}", entry.id),
                        description: format!(
                            "'{}' is now solvable under '{}' — crutch '{}' can be safely removed",
                            entry.title, entry.model_baseline, crutch
                        ),
                        file_hint: Some(crutch.clone()),
                        line_hint: None,
                        definition_of_done: format!(
                            "Remove obsolete crutch '{crutch}', mark {} crutch_removed, and pass all 4 gates",
                            entry.id
                        ),
                        recurrence_count: 1,
                    });
                }
            }
            ImpossibleStatus::StillImpossible => {
                out.push(RawDefect {
                    source: DefectSource::ImpossibleLog,
                    severity: DefectSeverity::P2,
                    title: format!("Address capability gap {}: {}", entry.id, entry.title),
                    description: format!(
                        "Model baseline '{}': {}",
                        entry.model_baseline, entry.failure_symptom
                    ),
                    file_hint: entry.crutch_asset_path.clone(),
                    line_hint: None,
                    definition_of_done: format!(
                        "Provide deterministic guard or test verifying mitigation for {}",
                        entry.id
                    ),
                    recurrence_count: 1,
                });
            }
            ImpossibleStatus::CrutchRemoved => {}
        }
    }

    Ok(())
}

fn scan_arch_check_output(output: &str, out: &mut Vec<RawDefect>) {
    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        let Some(body) = trimmed.strip_prefix("- ") else {
            continue;
        };
        let (file_hint, line_hint) = extract_file_and_line_hint(body).unwrap_or((None, None));
        let lower = body.to_ascii_lowercase();
        let severity = if lower.contains("secret")
            || lower.contains("forbidden")
            || lower.contains("unsafe")
            || lower.contains("allow-same-origin")
        {
            DefectSeverity::P0
        } else {
            DefectSeverity::P1
        };

        let title = match (&file_hint, line_hint) {
            (Some(file), Some(ln)) => format!("Resolve arch gate violation at {file}:{ln}"),
            (Some(file), None) => format!("Resolve arch gate violation in {file}"),
            _ => format!("Resolve arch gate violation: {}", summarize_headline(body)),
        };

        let dod = match &file_hint {
            Some(file) => format!("scripts/arch-check.sh reports 0 violations for '{file}'"),
            None => "scripts/arch-check.sh passes all architecture gates cleanly".to_string(),
        };

        out.push(RawDefect {
            source: DefectSource::ArchGateViolation,
            severity,
            title,
            description: body.to_string(),
            file_hint,
            line_hint,
            definition_of_done: dod,
            recurrence_count: 1,
        });
    }
}

fn deduplicate_and_rank(raw_items: Vec<RawDefect>) -> Vec<SelfCritiqueDefect> {
    let mut grouped: BTreeMap<String, RawDefect> = BTreeMap::new();

    for item in raw_items {
        let key = format!(
            "{:?}|{}|{}|{}",
            item.source,
            item.title.trim().to_ascii_lowercase(),
            item.file_hint
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase(),
            item.line_hint.unwrap_or(0)
        );
        if let Some(existing) = grouped.get_mut(&key) {
            existing.recurrence_count = existing
                .recurrence_count
                .saturating_add(item.recurrence_count.max(1));
            if item.severity < existing.severity {
                existing.severity = item.severity;
            }
        } else {
            grouped.insert(key, item);
        }
    }

    let mut ranked: Vec<SelfCritiqueDefect> = grouped
        .into_values()
        .map(|item| {
            let evidence_input = format!(
                "{:?}\0{}\0{}\0{}\0{}",
                item.source,
                item.file_hint.as_deref().unwrap_or(""),
                item.line_hint.unwrap_or(0),
                item.title.trim(),
                item.description.trim()
            );
            let evidence_hash = sha256_hex(evidence_input.as_bytes());
            let defect_id = format!("def-{}", evidence_hash.get(..12).unwrap_or(&evidence_hash));
            let score = compute_defect_score(
                item.severity,
                item.recurrence_count,
                item.file_hint.as_deref(),
            );
            SelfCritiqueDefect {
                defect_id,
                source: item.source,
                severity: item.severity,
                title: item.title,
                description: item.description,
                file_hint: item.file_hint,
                line_hint: item.line_hint,
                evidence_hash,
                definition_of_done: item.definition_of_done,
                recurrence_count: item.recurrence_count,
                score,
            }
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.severity.cmp(&b.severity))
            .then_with(|| b.recurrence_count.cmp(&a.recurrence_count))
            .then_with(|| a.defect_id.cmp(&b.defect_id))
    });
    ranked
}

fn compute_defect_score(
    severity: DefectSeverity,
    recurrence_count: u32,
    file_hint: Option<&str>,
) -> f64 {
    let sev_weight = match severity {
        DefectSeverity::P0 => 1.00,
        DefectSeverity::P1 => 0.78,
        DefectSeverity::P2 => 0.52,
        DefectSeverity::P3 => 0.30,
    };
    let recurrence_factor = 1.0 + f64::from(recurrence_count.saturating_sub(1).min(8)) * 0.25;
    let blast_factor = match file_hint.unwrap_or_default() {
        p if p.contains("animus-protocol")
            || p.contains("animus-core")
            || p.contains("security") =>
        {
            1.25
        }
        p if p.contains("animus-daemon")
            || p.contains("animus-acp")
            || p.contains("animus-cli") =>
        {
            1.10
        }
        _ => 1.00,
    };
    let raw = sev_weight * recurrence_factor * blast_factor;
    (raw / (raw + 0.35)).clamp(0.05, 0.99)
}

fn extract_file_and_line_hint(text: &str) -> Option<(Option<String>, Option<u32>)> {
    for token in text.split_whitespace() {
        let cleaned = token
            .trim_matches(|c: char| matches!(c, '\'' | '"' | '(' | ')' | '[' | ']' | ',' | ';'));
        if cleaned.contains('/') && !cleaned.starts_with("http") {
            let trimmed_colon = cleaned.trim_end_matches(':');
            let parts: Vec<&str> = trimmed_colon.split(':').collect();
            if parts.len() >= 2 {
                if let Ok(line_no) = parts[1].parse::<u32>() {
                    if is_source_file_hint(parts[0]) {
                        return Some((Some(parts[0].to_string()), Some(line_no)));
                    }
                }
            }
            if is_source_file_hint(trimmed_colon) {
                return Some((Some(trimmed_colon.to_string()), None));
            }
        }
    }
    None
}

fn is_source_file_hint(candidate: &str) -> bool {
    let lower = candidate.to_ascii_lowercase();
    lower.ends_with(".rs")
        || lower.ends_with(".go")
        || lower.ends_with(".ts")
        || lower.ends_with(".js")
        || lower.ends_with(".toml")
        || lower.ends_with(".sh")
        || lower.ends_with(".json")
        || lower.ends_with(".yaml")
        || lower.ends_with(".yml")
        || lower.ends_with(".md")
}

fn summarize_headline(text: &str) -> String {
    let first = text.lines().next().unwrap_or(text).trim();
    if first.chars().count() <= 72 {
        first.to_string()
    } else {
        let short: String = first.chars().take(69).collect();
        format!("{short}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_transcript_files_valid_and_dangling(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("real.jsonl");
        std::fs::write(&target, "{\"type\":\"tool_call\",\"ok\":false}\n")?;

        let valid_link = dir.path().join("valid-link.jsonl");
        std::os::unix::fs::symlink(&target, &valid_link)?;

        let input = SelfCritiqueInput {
            transcript_paths: vec![valid_link],
            ..Default::default()
        };
        let err = SelfCritiqueScanner::scan(&input, None).err();
        assert!(matches!(
            err,
            Some(CoreError::Io(ref io_err)) if io_err.kind() == std::io::ErrorKind::InvalidData
        ));

        let missing_target = dir.path().join("missing.jsonl");
        let dangling_link = dir.path().join("dangling-link.jsonl");
        std::os::unix::fs::symlink(&missing_target, &dangling_link)?;

        let dangling_input = SelfCritiqueInput {
            transcript_paths: vec![dangling_link],
            ..Default::default()
        };
        let dangling_err = SelfCritiqueScanner::scan(&dangling_input, None).err();
        assert!(matches!(
            dangling_err,
            Some(CoreError::Io(ref io_err)) if io_err.kind() == std::io::ErrorKind::InvalidData
        ));

        Ok(())
    }

    #[test]
    fn rejects_oversized_single_transcript_line() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("oversized-line.jsonl");
        let mut file = File::create(&path)?;
        let payload = vec![b'a'; MAX_TRANSCRIPT_LINE_BYTES + 1];
        file.write_all(&payload)?;
        file.flush()?;

        let input = SelfCritiqueInput {
            transcript_paths: vec![path],
            ..Default::default()
        };
        let err = SelfCritiqueScanner::scan(&input, None).err();
        assert!(matches!(
            err,
            Some(CoreError::Io(ref io_err)) if io_err.kind() == std::io::ErrorKind::InvalidData
        ));

        Ok(())
    }

    #[test]
    fn scans_valid_bounded_jsonl_transcript_failures() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("valid.jsonl");
        std::fs::write(
            &path,
            concat!(
                "{\"type\":\"tool_call\",\"ok\":true}\n",
                "{\"type\":\"tool_call\",\"ok\":false,\"error\":\"panic in crates/animus-core/src/lib.rs:42\"}\n"
            ),
        )?;

        let input = SelfCritiqueInput {
            transcript_paths: vec![path],
            ..Default::default()
        };
        let defects = SelfCritiqueScanner::scan(&input, None)?;
        assert_eq!(defects.len(), 1);
        assert_eq!(defects[0].source, DefectSource::TranscriptFailure);
        assert_eq!(defects[0].severity, DefectSeverity::P0);
        assert_eq!(
            defects[0].file_hint.as_deref(),
            Some("crates/animus-core/src/lib.rs")
        );
        assert_eq!(defects[0].line_hint, Some(42));

        Ok(())
    }
}
