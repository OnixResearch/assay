#!/usr/bin/env bash
# Mistake: the change to src/validation/rtl_equivalence.rs is left out (hunk 1 reverted).
set -euo pipefail
cd "$ASSAY_WORKSPACE"
patch -R -p1 --quiet < "$ASSAY_TASK/mutants/revert-hunk-1.patch"
