# Contracts for service definitions.
let Name =
  std.contract.from_predicate (fun value =>
    std.is_string value
    && std.string.is_match "^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$" value
  )
in
let Port =
  std.contract.from_predicate (fun value =>
    std.is_number value && std.number.is_integer value && value >= 1 && value <= 65535
  )
in
let Replicas =
  std.contract.from_predicate (fun value =>
    std.is_number value && std.number.is_integer value && value >= 1
  )
in
let Unique =
  std.contract.from_predicate (fun values =>
    std.array.length values == std.array.length (std.array.fold_left (fun acc v => if std.array.elem v acc then acc else acc @ [v]) [] values)
  )
in
let Shape = {
  name | Name,
  port | Port,
  protocol | [| 'tcp, 'udp |],
  replicas | Replicas | default = 1,
  depends_on | Array Name | Unique | optional,
}
in
let NotSelfDependent =
  std.contract.from_predicate (fun service =>
    !(std.record.has_field "depends_on" service)
    || !(std.array.elem service.name service.depends_on)
  )
in
{
  Service = std.contract.Sequence [Shape, NotSelfDependent],
}
