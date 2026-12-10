use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    Closed { consecutive_failures: u32 },
    Open { opened_at: Instant },
    HalfOpen { probe_in_flight: bool },
}

#[derive(Debug)]
pub struct CircuitBreaker {
    failure_threshold: u32,
    cooldown: Duration,
    state: StdMutex<CircuitState>,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u32, cooldown: Duration) -> Self {
        Self {
            failure_threshold: failure_threshold.max(1),
            cooldown,
            state: StdMutex::new(CircuitState::Closed {
                consecutive_failures: 0,
            }),
        }
    }

    pub fn allow_call(&self, now: Instant) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        match *guard {
            CircuitState::Closed { .. } => true,
            CircuitState::Open { opened_at } => {
                if now.saturating_duration_since(opened_at) >= self.cooldown {
                    *guard = CircuitState::HalfOpen {
                        probe_in_flight: true,
                    };
                    true
                } else {
                    false
                }
            }
            CircuitState::HalfOpen { probe_in_flight } => {
                if !probe_in_flight {
                    *guard = CircuitState::HalfOpen {
                        probe_in_flight: true,
                    };
                    true
                } else {
                    false
                }
            }
        }
    }

    pub fn record_success(&self) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = CircuitState::Closed {
                consecutive_failures: 0,
            };
        }
    }

    pub fn record_failure(&self, now: Instant) {
        if let Ok(mut guard) = self.state.lock() {
            match *guard {
                CircuitState::Closed {
                    consecutive_failures,
                } => {
                    let next = consecutive_failures.saturating_add(1);
                    if next >= self.failure_threshold {
                        *guard = CircuitState::Open { opened_at: now };
                    } else {
                        *guard = CircuitState::Closed {
                            consecutive_failures: next,
                        };
                    }
                }
                CircuitState::HalfOpen { .. } | CircuitState::Open { .. } => {
                    *guard = CircuitState::Open { opened_at: now };
                }
            }
        }
    }

    pub fn state(&self) -> CircuitState {
        self.state.lock().map(|g| *g).unwrap_or(CircuitState::Open {
            opened_at: Instant::now(),
        })
    }
}
