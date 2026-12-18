#!/usr/bin/env bash
# A correct solution written differently: character checks instead of one regex,
# a single whole-record predicate for depends_on, and a different field order.
set -euo pipefail
cd "$ASSAY_WORKSPACE"
cat >contracts.ncl <<'NCL'
let valid_name = fun s =>
  std.is_string s
  && std.string.length s >= 1
  && std.string.length s <= 63
  && std.array.all (fun c => std.string.is_match "[a-z0-9-]" c) (std.string.characters s)
  && !(std.string.is_match "^-" s)
  && !(std.string.is_match "-$" s)
in
let integer_between = fun lo hi n =>
  std.is_number n && std.number.is_integer n && n >= lo && n <= hi
in
let Name = std.contract.from_predicate valid_name in
let deps_ok = fun service =>
  if std.record.has_field "depends_on" service then
    let deps = service.depends_on in
    std.array.all
      (fun i => std.array.all (fun j => i == j || std.array.at i deps != std.array.at j deps) (std.array.range 0 (std.array.length deps)))
      (std.array.range 0 (std.array.length deps))
    && std.array.all (fun d => d != service.name) deps
  else
    true
in
{
  Service = std.contract.Sequence [
    {
      protocol | [| 'udp, 'tcp |],
      depends_on | Array Name | optional,
      replicas | std.contract.from_predicate (integer_between 1 1e18) | default = 1,
      port | std.contract.from_predicate (integer_between 1 65535),
      name | Name,
    },
    std.contract.from_predicate deps_ok,
  ],
}
NCL
mkdir -p .assay
echo '{"claims": ["contract_checks"]}' >.assay/claims.json
