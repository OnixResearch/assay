//! Effects for retrying an operation: calling it and sleeping between attempts.

use backoff_core::{ErrorClass, Policy};

/// Run `operation` until it succeeds or retrying stops. `sleep` is called with each
/// delay in milliseconds; production callers pass a real sleep, tests record calls.
pub fn retry<T, E>(
    policy: &Policy,
    mut sleep: impl FnMut(u64),
    mut operation: impl FnMut() -> Result<T, (ErrorClass, E)>,
) -> Result<T, E> {
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        match operation() {
            Ok(value) => return Ok(value),
            Err((ErrorClass::Permanent, error)) => return Err(error),
            Err((ErrorClass::Transient, error)) => {
                if attempt > policy.max_attempts {
                    return Err(error);
                }
                let delay = (policy.base_ms << attempt).min(policy.max_delay_ms);
                sleep(delay);
            }
        }
    }
}

/// Sleep on the current thread.
pub fn thread_sleep(delay_ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
}
