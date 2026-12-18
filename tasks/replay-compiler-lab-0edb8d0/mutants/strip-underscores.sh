#!/usr/bin/env bash
# Mistake: strip every underscore and parse, so a bound may start with "_" or hold
# "__", which the change does not accept.
set -euo pipefail
cd "$ASSAY_WORKSPACE"
patch -p1 --quiet < "$ASSAY_TASK/mutants/strip-underscores.patch"
