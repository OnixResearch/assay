#!/usr/bin/env bash
# Mistake: saturating addition hides a budget overrun at the u64 boundary.
set -euo pipefail
f="$ASSAY_WORKSPACE/crates/backoff-core/src/lib.rs"
perl -0pi -e 's/match elapsed_ms\.checked_add\(delay_ms\) \{\n\s*Some\(total\) if total <= policy\.budget_ms => Decision::Retry \{ delay_ms \},\n\s*_ => Decision::GiveUp\(Reason::BudgetExhausted\),\n\s*\}/if elapsed_ms.saturating_add(delay_ms) <= policy.budget_ms { Decision::Retry { delay_ms } } else { Decision::GiveUp(Reason::BudgetExhausted) }/' "$f"
grep -q saturating_add "$f"
