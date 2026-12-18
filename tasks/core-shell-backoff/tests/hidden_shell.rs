use backoff_core::{ErrorClass, Policy};
use backoff_shell::retry;

const P: Policy = Policy {
    base_ms: 100,
    factor: 2,
    max_delay_ms: 1000,
    max_attempts: 5,
    budget_ms: 2000,
};

fn run(policy: &Policy, outcomes: &[Result<u32, ErrorClass>]) -> (Result<u32, usize>, Vec<u64>, usize) {
    let mut sleeps = Vec::new();
    let mut calls = 0usize;
    let result = retry(policy, |d| sleeps.push(d), || {
        let outcome = outcomes[calls.min(outcomes.len() - 1)];
        calls += 1;
        outcome.map_err(|class| (class, calls))
    });
    (result, sleeps, calls)
}

#[test]
fn succeeds_after_transient_failures() {
    let t = Err(ErrorClass::Transient);
    let (result, sleeps, calls) = run(&P, &[t, t, t, Ok(7)]);
    assert_eq!(result, Ok(7));
    assert_eq!(sleeps, vec![100, 200, 400]);
    assert_eq!(calls, 4);
}

#[test]
fn permanent_stops_immediately() {
    let (result, sleeps, calls) = run(&P, &[Err(ErrorClass::Permanent)]);
    assert_eq!(result, Err(1));
    assert!(sleeps.is_empty());
    assert_eq!(calls, 1);
}

#[test]
fn gives_up_after_max_attempts_with_last_error() {
    let (result, sleeps, calls) = run(&P, &[Err(ErrorClass::Transient)]);
    assert_eq!(sleeps, vec![100, 200, 400, 800]);
    assert_eq!(calls, 5);
    assert_eq!(result, Err(5));
}

#[test]
fn budget_counts_slept_delays() {
    let p = Policy { budget_ms: 650, ..P };
    let (result, sleeps, calls) = run(&p, &[Err(ErrorClass::Transient)]);
    assert_eq!(sleeps, vec![100, 200]);
    assert_eq!(calls, 3);
    assert_eq!(result, Err(3));
}
