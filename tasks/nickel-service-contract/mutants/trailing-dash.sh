#!/usr/bin/env bash
# Mistake: the name pattern lets a name end with a dash.
set -euo pipefail
f="$ASSAY_WORKSPACE/contracts.ncl"
perl -pi -e 's/\^\[a-z0-9\]\(\[a-z0-9-\]\{0,61\}\[a-z0-9\]\)\?\$/^[a-z0-9][a-z0-9-]{0,62}\$/' "$f"
grep -q '{0,62}' "$f"
