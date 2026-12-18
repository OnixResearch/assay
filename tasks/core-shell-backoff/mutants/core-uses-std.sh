#!/usr/bin/env bash
# Mistake: the core reaches for std, which the task forbids.
set -euo pipefail
f="$ASSAY_WORKSPACE/crates/backoff-core/src/lib.rs"
perl -0pi -e 's/#!\[no_std\]\n/#![no_std]\nextern crate std;\n/' "$f"
grep -q 'extern crate std' "$f"
