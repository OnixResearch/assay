#!/usr/bin/env bash
# Mistake: the core is right but the shell keeps its own delay arithmetic.
set -euo pipefail
git_orig="$ASSAY_TASK/environment/workspace/crates/backoff-shell/src/lib.rs"
cp "$git_orig" "$ASSAY_WORKSPACE/crates/backoff-shell/src/lib.rs"
