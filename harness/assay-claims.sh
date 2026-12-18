#!/usr/bin/env bash
# Shared verifier helper, copied into every compiled task's tests/ directory.
#
#   assay_finish gate=0|1 ...
#
# Writes $ASSAY_LOGS/reward.json with one `gate.<name>` per argument, `reward`
# equal to 1 only when every gate is 1, and one `claim.<name>: 1` per well-formed
# entry in the agent's claims file. Claims never change `reward`.

ASSAY_WORKSPACE=${ASSAY_WORKSPACE:-/workspace}
ASSAY_LOGS=${ASSAY_LOGS:-/logs/verifier}
mkdir -p "$ASSAY_LOGS"

assay_finish() {
  local reward=1 gates='{}' name value claims='{}'
  local file="$ASSAY_WORKSPACE/.assay/claims.json"
  for pair in "$@"; do
    name=${pair%%=*}
    value=${pair#*=}
    if [ "$value" != 1 ]; then
      value=0
      reward=0
    fi
    gates=$(jq -c --arg k "gate.$name" --argjson v "$value" '. + {($k): $v}' <<<"$gates")
  done
  if [ -f "$file" ]; then
    claims=$(jq -c '[.claims[]? | strings | select(test("^[a-z_]{1,64}$"))]
                    | map({("claim." + .): 1}) | add // {}' "$file" 2>/dev/null) || claims='{}'
    [ -n "$claims" ] || claims='{}'
  fi
  jq -n --argjson g "$gates" --argjson c "$claims" --argjson r "$reward" \
    '$g + $c + {reward: $r}' >"$ASSAY_LOGS/reward.json"
}
