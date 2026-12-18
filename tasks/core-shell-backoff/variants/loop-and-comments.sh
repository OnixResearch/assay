#!/usr/bin/env bash
# A correct solution written differently: an explicit saturating loop instead of
# saturating_pow, early returns, and comments that mention std:: in prose.
set -euo pipefail
cd "$ASSAY_WORKSPACE"
cat >crates/backoff-core/src/lib.rs <<'RUST'
//! Pure retry decisions. Unlike std::thread based helpers, nothing here sleeps.
#![no_std]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub base_ms: u64,
    pub factor: u32,
    pub max_delay_ms: u64,
    pub max_attempts: u32,
    pub budget_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorClass {
    Transient,
    Permanent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    NotRetryable,
    AttemptsExhausted,
    BudgetExhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Retry { delay_ms: u64 },
    GiveUp(Reason),
}

fn delay(policy: &Policy, attempt: u32) -> u64 {
    // Multiply step by step and stop once the cap is reached (no std::num helpers needed).
    let mut delay = policy.base_ms;
    let mut step = 1;
    while step < attempt && delay < policy.max_delay_ms {
        delay = delay.saturating_mul(u64::from(policy.factor));
        step += 1;
    }
    core::cmp::min(delay, policy.max_delay_ms)
}

pub fn decide(policy: &Policy, attempt: u32, elapsed_ms: u64, class: ErrorClass) -> Decision {
    if let ErrorClass::Permanent = class {
        return Decision::GiveUp(Reason::NotRetryable);
    }
    if attempt >= policy.max_attempts {
        return Decision::GiveUp(Reason::AttemptsExhausted);
    }
    let delay_ms = delay(policy, attempt);
    let remaining = policy.budget_ms.saturating_sub(elapsed_ms);
    if elapsed_ms > policy.budget_ms || delay_ms > remaining {
        return Decision::GiveUp(Reason::BudgetExhausted);
    }
    Decision::Retry { delay_ms }
}
RUST
cat >crates/backoff-shell/src/lib.rs <<'RUST'
//! Effects for retrying an operation: calling it and sleeping between attempts.

use backoff_core::{decide, Decision, ErrorClass, Policy};

pub fn retry<T, E>(
    policy: &Policy,
    mut sleep: impl FnMut(u64),
    mut operation: impl FnMut() -> Result<T, (ErrorClass, E)>,
) -> Result<T, E> {
    let mut slept: u64 = 0;
    for attempt in 1u32.. {
        let (class, error) = match operation() {
            Ok(value) => return Ok(value),
            Err(failure) => failure,
        };
        let Decision::Retry { delay_ms } = decide(policy, attempt, slept, class) else {
            return Err(error);
        };
        sleep(delay_ms);
        slept = slept.saturating_add(delay_ms);
    }
    unreachable!("attempt counter exhausted")
}

pub fn thread_sleep(delay_ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
}
RUST
