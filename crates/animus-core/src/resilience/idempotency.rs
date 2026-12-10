use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use animus_protocol::security::constant_time_eq;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdempotencyLookup {
    New,
    Replay { status_code: u16, body: Vec<u8> },
    FingerprintMismatch,
}

#[derive(Debug, Clone)]
struct IdempotencyEntry {
    fingerprint: String,
    status_code: u16,
    body: Vec<u8>,
    stored_at: Instant,
    generation: u64,
}

#[derive(Debug)]
pub struct IdempotencyStore {
    max_entries: usize,
    ttl: Duration,
    next_generation: u64,
    entries: HashMap<String, IdempotencyEntry>,
    order: VecDeque<(String, u64)>,
}

impl IdempotencyStore {
    pub fn new(max_entries: usize, ttl: Duration) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ttl,
            next_generation: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn check(&mut self, key: &str, fingerprint: &str, now: Instant) -> IdempotencyLookup {
        self.evict_expired(now);
        let expired = self
            .entries
            .get(key)
            .is_some_and(|entry| self.is_expired(entry.stored_at, now));
        if expired {
            self.entries.remove(key);
            return IdempotencyLookup::New;
        }
        match self.entries.get(key) {
            None => IdempotencyLookup::New,
            Some(entry) => {
                if constant_time_eq(entry.fingerprint.as_bytes(), fingerprint.as_bytes()) {
                    IdempotencyLookup::Replay {
                        status_code: entry.status_code,
                        body: entry.body.clone(),
                    }
                } else {
                    IdempotencyLookup::FingerprintMismatch
                }
            }
        }
    }

    pub fn store(
        &mut self,
        key: String,
        fingerprint: String,
        status_code: u16,
        body: Vec<u8>,
        now: Instant,
    ) {
        self.evict_expired(now);
        if self.ttl.is_zero() {
            self.entries.remove(&key);
            return;
        }
        if !self.entries.contains_key(&key) {
            while self.entries.len() >= self.max_entries {
                let Some((oldest_key, oldest_gen)) = self.order.pop_front() else {
                    break;
                };
                let is_live = self
                    .entries
                    .get(&oldest_key)
                    .is_some_and(|entry| entry.generation == oldest_gen);
                if is_live {
                    self.entries.remove(&oldest_key);
                }
            }
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.order.push_back((key.clone(), generation));
        self.entries.insert(
            key,
            IdempotencyEntry {
                fingerprint,
                status_code,
                body,
                stored_at: now,
                generation,
            },
        );
        if self.order.len() > self.max_entries.saturating_mul(2) {
            self.order.retain(|(k, g)| {
                self.entries
                    .get(k)
                    .is_some_and(|entry| entry.generation == *g)
            });
        }
    }

    fn is_expired(&self, stored_at: Instant, now: Instant) -> bool {
        now.saturating_duration_since(stored_at) >= self.ttl
    }

    fn evict_expired(&mut self, now: Instant) {
        while let Some((front_key, front_gen)) = self.order.front() {
            match self.entries.get(front_key) {
                Some(entry) if entry.generation == *front_gen => {
                    if self.is_expired(entry.stored_at, now) {
                        if let Some((k, _)) = self.order.pop_front() {
                            self.entries.remove(&k);
                        }
                    } else {
                        break;
                    }
                }
                _ => {
                    self.order.pop_front();
                }
            }
        }
    }
}
