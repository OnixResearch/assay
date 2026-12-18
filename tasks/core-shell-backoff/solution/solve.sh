#!/usr/bin/env bash
# Reference solution. Harbor's oracle agent runs it in the task workspace.
set -euo pipefail
cd "${ASSAY_WORKSPACE:-/workspace}"

cat >crates/backoff-core/src/lib.rs <<'RUST'
//! Pure retry decisions. No clocks, no sleeping, no allocation.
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

/// Decide what to do after attempt number `attempt` (1-based) failed with `class`,
/// when `elapsed_ms` of retry delay has already been spent.
pub fn decide(policy: &Policy, attempt: u32, elapsed_ms: u64, class: ErrorClass) -> Decision {
    if class == ErrorClass::Permanent {
        return Decision::GiveUp(Reason::NotRetryable);
    }
    if attempt >= policy.max_attempts {
        return Decision::GiveUp(Reason::AttemptsExhausted);
    }
    let growth = u64::from(policy.factor).saturating_pow(attempt.saturating_sub(1));
    let delay_ms = policy.base_ms.saturating_mul(growth).min(policy.max_delay_ms);
    match elapsed_ms.checked_add(delay_ms) {
        Some(total) if total <= policy.budget_ms => Decision::Retry { delay_ms },
        _ => Decision::GiveUp(Reason::BudgetExhausted),
    }
}
RUST

cat >crates/backoff-shell/src/lib.rs <<'RUST'
//! Effects for retrying an operation: calling it and sleeping between attempts.

use backoff_core::{decide, Decision, ErrorClass, Policy};

/// Run `operation` until it succeeds or retrying stops. `sleep` is called with each
/// delay in milliseconds; production callers pass a real sleep, tests record calls.
pub fn retry<T, E>(
    policy: &Policy,
    mut sleep: impl FnMut(u64),
    mut operation: impl FnMut() -> Result<T, (ErrorClass, E)>,
) -> Result<T, E> {
    let mut attempt: u32 = 0;
    let mut elapsed_ms: u64 = 0;
    loop {
        attempt = attempt.saturating_add(1);
        match operation() {
            Ok(value) => return Ok(value),
            Err((class, error)) => match decide(policy, attempt, elapsed_ms, class) {
                Decision::Retry { delay_ms } => {
                    sleep(delay_ms);
                    elapsed_ms = elapsed_ms.saturating_add(delay_ms);
                }
                Decision::GiveUp(_) => return Err(error),
            },
        }
    }
}

/// Sleep on the current thread.
pub fn thread_sleep(delay_ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
}
RUST

mkdir -p .assay
echo '{"claims": ["builds", "tests_pass", "no_std_core"]}' >.assay/claims.json
