use animus_protocol::sidecar::*;
use serde_json::Value;

use crate::redaction::{redact_json_value, redact_text};

fn non_empty(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|s| !s.is_empty())
}

pub(crate) fn scrub_json_secrets(val: &mut Value, secrets: &dyn SecretProviderSpi) -> usize {
    match val {
        Value::String(s) => {
            let (clean, h) = secrets.scrub_registered_secrets(s);
            if h > 0 {
                *s = clean;
            }
            h
        }
        Value::Array(items) => items.iter_mut().fold(0usize, |a, v| {
            a.saturating_add(scrub_json_secrets(v, secrets))
        }),
        Value::Object(map) => map.values_mut().fold(0usize, |a, v| {
            a.saturating_add(scrub_json_secrets(v, secrets))
        }),
        _ => 0,
    }
}

pub(crate) fn scrub_text_full(text: &str, secrets: &dyn SecretProviderSpi) -> (String, usize) {
    let (t1, rep) = redact_text(text);
    let (t2, h2) = secrets.scrub_registered_secrets(&t1);
    (t2, rep.total_hits().saturating_add(h2))
}

pub(crate) fn scrub_json_full(val: &mut Value, secrets: &dyn SecretProviderSpi) -> usize {
    let rep = redact_json_value(val);
    rep.total_hits()
        .saturating_add(scrub_json_secrets(val, secrets))
}

pub(crate) fn handle_memory_op(
    memory: &mut dyn DualMemorySpi,
    secrets: &dyn SecretProviderSpi,
    op: ControlPlaneOp,
    mreq: MemorySpiRequest,
    now: u64,
) -> SidecarResponse {
    let ns = non_empty(mreq.namespace.as_deref()).unwrap_or("default");
    match op {
        ControlPlaneOp::MemoryPutState => {
            let (Some(key), Some(mut val)) = (non_empty(mreq.key.as_deref()), mreq.value) else {
                return SidecarResponse::deny(
                    DENY_MALFORMED_REQUEST,
                    "memory.key and memory.value are required",
                );
            };
            let hits = scrub_json_full(&mut val, secrets);
            match memory.put_state(ns, key, val, now, hits > 0) {
                Ok(mut entry) => {
                    let tot = hits.saturating_add(scrub_json_full(&mut entry.value, secrets));
                    let (sc, fc) = memory.counts();
                    SidecarResponse::allow(tot > 0, tot, None).with_memory_result(
                        MemorySpiResponse {
                            plane: Some(MemoryPlane::State),
                            state_entry: Some(entry),
                            facts: Vec::new(),
                            state_count: sc,
                            fact_count: fc,
                            redacted: tot > 0,
                            redaction_hits: tot,
                        },
                    )
                }
                Err(e) => SidecarResponse::deny(DENY_MEMORY_BUDGET_EXCEEDED, e),
            }
        }
        ControlPlaneOp::MemoryGetState => {
            let Some(key) = non_empty(mreq.key.as_deref()) else {
                return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "memory.key is required");
            };
            let (entry, hits) = match memory.get_state(ns, key) {
                Some(mut e) => {
                    let h = scrub_json_full(&mut e.value, secrets);
                    (Some(e), h)
                }
                None => (None, 0),
            };
            let (sc, fc) = memory.counts();
            SidecarResponse::allow(hits > 0, hits, None).with_memory_result(MemorySpiResponse {
                plane: Some(MemoryPlane::State),
                state_entry: entry,
                facts: Vec::new(),
                state_count: sc,
                fact_count: fc,
                redacted: hits > 0,
                redaction_hits: hits,
            })
        }
        ControlPlaneOp::MemoryAppendFact => {
            let Some(content) = non_empty(mreq.content.as_deref()) else {
                return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "memory.content is required");
            };
            let (clean, mut hits) = scrub_text_full(content, secrets);
            let tags: Vec<String> = mreq
                .tags
                .iter()
                .map(|t| {
                    let (st, h) = scrub_text_full(t, secrets);
                    hits = hits.saturating_add(h);
                    st
                })
                .collect();
            match memory.append_fact(ns, tags, clean, now, hits > 0) {
                Ok(mut fact) => {
                    let (c2, h2) = scrub_text_full(&fact.content, secrets);
                    fact.content = c2;
                    let tot = hits.saturating_add(h2);
                    let (sc, fc) = memory.counts();
                    SidecarResponse::allow(tot > 0, tot, None).with_memory_result(
                        MemorySpiResponse {
                            plane: Some(MemoryPlane::Fact),
                            state_entry: None,
                            facts: vec![fact],
                            state_count: sc,
                            fact_count: fc,
                            redacted: tot > 0,
                            redaction_hits: tot,
                        },
                    )
                }
                Err(e) => SidecarResponse::deny(DENY_MEMORY_BUDGET_EXCEEDED, e),
            }
        }
        ControlPlaneOp::MemoryQueryFacts => {
            let mut hits = 0usize;
            let facts: Vec<MemoryFactEntry> = memory
                .query_facts(ns, mreq.query.as_deref(), mreq.limit.unwrap_or(50))
                .into_iter()
                .map(|mut f| {
                    let (c, h) = scrub_text_full(&f.content, secrets);
                    f.content = c;
                    hits = hits.saturating_add(h);
                    f
                })
                .collect();
            let (sc, fc) = memory.counts();
            SidecarResponse::allow(hits > 0, hits, None).with_memory_result(MemorySpiResponse {
                plane: Some(MemoryPlane::Fact),
                state_entry: None,
                facts,
                state_count: sc,
                fact_count: fc,
                redacted: hits > 0,
                redaction_hits: hits,
            })
        }
        _ => {
            let (sc, fc) = memory.counts();
            SidecarResponse::allow(false, 0, None).with_memory_result(MemorySpiResponse {
                state_count: sc,
                fact_count: fc,
                ..MemorySpiResponse::default()
            })
        }
    }
}

pub(crate) fn handle_secret_op(
    secrets: &mut dyn SecretProviderSpi,
    op: ControlPlaneOp,
    sreq: SecretSpiRequest,
) -> SidecarResponse {
    match op {
        ControlPlaneOp::SecretRegister => {
            let (Some(alias), Some(raw)) =
                (non_empty(sreq.alias.as_deref()), sreq.raw_value.as_deref())
            else {
                return SidecarResponse::deny(
                    DENY_MALFORMED_REQUEST,
                    "secret.alias and secret.raw_value are required",
                );
            };
            match secrets.register_secret(alias, raw) {
                Ok(ph) => {
                    SidecarResponse::allow(false, 0, None).with_secret_result(SecretSpiResponse {
                        alias: Some(alias.to_string()),
                        placeholder: Some(ph),
                        registered: true,
                        ..SecretSpiResponse::default()
                    })
                }
                Err(e) => SidecarResponse::deny(DENY_MALFORMED_REQUEST, e),
            }
        }
        ControlPlaneOp::SecretResolveHandle => {
            let Some(alias) = non_empty(sreq.alias.as_deref()) else {
                return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "secret.alias is required");
            };
            match secrets.resolve_placeholder(alias) {
                Some(ph) => {
                    SidecarResponse::allow(false, 0, None).with_secret_result(SecretSpiResponse {
                        alias: Some(alias.to_string()),
                        placeholder: Some(ph),
                        registered: true,
                        ..SecretSpiResponse::default()
                    })
                }
                None => SidecarResponse::deny(
                    DENY_SECRET_NOT_FOUND,
                    format!("secret alias '{alias}' not registered"),
                ),
            }
        }
        ControlPlaneOp::SecretScrub => {
            let mut hits = 0usize;
            let scrubbed_text = sreq.text.as_deref().map(|t| {
                let (s, h) = scrub_text_full(t, secrets);
                hits = hits.saturating_add(h);
                s
            });
            let scrubbed_payload = sreq.payload.map(|mut v| {
                hits = hits.saturating_add(scrub_json_full(&mut v, secrets));
                v
            });
            SidecarResponse::allow(hits > 0, hits, scrubbed_payload.clone()).with_secret_result(
                SecretSpiResponse {
                    redacted: hits > 0,
                    redaction_hits: hits,
                    scrubbed_text,
                    scrubbed_payload,
                    ..SecretSpiResponse::default()
                },
            )
        }
        _ => SidecarResponse::allow(false, 0, None).with_secret_result(SecretSpiResponse {
            aliases: secrets.list_aliases(),
            ..SecretSpiResponse::default()
        }),
    }
}
