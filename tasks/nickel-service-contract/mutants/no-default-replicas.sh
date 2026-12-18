#!/usr/bin/env bash
# Mistake: replicas is optional with no default, so the export omits it.
set -euo pipefail
f="$ASSAY_WORKSPACE/contracts.ncl"
perl -pi -e 's/replicas \| Replicas \| default = 1,/replicas | Replicas | optional,/' "$f"
grep -q 'replicas | Replicas | optional' "$f"
