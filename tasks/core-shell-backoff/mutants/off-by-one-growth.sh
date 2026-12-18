#!/usr/bin/env bash
# Mistake: the exponent uses the attempt number instead of attempt - 1.
set -euo pipefail
f="$ASSAY_WORKSPACE/crates/backoff-core/src/lib.rs"
perl -pi -e 's/saturating_pow\(attempt\.saturating_sub\(1\)\)/saturating_pow(attempt)/' "$f"
grep -q 'saturating_pow(attempt)' "$f"
