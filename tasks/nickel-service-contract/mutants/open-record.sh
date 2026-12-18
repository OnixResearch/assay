#!/usr/bin/env bash
# Mistake: the record contract allows unknown fields.
set -euo pipefail
f="$ASSAY_WORKSPACE/contracts.ncl"
perl -0pi -e 's/depends_on \| Array Name \| Unique \| optional,\n/depends_on | Array Name | Unique | optional,\n  ..\n/' "$f"
grep -q '^  \.\.$' "$f"
