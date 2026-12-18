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
    let _ = (policy, attempt, elapsed_ms, class);
    todo!("implement the retry decision")
}
