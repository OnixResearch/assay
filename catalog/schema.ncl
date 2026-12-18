# Contracts for the assay catalog. `assay` re-validates the exported JSON.
let Id =
  std.contract.from_predicate (fun value =>
    std.is_string value && std.string.is_match "^[a-z0-9]+(-[a-z0-9]+)*$" value
  )
in
let Word =
  std.contract.from_predicate (fun value =>
    std.is_string value && std.string.is_match "^[a-z_]{1,64}$" value
  )
in
let Positive =
  std.contract.from_predicate (fun value =>
    std.is_number value && std.number.is_integer value && value >= 1
  )
in
{
  Driver = [| 'agent, 'scripted |],

  ExternalSource = {
    # Environment variable naming a checkout of the source repository.
    root_env | String,
    task_path | String,
    environment_nix | String,
    environment_attr | String,
    # Local admission with the source's own tools: argv lists with {dir} and {reward}.
    selftest | {
      setup | Array String,
      solve | Array String,
      check | Array String,
      model_url_env | String,
      model_env | { _ : String } | default = {},
      mutant_reviewers | Array String,
      variant_reviewers | Array String | default = [],
      # Command serving the source's own correct reviewer; prints its URL first.
      oracle_server | Array String | default = [],
    } | optional,
  },

  Task = {
    id | Id,
    family | Id,
    # 'agent: a free-form agent solves it. 'scripted: its own solution drives and the
    # model under test sits inside the software it exercises.
    driver | Driver | default = 'agent,
    # Objective gates. Each must also be a claim in the vocabulary to be claimable.
    gates | Array Word | default = [],
    source | ExternalSource | optional,
    # Programs local admission needs on the host; selftest skips the task without them.
    requires | Array String | default = [],
    agent_timeout_sec | Positive,
    verifier_timeout_sec | Positive,
  },

  HarborAgent = std.contract.any_of [
    { kind | [| 'builtin |], name | String },
    { kind | [| 'import_path |], import_path | String },
  ],

  Scaffold = {
    id | Id,
    harbor | HarborAgent,
    # Model route kinds this scaffold can drive.
    accepts | Array Word,
    # Agent option that receives the route's model name; absent means Harbor's model_name.
    model_kwarg | String | optional,
    # Further agent options. `${NAME}` is filled from the environment by `assay compile`.
    kwargs | { _ : String } | default = {},
    # Nix file (pkgs -> list of packages) the scaffold needs inside the sandbox.
    nix | String | optional,
    drives | Array Driver | default = ['agent],
    # [solution.env] values. {model} {endpoint} {api} {revision} come from the route;
    # ${NAME} is left for Harbor to fill from the host at run time.
    solution_env | { _ : String } | default = {},
    # A JSON file each trial must leave, with expected JSON literals at dotted paths.
    evidence | { file | String, expect | { _ : String } } | optional,
    # Options filled from the route; one naming a field the route lacks is left out.
    route_kwargs | { _ : String } | default = {},
    # Model name spelling per route kind, e.g. "openai/{model}".
    model_format | { _ : String } | default = {},
  },

  ModelRoute = {
    id | Id,
    kind | Word,
    model_name | String,
    endpoint | String | optional,
    api | String | optional,
    revision | String | optional,
  },

  Recipe = {
    id | Id,
    tasks | Array Id,
    scaffolds | Array Id,
    routes | Array Id,
    trials | Positive,
    concurrency | Positive,
  },

  Catalog = {
    schema | [| '"assay.catalog.v1" |],
    claim_vocabulary | Array Word,
    tasks | Array Task,
    scaffolds | Array Scaffold,
    routes | Array ModelRoute,
    recipes | Array Recipe,
  },
}
