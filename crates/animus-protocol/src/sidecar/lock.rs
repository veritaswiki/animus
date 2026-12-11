use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::WriteDomainLock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockConflict {
    pub conflicting_owner: String,
    pub conflicting_path: String,
    pub requested_path: String,
    pub conflicting_fence_token: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockLease {
    pub owner: String,
    pub paths: Vec<String>,
    pub fence_token: u64,
    pub acquired_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LockArbitrationResult {
    pub granted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence_token: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<LockConflict>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_locks: Vec<LockLease>,
}

pub fn normalize_write_path(raw: &str) -> Option<String> {
    if raw.contains('\0') {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let replaced = trimmed.replace('\\', "/");
    let is_abs = replaced.starts_with('/');
    let mut segments = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return is_abs.then(|| "/".to_string());
    }
    let joined = segments.join("/");
    if is_abs {
        Some(format!("/{joined}"))
    } else {
        Some(joined)
    }
}

pub fn write_paths_overlap(a: &str, b: &str) -> bool {
    a == b
        || (a == "/" && b.starts_with('/'))
        || (b == "/" && a.starts_with('/'))
        || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'))
}

fn normalize_paths(paths: &[String]) -> Result<Vec<String>, LockConflict> {
    let mut normalized = Vec::with_capacity(paths.len());
    for raw in paths {
        let Some(norm) = normalize_write_path(raw) else {
            return Err(LockConflict {
                conflicting_owner: "invalid".to_string(),
                conflicting_path: String::new(),
                requested_path: raw.clone(),
                conflicting_fence_token: 0,
            });
        };
        if !normalized.contains(&norm) {
            normalized.push(norm);
        }
    }
    Ok(normalized)
}

#[derive(Debug, Clone, Default)]
pub struct WriteDomainArbiter {
    leases: BTreeMap<String, LockLease>,
    next_fence: u64,
}

impl WriteDomainArbiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evict_expired(&mut self, now_ms: u64) -> usize {
        let before = self.leases.len();
        self.leases.retain(|_, lease| lease.expires_at_ms > now_ms);
        before.saturating_sub(self.leases.len())
    }

    pub fn acquire(
        &mut self,
        owner: &str,
        paths: &[String],
        now_ms: u64,
        ttl_ms: u64,
    ) -> Result<LockLease, LockConflict> {
        self.evict_expired(now_ms);
        let normalized_owner = owner.trim();
        if normalized_owner.is_empty() || paths.is_empty() {
            return Err(LockConflict {
                conflicting_owner: "invalid".to_string(),
                conflicting_path: String::new(),
                requested_path: paths.first().map_or_else(String::new, Clone::clone),
                conflicting_fence_token: 0,
            });
        }
        let normalized_paths = normalize_paths(paths)?;
        for (existing_owner, lease) in &self.leases {
            if existing_owner == normalized_owner {
                continue;
            }
            for req_path in &normalized_paths {
                for existing_path in &lease.paths {
                    if write_paths_overlap(req_path, existing_path) {
                        return Err(LockConflict {
                            conflicting_owner: lease.owner.clone(),
                            conflicting_path: existing_path.clone(),
                            requested_path: req_path.clone(),
                            conflicting_fence_token: lease.fence_token,
                        });
                    }
                }
            }
        }
        self.next_fence = self.next_fence.saturating_add(1).max(1);
        let expires_at_ms = now_ms.saturating_add(ttl_ms.max(1));
        let lease = LockLease {
            owner: normalized_owner.to_string(),
            paths: normalized_paths,
            fence_token: self.next_fence,
            acquired_at_ms: now_ms,
            expires_at_ms,
        };
        self.leases
            .insert(normalized_owner.to_string(), lease.clone());
        Ok(lease)
    }

    pub fn renew(
        &mut self,
        owner: &str,
        fence_token: u64,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Result<LockLease, String> {
        self.evict_expired(now_ms);
        let normalized_owner = owner.trim();
        if normalized_owner.is_empty() {
            return Err("owner must not be empty".to_string());
        }
        let Some(lease) = self.leases.get_mut(normalized_owner) else {
            return Err(format!("no active lease for owner '{normalized_owner}'"));
        };
        if lease.fence_token != fence_token {
            return Err(format!(
                "fence token mismatch for owner '{normalized_owner}': expected {}, got {fence_token}",
                lease.fence_token
            ));
        }
        lease.expires_at_ms = now_ms.saturating_add(ttl_ms.max(1));
        Ok(lease.clone())
    }

    pub fn release(&mut self, owner: &str, fence_token: Option<u64>) -> bool {
        let normalized_owner = owner.trim();
        if normalized_owner.is_empty() {
            return false;
        }
        let should_remove = match (self.leases.get(normalized_owner), fence_token) {
            (Some(_), None) => true,
            (Some(lease), Some(token)) => lease.fence_token == token,
            (None, _) => false,
        };
        if should_remove {
            self.leases.remove(normalized_owner);
        }
        should_remove
    }

    pub fn check(
        &mut self,
        worker: &str,
        paths: &[String],
        extra_locks: &[WriteDomainLock],
        now_ms: u64,
    ) -> Result<(), LockConflict> {
        self.evict_expired(now_ms);
        let normalized_worker = worker.trim();
        let normalized_paths = normalize_paths(paths)?;
        for lease in self.leases.values() {
            if !normalized_worker.is_empty() && lease.owner.trim() == normalized_worker {
                continue;
            }
            for req_path in &normalized_paths {
                for existing_path in &lease.paths {
                    if write_paths_overlap(req_path, existing_path) {
                        return Err(LockConflict {
                            conflicting_owner: lease.owner.clone(),
                            conflicting_path: existing_path.clone(),
                            requested_path: req_path.clone(),
                            conflicting_fence_token: lease.fence_token,
                        });
                    }
                }
            }
        }
        for lock in extra_locks {
            let lock_owner = lock.owner.trim();
            if !normalized_worker.is_empty() && lock_owner == normalized_worker {
                continue;
            }
            for req_path in &normalized_paths {
                for raw_lock_path in &lock.paths {
                    if let Some(lock_path) = normalize_write_path(raw_lock_path) {
                        if write_paths_overlap(req_path, &lock_path) {
                            return Err(LockConflict {
                                conflicting_owner: lock_owner.to_string(),
                                conflicting_path: lock_path,
                                requested_path: req_path.clone(),
                                conflicting_fence_token: 0,
                            });
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn active_locks(&mut self, now_ms: u64) -> Vec<LockLease> {
        self.evict_expired(now_ms);
        self.leases.values().cloned().collect()
    }
}
