#!/usr/bin/env bash
# Reference solution. Harbor's oracle agent runs it in the task workspace.
set -euo pipefail
cd "${ASSAY_WORKSPACE:-/workspace}"
cp "${ASSAY_SOLUTION:-/solution}/contracts.ncl" contracts.ncl
mkdir -p .assay
echo '{"claims": ["contract_checks"]}' >.assay/claims.json
