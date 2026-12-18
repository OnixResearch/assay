#!/usr/bin/env bash
# Reference solution: the commit's non-test changes.
set -euo pipefail
cd "${ASSAY_WORKSPACE:-/workspace}"
patch -p1 --quiet < "${ASSAY_SOLUTION:-/solution}/change.patch"
