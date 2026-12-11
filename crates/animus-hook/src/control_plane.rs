use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use animus_protocol::security::sha256_hex;
use animus_protocol::sidecar::*;

use crate::control_plane_spi::{handle_memory_op, handle_secret_op, scrub_json_secrets};
use crate::policy_guard::evaluate_sidecar_request;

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
    evolution: FrictionEvolutionEngine,
    receipts: VecDeque<GuardrailReceiptEntry>,
    total_evaluations: u64,
    allowed_count: u64,
    denied_count: u64,
    lock_conflicts: u64,
    receipt_seq: u64,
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
            evolution: FrictionEvolutionEngine::new(),
            receipts: VecDeque::with_capacity(MAX_COCKPIT_RECEIPTS),
            total_evaluations: 0,
            allowed_count: 0,
            denied_count: 0,
            lock_conflicts: 0,
            receipt_seq: 0,
            memory,
            secrets,
        }
    }

    pub fn with_evolution_config(mut self, threshold: u32, kill_date_ttl_ms: u64) -> Self {
        self.evolution = FrictionEvolutionEngine::with_config(threshold, kill_date_ttl_ms);
        self
    }

    pub fn policy(&self) -> &SidecarPolicyConfig {
        &self.policy
    }

    pub fn cockpit_projection(&mut self, now_ms: u64) -> AnimusCockpitProjection {
        let active_locks = self.arbiter.active_locks(now_ms);
        let prefix_cache_gauge = PrefixCacheGauge::from_statuses(
            self.prefix_guard
                .all_statuses(self.policy.min_prefix_cache_ratio),
            self.policy.min_prefix_cache_ratio,
        );
        let health = if prefix_cache_gauge.state == PrefixGaugeState::Breach {
            FlywheelHealth::Degraded
        } else {
            FlywheelHealth::Healthy
        };
        let evolution_draft_queue = EvolutionDraftQueueView::from_drafts(self.evolution.drafts());
        AnimusCockpitProjection {
            schema_version: COCKPIT_SCHEMA_VERSION,
            generated_at_ms: now_ms,
            extension_manifest: CockpitExtensionManifest::default(),
            flywheel: FlywheelStatus {
                health,
                total_evaluations: self.total_evaluations,
                allowed_count: self.allowed_count,
                denied_count: self.denied_count,
                friction_events: self.evolution.total_friction_events(),
                auto_promoted_drafts: self.evolution.promoted_count(),
                active_sessions: prefix_cache_gauge.tracked_sessions,
                pending_approvals: evolution_draft_queue.queued_count,
                last_sweep_at_ms: self.evolution.last_sweep_at_ms(),
            },
            write_domain_locks: WriteDomainLockStatus {
                active_count: active_locks.len(),
                conflict_count: self.lock_conflicts,
                active_locks,
            },
            prefix_cache_gauge,
            guardrail_receipts: self.receipts.iter().cloned().collect(),
            evolution_draft_queue,
        }
    }

    fn record_receipt(
        &mut self,
        op: &str,
        decision: &str,
        code: Option<&str>,
        target: Option<&str>,
        now_ms: u64,
    ) {
        self.total_evaluations = self.total_evaluations.saturating_add(1);
        if decision == "allow" {
            self.allowed_count = self.allowed_count.saturating_add(1);
        } else {
            self.denied_count = self.denied_count.saturating_add(1);
        }
        self.receipt_seq = self.receipt_seq.saturating_add(1);
        let digest = sha256_hex(
            format!(
                "{}:{}:{}:{}:{}",
                self.receipt_seq,
                op,
                decision,
                code.unwrap_or(""),
                now_ms
            )
            .as_bytes(),
        );
        if self.receipts.len() >= MAX_COCKPIT_RECEIPTS {
            self.receipts.pop_front();
        }
        self.receipts.push_back(GuardrailReceiptEntry {
            receipt_id: format!("rcpt-{}-{}", now_ms, self.receipt_seq),
            timestamp_ms: now_ms,
            op: op.to_string(),
            decision: decision.to_string(),
            code: code.map(ToOwned::to_owned),
            target: target.map(ToOwned::to_owned),
            digest_sha256: Some(digest),
            signed: false,
        });
    }

    fn auto_record_friction(
        &mut self,
        kind: FrictionKind,
        source_component: &str,
        summary: String,
        target_path: Option<String>,
        session_id: Option<String>,
        worker_id: Option<String>,
        now_ms: u64,
    ) -> FrictionRecordResult {
        self.evolution.record_friction(
            FrictionEvent {
                friction_key: None,
                kind,
                source_component: source_component.to_string(),
                summary,
                target_path,
                evidence_hash: None,
                observed_at_ms: Some(now_ms),
                session_id,
                worker_id,
            },
            now_ms,
        )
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
                    Ok(st) => {
                        self.record_receipt("prefix_check", "allow", None, Some(sid), now);
                        SidecarResponse::allow(false, 0, None).with_prefix_status(st)
                    }
                    Err(err) => {
                        let (k, r, st) = *err;
                        self.record_receipt(
                            "prefix_check",
                            "deny",
                            Some(k.deny_code()),
                            Some(sid),
                            now,
                        );
                        let fr = self.auto_record_friction(
                            FrictionKind::PrefixDrift,
                            "prefix_guard",
                            format!("{}: {r}", k.deny_code()),
                            Some(sid.to_string()),
                            Some(sid.to_string()),
                            req.worker_id.clone(),
                            now,
                        );
                        SidecarResponse::deny(k.deny_code(), r)
                            .with_prefix_status(st)
                            .with_friction_result(fr)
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
            ControlPlaneOp::FrictionRecord => match req.friction {
                Some(ev) => {
                    let res = self.evolution.record_friction(ev, now);
                    SidecarResponse::allow(false, 0, None).with_friction_result(res)
                }
                None => SidecarResponse::deny(DENY_MALFORMED_REQUEST, "friction event is required"),
            },
            ControlPlaneOp::EvolutionSweep => {
                let report = self.evolution.sweep_kill_dates(now);
                SidecarResponse::allow(false, 0, None).with_sweep_report(report)
            }
            ControlPlaneOp::EvolutionQueue => {
                let queue = EvolutionDraftQueueView::from_drafts(self.evolution.drafts());
                SidecarResponse::allow(false, 0, None).with_evolution_queue(queue)
            }
            ControlPlaneOp::EvolutionDecide => {
                let (Some(draft_id), Some(approve)) =
                    (non_empty(req.draft_id.as_deref()), req.approve)
                else {
                    return SidecarResponse::deny(
                        DENY_MALFORMED_REQUEST,
                        "draft_id and approve are required",
                    );
                };
                match self.evolution.decide_draft(draft_id, approve, now) {
                    Ok(draft) => SidecarResponse::allow(false, 0, None).with_evolution_draft(draft),
                    Err(msg) => {
                        let code = if msg.contains("kill_date_ms") {
                            DENY_DRAFT_EXPIRED
                        } else {
                            DENY_DRAFT_NOT_FOUND
                        };
                        SidecarResponse::deny(code, msg)
                    }
                }
            }
            ControlPlaneOp::CockpitSnapshot => {
                let proj = self.cockpit_projection(now);
                SidecarResponse::allow(false, 0, None).with_cockpit(proj)
            }
        }
    }

    fn handle_evaluate(&mut self, req: SidecarRequest, now: u64) -> SidecarResponse {
        let sid_owned = non_empty(req.session_id.as_deref()).map(ToOwned::to_owned);
        let worker_owned = req.worker_id.clone();
        let mut p_status = None;
        if let Some(sid) = sid_owned.as_deref() {
            match self.prefix_guard.evaluate_turn(
                sid,
                &req_fp(&req),
                self.policy.min_prefix_cache_ratio,
            ) {
                Ok(st) => p_status = Some(st),
                Err(err) => {
                    let (k, r, st) = *err;
                    self.record_receipt("evaluate", "deny", Some(k.deny_code()), Some(sid), now);
                    let fr = self.auto_record_friction(
                        FrictionKind::PrefixDrift,
                        "prefix_guard",
                        format!("{}: {r}", k.deny_code()),
                        Some(sid.to_string()),
                        sid_owned,
                        worker_owned,
                        now,
                    );
                    return SidecarResponse::deny(k.deny_code(), r)
                        .with_prefix_status(st)
                        .with_friction_result(fr);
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
                self.lock_conflicts = self.lock_conflicts.saturating_add(1);
                let msg = format!(
                    "write path '{}' conflicts with lock '{}'",
                    conflict.requested_path, conflict.conflicting_owner
                );
                self.record_receipt(
                    "evaluate",
                    "deny",
                    Some(DENY_WRITE_DOMAIN_CONFLICT),
                    Some(&conflict.requested_path),
                    now,
                );
                let fr = self.auto_record_friction(
                    FrictionKind::WriteDomainConflict,
                    "write_domain_arbiter",
                    msg.clone(),
                    Some(conflict.requested_path.clone()),
                    sid_owned,
                    worker_owned,
                    now,
                );
                return SidecarResponse::deny(DENY_WRITE_DOMAIN_CONFLICT, msg)
                    .with_lock_result(LockArbitrationResult {
                        granted: false,
                        conflict: Some(conflict),
                        ..LockArbitrationResult::default()
                    })
                    .with_friction_result(fr);
            }
        }
        let target_hint = req.write_paths.as_ref().and_then(|v| v.first().cloned());
        let mut resp = evaluate_sidecar_request(req, &self.policy);
        if resp.decision == "allow" {
            if let Some(val) = resp.sanitized_payload.as_mut() {
                let h = scrub_json_secrets(val, &*self.secrets);
                if h > 0 {
                    resp.redacted = true;
                    resp.redaction_hits = resp.redaction_hits.saturating_add(h);
                }
            }
            self.record_receipt("evaluate", "allow", None, target_hint.as_deref(), now);
        } else {
            self.record_receipt(
                "evaluate",
                &resp.decision,
                resp.code.as_deref(),
                target_hint.as_deref(),
                now,
            );
            let fr = self.auto_record_friction(
                FrictionKind::PolicyDeny,
                "policy_guard",
                format!(
                    "{}: {}",
                    resp.code.as_deref().unwrap_or("DENY"),
                    resp.reason.as_deref().unwrap_or("policy denied")
                ),
                target_hint,
                sid_owned,
                worker_owned,
                now,
            );
            resp = resp.with_friction_result(fr);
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
            Err(conflict) => {
                self.lock_conflicts = self.lock_conflicts.saturating_add(1);
                let msg = format!(
                    "write path '{}' conflicts with '{}'",
                    conflict.requested_path, conflict.conflicting_owner
                );
                self.record_receipt(
                    "lock_acquire",
                    "deny",
                    Some(DENY_WRITE_DOMAIN_CONFLICT),
                    Some(&conflict.requested_path),
                    now,
                );
                let fr = self.auto_record_friction(
                    FrictionKind::WriteDomainConflict,
                    "write_domain_arbiter",
                    msg.clone(),
                    Some(conflict.requested_path.clone()),
                    req.session_id.clone(),
                    Some(owner.to_string()),
                    now,
                );
                SidecarResponse::deny(DENY_WRITE_DOMAIN_CONFLICT, msg)
                    .with_lock_result(LockArbitrationResult {
                        granted: false,
                        conflict: Some(conflict),
                        ..LockArbitrationResult::default()
                    })
                    .with_friction_result(fr)
            }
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
        handle_memory_op(&mut *self.memory, &*self.secrets, op, mreq, now)
    }

    fn handle_secret(&mut self, op: ControlPlaneOp, sreq: SecretSpiRequest) -> SidecarResponse {
        handle_secret_op(&mut *self.secrets, op, sreq)
    }
}
