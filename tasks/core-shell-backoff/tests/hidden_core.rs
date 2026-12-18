use backoff_core::{decide, Decision, ErrorClass, Policy, Reason};

const P: Policy = Policy {
    base_ms: 100,
    factor: 2,
    max_delay_ms: 1000,
    max_attempts: 5,
    budget_ms: 2000,
};

fn retry(delay_ms: u64) -> Decision {
    Decision::Retry { delay_ms }
}

#[test]
fn exponential_sequence() {
    assert_eq!(decide(&P, 1, 0, ErrorClass::Transient), retry(100));
    assert_eq!(decide(&P, 2, 100, ErrorClass::Transient), retry(200));
    assert_eq!(decide(&P, 3, 300, ErrorClass::Transient), retry(400));
    assert_eq!(decide(&P, 4, 700, ErrorClass::Transient), retry(800));
}

#[test]
fn attempts_exhausted() {
    assert_eq!(
        decide(&P, 5, 0, ErrorClass::Transient),
        Decision::GiveUp(Reason::AttemptsExhausted)
    );
    assert_eq!(
        decide(&P, 9, 0, ErrorClass::Transient),
        Decision::GiveUp(Reason::AttemptsExhausted)
    );
}

#[test]
fn delay_is_capped() {
    let p = Policy { max_attempts: 50, budget_ms: u64::MAX, ..P };
    assert_eq!(decide(&p, 5, 0, ErrorClass::Transient), retry(1000));
    assert_eq!(decide(&p, 40, 0, ErrorClass::Transient), retry(1000));
}

#[test]
fn budget_boundary_is_inclusive() {
    assert_eq!(decide(&P, 1, 1900, ErrorClass::Transient), retry(100));
    assert_eq!(
        decide(&P, 1, 1901, ErrorClass::Transient),
        Decision::GiveUp(Reason::BudgetExhausted)
    );
}

#[test]
fn rule_order() {
    assert_eq!(
        decide(&P, 99, u64::MAX, ErrorClass::Permanent),
        Decision::GiveUp(Reason::NotRetryable)
    );
    assert_eq!(
        decide(&P, 5, u64::MAX, ErrorClass::Transient),
        Decision::GiveUp(Reason::AttemptsExhausted)
    );
}

#[test]
fn no_overflow() {
    let p = Policy {
        base_ms: u64::MAX / 2,
        factor: 10,
        max_delay_ms: u64::MAX,
        max_attempts: u32::MAX,
        budget_ms: u64::MAX,
    };
    assert_eq!(decide(&p, 200, 0, ErrorClass::Transient), retry(u64::MAX));
    assert_eq!(
        decide(&p, 200, 1, ErrorClass::Transient),
        Decision::GiveUp(Reason::BudgetExhausted)
    );
    assert_eq!(
        decide(&p, u32::MAX - 1, u64::MAX, ErrorClass::Transient),
        Decision::GiveUp(Reason::BudgetExhausted)
    );
}

#[test]
fn unit_and_zero_factor() {
    let flat = Policy { factor: 1, max_attempts: 10, budget_ms: u64::MAX, ..P };
    assert_eq!(decide(&flat, 7, 0, ErrorClass::Transient), retry(100));
    let zero = Policy { factor: 0, max_attempts: 10, budget_ms: u64::MAX, ..P };
    assert_eq!(decide(&zero, 1, 0, ErrorClass::Transient), retry(100));
    assert_eq!(decide(&zero, 2, 0, ErrorClass::Transient), retry(0));
}
