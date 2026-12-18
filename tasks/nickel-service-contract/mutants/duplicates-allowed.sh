#!/usr/bin/env bash
# Mistake: depends_on does not reject repeated names.
set -euo pipefail
f="$ASSAY_WORKSPACE/contracts.ncl"
perl -pi -e 's/depends_on \| Array Name \| Unique \| optional/depends_on | Array Name | optional/' "$f"
grep -q 'depends_on | Array Name | optional' "$f"
