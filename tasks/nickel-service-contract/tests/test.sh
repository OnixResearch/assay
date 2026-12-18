#!/usr/bin/env bash
# Verifier for nickel-service-contract. Gate: contract_checks.
set -u
TESTS=${ASSAY_TESTS:-/tests}
source "${ASSAY_HARNESS:-$TESTS}/assay-claims.sh"
contract="$ASSAY_WORKSPACE/contracts.ncl"
work=$(mktemp -d)
checks=1

export_fixture() { # fixture, output
  printf '(import "%s") | (import "%s").Service\n' "$1" "$contract" >"$work/check.ncl"
  timeout 30 nickel export --format json "$work/check.ncl" >"$2" 2>/dev/null
}

[ -f "$contract" ] || checks=0
for fixture in "$TESTS"/good/*.ncl; do
  if ! export_fixture "$fixture" "$work/out.json"; then
    echo "rejected good fixture $(basename "$fixture")"
    checks=0
    continue
  fi
  # replicas defaults to 1 when the fixture omits it, and is otherwise unchanged.
  expected=$(grep -oE 'replicas = [0-9]+' "$fixture" | grep -oE '[0-9]+$' || echo 1)
  if [ "$(jq -r '.replicas' "$work/out.json")" != "$expected" ]; then
    echo "wrong replicas for $(basename "$fixture")"
    checks=0
  fi
done
for fixture in "$TESTS"/bad/*.ncl; do
  if export_fixture "$fixture" "$work/out.json"; then
    echo "accepted bad fixture $(basename "$fixture")"
    checks=0
  fi
done
rm -rf "$work"
assay_finish contract_checks=$checks
