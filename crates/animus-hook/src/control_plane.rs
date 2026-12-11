use std::time::{SystemTime, UNIX_EPOCH};

use animus_protocol::sidecar::*;
use serde_json::Value;

use crate::policy_guard::evaluate_sidecar_request;
use crate::redaction::{redact_json_value, redact_text};

pub use animus_protocol::sidecar::{
    InMemoryDualMemory, InMemorySecretProvider, MAX_FACT_ENTRIES, MAX_SECRET_ALIASES,
    MAX_STATE_ENTRIES,
};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn non_empty(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|s| !s.is_empty())
}

fn scrub_json_secrets(val: &mut Value, secrets: &dyn SecretProviderSpi) -> usize {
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

fn scrub_text_full(text: &str, secrets: &dyn SecretProviderSpi) -> (String, usize) {
    let (t1, rep) = redact_text(text);
    let (t2, h2) = secrets.scrub_registered_secrets(&t1);
    (t2, rep.total_hits().saturating_add(h2))
}

fn scrub_json_full(val: &mut Value, secrets: &dyn SecretProviderSpi) -> usize {
    let rep = redact_json_value(val);
    rep.total_hits()
        .saturating_add(scrub_json_secrets(val, secrets))
}

fn req_fp(req: &SidecarRequest) -> PrefixFingerprint {
    PrefixFingerprint {
        model: req.model.clone(),
        effort: req.effort.clone(),
        tool_set_hash: req.tool_set_hash.clone(),
        prompt_prefix_hash: req.prompt_prefix_hash.clone(),
    }
}

pub struct SidecarControlPlane {
    policy: SidecarPolicyConfig,
    arbiter: WriteDomainArbiter,
    prefix_guard: PrefixStabilityGuard,
    memory: Box<dyn DualMemorySpi>,
    secrets: Box<dyn SecretProviderSpi>,
}

impl SidecarControlPlane {
    pub fn new(policy: SidecarPolicyConfig) -> Self {
        Self::with_providers(
            policy,
            Box::new(InMemoryDualMemory::new()),
            Box::new(InMemorySecretProvider::new()),
        )
    }

    pub fn with_providers(
        policy: SidecarPolicyConfig,
        memory: Box<dyn DualMemorySpi>,
        secrets: Box<dyn SecretProviderSpi>,
    ) -> Self {
        Self {
            policy,
            arbiter: WriteDomainArbiter::new(),
            prefix_guard: PrefixStabilityGuard::new(),
            memory,
            secrets,
        }
    }

    pub fn policy(&self) -> &SidecarPolicyConfig {
        &self.policy
    }

    pub fn evaluate_json(&mut self, raw: &[u8]) -> SidecarResponse {
        let Ok(text) = std::str::from_utf8(raw).map(str::trim) else {
            return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "invalid utf-8");
        };
        if text.is_empty() {
            return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "empty sidecar request");
        }
        let Ok(req) = serde_json::from_str::<SidecarRequest>(text) else {
            return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "invalid sidecar request json");
        };
        self.evaluate_request(req)
    }

    pub fn evaluate_request(&mut self, req: SidecarRequest) -> SidecarResponse {
        let now = now_ms();
        match req.op.unwrap_or(ControlPlaneOp::Evaluate) {
            ControlPlaneOp::Evaluate => self.handle_evaluate(req, now),
            ControlPlaneOp::LockAcquire => self.handle_lock_acquire(&req, now),
            ControlPlaneOp::LockRelease => self.handle_lock_release(&req),
            ControlPlaneOp::LockRenew => self.handle_lock_renew(&req, now),
            ControlPlaneOp::LockCheck => self.handle_lock_check(&req, now),
            ControlPlaneOp::LockList => {
                SidecarResponse::allow(false, 0, None).with_lock_result(LockArbitrationResult {
                    granted: true,
                    active_locks: self.arbiter.active_locks(now),
                    ..LockArbitrationResult::default()
                })
            }
            ControlPlaneOp::PrefixPin => match non_empty(req.session_id.as_deref()) {
                Some(sid) => SidecarResponse::allow(false, 0, None).with_prefix_status(
                    self.prefix_guard
                        .pin(sid, req_fp(&req), self.policy.min_prefix_cache_ratio),
                ),
                None => SidecarResponse::deny(DENY_MALFORMED_REQUEST, "session_id is required"),
            },
            ControlPlaneOp::PrefixCheck => match non_empty(req.session_id.as_deref()) {
                Some(sid) => match self.prefix_guard.evaluate_turn(
                    sid,
                    &req_fp(&req),
                    self.policy.min_prefix_cache_ratio,
                ) {
                    Ok(st) => SidecarResponse::allow(false, 0, None).with_prefix_status(st),
                    Err(err) => {
                        let (k, r, st) = *err;
                        SidecarResponse::deny(k.deny_code(), r).with_prefix_status(st)
                    }
                },
                None => SidecarResponse::deny(DENY_MALFORMED_REQUEST, "session_id is required"),
            },
            ControlPlaneOp::PrefixStats => match non_empty(req.session_id.as_deref()) {
                Some(sid) => SidecarResponse::allow(false, 0, None).with_prefix_status(
                    self.prefix_guard
                        .stats(sid, self.policy.min_prefix_cache_ratio),
                ),
                None => SidecarResponse::deny(DENY_MALFORMED_REQUEST, "session_id is required"),
            },
            op @ (ControlPlaneOp::MemoryPutState
            | ControlPlaneOp::MemoryGetState
            | ControlPlaneOp::MemoryAppendFact
            | ControlPlaneOp::MemoryQueryFacts
            | ControlPlaneOp::MemoryStats) => {
                self.handle_memory(op, req.memory.unwrap_or_default(), now)
            }
            op @ (ControlPlaneOp::SecretRegister
            | ControlPlaneOp::SecretResolveHandle
            | ControlPlaneOp::SecretScrub
            | ControlPlaneOp::SecretListAliases) => {
                self.handle_secret(op, req.secret.unwrap_or_default())
            }
        }
    }

    fn handle_evaluate(&mut self, req: SidecarRequest, now: u64) -> SidecarResponse {
        let mut p_status = None;
        if let Some(sid) = non_empty(req.session_id.as_deref()) {
            match self.prefix_guard.evaluate_turn(
                sid,
                &req_fp(&req),
                self.policy.min_prefix_cache_ratio,
            ) {
                Ok(st) => p_status = Some(st),
                Err(err) => {
                    let (k, r, st) = *err;
                    return SidecarResponse::deny(k.deny_code(), r).with_prefix_status(st);
                }
            }
        }
        if let Some(paths) = req.write_paths.as_deref().filter(|p| !p.is_empty()) {
            let worker = req.worker_id.as_deref().unwrap_or("");
            let res = if self.policy.write_locks.is_empty() && req.write_locks.is_none() {
                self.arbiter.check(worker, paths, &[], now)
            } else {
                let extra: Vec<WriteDomainLock> = self
                    .policy
                    .write_locks
                    .iter()
                    .chain(req.write_locks.iter().flatten())
                    .cloned()
                    .collect();
                self.arbiter.check(worker, paths, &extra, now)
            };
            if let Err(conflict) = res {
                let msg = format!(
                    "write path '{}' conflicts with lock '{}'",
                    conflict.requested_path, conflict.conflicting_owner
                );
                return SidecarResponse::deny(DENY_WRITE_DOMAIN_CONFLICT, msg).with_lock_result(
                    LockArbitrationResult {
                        granted: false,
                        conflict: Some(conflict),
                        ..LockArbitrationResult::default()
                    },
                );
            }
        }
        let mut resp = evaluate_sidecar_request(req, &self.policy);
        if resp.decision == "allow" {
            if let Some(val) = resp.sanitized_payload.as_mut() {
                let h = scrub_json_secrets(val, &*self.secrets);
                if h > 0 {
                    resp.redacted = true;
                    resp.redaction_hits = resp.redaction_hits.saturating_add(h);
                }
            }
        }
        if let Some(st) = p_status {
            resp = resp.with_prefix_status(st);
        }
        resp
    }

    fn handle_lock_acquire(&mut self, req: &SidecarRequest, now: u64) -> SidecarResponse {
        let (Some(owner), Some(paths)) = (
            non_empty(req.worker_id.as_deref()),
            req.write_paths.as_deref().filter(|p| !p.is_empty()),
        ) else {
            return SidecarResponse::deny(
                DENY_MALFORMED_REQUEST,
                "worker_id and write_paths are required",
            );
        };
        let ttl = req.lock_ttl_ms.unwrap_or(self.policy.default_lock_ttl_ms);
        match self.arbiter.acquire(owner, paths, now, ttl) {
            Ok(lease) => {
                SidecarResponse::allow(false, 0, None).with_lock_result(LockArbitrationResult {
                    granted: true,
                    fence_token: Some(lease.fence_token),
                    expires_at_ms: Some(lease.expires_at_ms),
                    ..LockArbitrationResult::default()
                })
            }
            Err(conflict) => SidecarResponse::deny(
                DENY_WRITE_DOMAIN_CONFLICT,
                format!(
                    "write path '{}' conflicts with '{}'",
                    conflict.requested_path, conflict.conflicting_owner
                ),
            )
            .with_lock_result(LockArbitrationResult {
                granted: false,
                conflict: Some(conflict),
                ..LockArbitrationResult::default()
            }),
        }
    }

    fn handle_lock_release(&mut self, req: &SidecarRequest) -> SidecarResponse {
        let Some(owner) = non_empty(req.worker_id.as_deref()) else {
            return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "worker_id is required");
        };
        if self.arbiter.release(owner, req.fence_token) {
            SidecarResponse::allow(false, 0, None).with_lock_result(LockArbitrationResult {
                granted: true,
                ..LockArbitrationResult::default()
            })
        } else {
            SidecarResponse::deny(DENY_LOCK_NOT_HELD, format!("lock not held by '{owner}'"))
        }
    }

    fn handle_lock_renew(&mut self, req: &SidecarRequest, now: u64) -> SidecarResponse {
        let (Some(owner), Some(token)) = (non_empty(req.worker_id.as_deref()), req.fence_token)
        else {
            return SidecarResponse::deny(
                DENY_MALFORMED_REQUEST,
                "worker_id and fence_token are required",
            );
        };
        let ttl = req.lock_ttl_ms.unwrap_or(self.policy.default_lock_ttl_ms);
        match self.arbiter.renew(owner, token, now, ttl) {
            Ok(lease) => {
                SidecarResponse::allow(false, 0, None).with_lock_result(LockArbitrationResult {
                    granted: true,
                    fence_token: Some(lease.fence_token),
                    expires_at_ms: Some(lease.expires_at_ms),
                    ..LockArbitrationResult::default()
                })
            }
            Err(e) => SidecarResponse::deny(DENY_LOCK_NOT_HELD, e),
        }
    }

    fn handle_lock_check(&mut self, req: &SidecarRequest, now: u64) -> SidecarResponse {
        let Some(paths) = req.write_paths.as_deref().filter(|p| !p.is_empty()) else {
            return SidecarResponse::deny(DENY_MALFORMED_REQUEST, "write_paths is required");
        };
        let worker = req.worker_id.as_deref().unwrap_or("");
        let extra: Vec<WriteDomainLock> = self
            .policy
            .write_locks
            .iter()
            .chain(req.write_locks.iter().flatten())
            .cloned()
            .collect();
        match self.arbiter.check(worker, paths, &extra, now) {
            Ok(()) => {
                SidecarResponse::allow(false, 0, None).with_lock_result(LockArbitrationResult {
                    granted: true,
                    ..LockArbitrationResult::default()
                })
            }
            Err(conflict) => SidecarResponse::deny(
                DENY_WRITE_DOMAIN_CONFLICT,
                format!(
                    "write path '{}' conflicts with '{}'",
                    conflict.requested_path, conflict.conflicting_owner
                ),
            )
            .with_lock_result(LockArbitrationResult {
                granted: false,
                conflict: Some(conflict),
                ..LockArbitrationResult::default()
            }),
        }
    }

    fn handle_memory(
        &mut self,
        op: ControlPlaneOp,
        mreq: MemorySpiRequest,
        now: u64,
    ) -> SidecarResponse {
        let ns = non_empty(mreq.namespace.as_deref()).unwrap_or("default");
        match op {
            ControlPlaneOp::MemoryPutState => {
                let (Some(key), Some(mut val)) = (non_empty(mreq.key.as_deref()), mreq.value)
                else {
                    return SidecarResponse::deny(
                        DENY_MALFORMED_REQUEST,
                        "memory.key and memory.value are required",
                    );
                };
                let hits = scrub_json_full(&mut val, &*self.secrets);
                match self.memory.put_state(ns, key, val, now, hits > 0) {
                    Ok(mut entry) => {
                        let tot =
                            hits.saturating_add(scrub_json_full(&mut entry.value, &*self.secrets));
                        let (sc, fc) = self.memory.counts();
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
                let (entry, hits) = match self.memory.get_state(ns, key) {
                    Some(mut e) => {
                        let h = scrub_json_full(&mut e.value, &*self.secrets);
                        (Some(e), h)
                    }
                    None => (None, 0),
                };
                let (sc, fc) = self.memory.counts();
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
                    return SidecarResponse::deny(
                        DENY_MALFORMED_REQUEST,
                        "memory.content is required",
                    );
                };
                let (clean, mut hits) = scrub_text_full(content, &*self.secrets);
                let tags: Vec<String> = mreq
                    .tags
                    .iter()
                    .map(|t| {
                        let (st, h) = scrub_text_full(t, &*self.secrets);
                        hits = hits.saturating_add(h);
                        st
                    })
                    .collect();
                match self.memory.append_fact(ns, tags, clean, now, hits > 0) {
                    Ok(mut fact) => {
                        let (c2, h2) = scrub_text_full(&fact.content, &*self.secrets);
                        fact.content = c2;
                        let tot = hits.saturating_add(h2);
                        let (sc, fc) = self.memory.counts();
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
                let facts: Vec<MemoryFactEntry> = self
                    .memory
                    .query_facts(ns, mreq.query.as_deref(), mreq.limit.unwrap_or(50))
                    .into_iter()
                    .map(|mut f| {
                        let (c, h) = scrub_text_full(&f.content, &*self.secrets);
                        f.content = c;
                        hits = hits.saturating_add(h);
                        f
                    })
                    .collect();
                let (sc, fc) = self.memory.counts();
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
                let (sc, fc) = self.memory.counts();
                SidecarResponse::allow(false, 0, None).with_memory_result(MemorySpiResponse {
                    state_count: sc,
                    fact_count: fc,
                    ..MemorySpiResponse::default()
                })
            }
        }
    }

    fn handle_secret(&mut self, op: ControlPlaneOp, sreq: SecretSpiRequest) -> SidecarResponse {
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
                match self.secrets.register_secret(alias, raw) {
                    Ok(ph) => SidecarResponse::allow(false, 0, None).with_secret_result(
                        SecretSpiResponse {
                            alias: Some(alias.to_string()),
                            placeholder: Some(ph),
                            registered: true,
                            ..SecretSpiResponse::default()
                        },
                    ),
                    Err(e) => SidecarResponse::deny(DENY_MALFORMED_REQUEST, e),
                }
            }
            ControlPlaneOp::SecretResolveHandle => {
                let Some(alias) = non_empty(sreq.alias.as_deref()) else {
                    return SidecarResponse::deny(
                        DENY_MALFORMED_REQUEST,
                        "secret.alias is required",
                    );
                };
                match self.secrets.resolve_placeholder(alias) {
                    Some(ph) => SidecarResponse::allow(false, 0, None).with_secret_result(
                        SecretSpiResponse {
                            alias: Some(alias.to_string()),
                            placeholder: Some(ph),
                            registered: true,
                            ..SecretSpiResponse::default()
                        },
                    ),
                    None => SidecarResponse::deny(
                        DENY_SECRET_NOT_FOUND,
                        format!("secret alias '{alias}' not registered"),
                    ),
                }
            }
            ControlPlaneOp::SecretScrub => {
                let mut hits = 0usize;
                let scrubbed_text = sreq.text.as_deref().map(|t| {
                    let (s, h) = scrub_text_full(t, &*self.secrets);
                    hits = hits.saturating_add(h);
                    s
                });
                let scrubbed_payload = sreq.payload.map(|mut v| {
                    hits = hits.saturating_add(scrub_json_full(&mut v, &*self.secrets));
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
                aliases: self.secrets.list_aliases(),
                ..SecretSpiResponse::default()
            }),
        }
    }
}
