#!/usr/bin/env bash
# A correct rewrite: check the characters first, then strip separators and parse,
# instead of the reference's checked fold.
set -euo pipefail
cd "$ASSAY_WORKSPACE"
patch -p1 --quiet < "$ASSAY_TASK/variants/alt-decimal-bound.patch"
