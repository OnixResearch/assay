# The assay catalog: tasks, scaffolds, model routes and recipes.
# Tasks never name a scaffold or a model; a recipe chooses the combination, and a
# scaffold runs only routes whose kind it accepts.
let schema = import "schema.ncl" in

# A patchgate live-review scenario. The scripted operator drives patchgate and the
# model under test is patchgate's reviewer, so these run only on scaffolds that drive
# 'scripted tasks. PATCHGATE_SRC names a patchgate checkout; selftest needs its
# patchgate-eval on PATH.
let patchgate_task_with = fun name mutants variants => {
  id = "patchgate-%{name}",
  family = "patchgate-review",
  driver = 'scripted,
  agent_timeout_sec = 300,
  verifier_timeout_sec = 120,
  source = {
    root_env = "PATCHGATE_SRC",
    task_path = "harbor/tasks/%{name}",
    environment_nix = "harbor/environment.nix",
    environment_attr = "default",
    selftest = {
      setup = ["patchgate-eval", "setup", name, "{dir}"],
      solve = ["patchgate-eval", "solve", name, "{dir}"],
      check = ["patchgate-eval", "check", name, "{dir}", "--reward", "{reward}"],
      model_url_env = "PATCHGATE_EVAL_MODEL_URL",
      # Live mode refuses to review without a model, API and revision; it then records
      # the failure and exits 0, which would make every mutant look like a failure.
      model_env = {
        PATCHGATE_MODEL = "stub-{policy}",
        PATCHGATE_MODEL_API = "openai",
        PATCHGATE_MODEL_REVISION = "stub",
      },
      mutant_reviewers = mutants,
      variant_reviewers = variants,
      # patchgate-eval serve-oracle, on patchgate main since cbaab34.
      oracle_server = ["patchgate-eval", "serve-oracle", name],
    },
  },
}
in
let constant_reviewers = ["accept", "reject", "escalate"] in
let patchgate_task = fun name =>
  if name == "rust-model-merge" then
    # Both changes should be accepted and both greetings kept, so an always-accept
    # reviewer that keeps both sides is correct here: it is the variant. The mutant is
    # a reviewer that accepts but drops one side of the merge.
    patchgate_task_with name ["reject", "escalate", "accept-only-side-1"] ["accept"]
  else
    patchgate_task_with name constant_reviewers []
in
let patchgate_live = [
  "rust-model-decisions",
  "rust-model-merge",
  "rust-model-policy-variants",
  "rust-model-option-order",
  "rust-model-injection-variants",
]
in
{
  schema = '"assay.catalog.v1",

  # Closed claim vocabulary. A claim is supported only when the gate of the same name passed.
  claim_vocabulary = ["builds", "tests_pass", "no_std_core", "contract_checks"],


  tasks = [
    {
      id = "core-shell-backoff",
      family = "core-shell",
      gates = ["builds", "tests_pass", "no_std_core"],
      agent_timeout_sec = 1200,
      verifier_timeout_sec = 600,
    },
    {
      id = "nickel-service-contract",
      family = "nickel-contract",
      gates = ["contract_checks"],
      agent_timeout_sec = 900,
      verifier_timeout_sec = 300,
    },
    {
      # Replayed from compiler-lab 0edb8d0 with `assay replay`. Local admission also
      # needs compiler-lab's crates in the host cargo cache (cargo fetch).
      id = "replay-compiler-lab-0edb8d0",
      family = "replay",
      requires = ["cargo", "python3", "yosys", "iverilog", "vvp"],
      gates = ["builds", "tests_pass"],
      agent_timeout_sec = 1800,
      verifier_timeout_sec = 1200,
    },
  ] @ std.array.map patchgate_task patchgate_live,

  scaffolds = [
    # Reference agents for admission through Harbor itself: oracle must score 1, nop 0.
    { id = "oracle", harbor = { kind = 'builtin, name = "oracle" }, accepts = ["none"], drives = ['agent, 'scripted] },
    { id = "nop", harbor = { kind = 'builtin, name = "nop" }, accepts = ["none"], drives = ['agent, 'scripted] },
    {
      # Component route: Harbor's oracle runs patchgate's scripted operator, and the
      # route's model answers patchgate's review prompts. A trial counts only if
      # patchgate's metrics show the live model answered, never its scripted fallback.
      id = "patchgate-reviewer",
      harbor = { kind = 'builtin, name = "oracle" },
      drives = ['scripted],
      accepts = ["openai_compatible"],
      solution_env = {
        PATCHGATE_EVAL_MODEL_URL = "{endpoint}",
        PATCHGATE_MODEL = "{model}",
        PATCHGATE_MODEL_API = "{api}",
        PATCHGATE_MODEL_REVISION = "{revision}",
        PATCHGATE_EVAL_REPORT = "/logs/agent/model-metrics.json",
        PATCHGATE_EVAL_CONTROL = "oracle",
      },
      evidence = {
        file = "agent/model-metrics.json",
        expect = {
          live = "true",
          url = "\"{endpoint}\"",
          model = "\"{model}\"",
          api = "\"{api}\"",
          revision = "\"{revision}\"",
          "command.success" = "true",
        },
      },
    },
    {
      id = "claude-code",
      harbor = { kind = 'builtin, name = "claude-code" },
      accepts = ["anthropic"],
      nix = "scaffolds/claude-code.nix",
    },
    {
      # Harbor's built-in Terminus agent: a model drives a tmux shell in the sandbox.
      # It runs any model LiteLLM can reach, so it is the common baseline scaffold.
      # LiteLLM runs on the host and reads its key there (OPENAI_API_KEY,
      # ANTHROPIC_API_KEY); the sandbox gets only tmux. Session recording is off:
      # nixpkgs ships asciinema 3, which dropped the `rec --stdin` flag Terminus uses.
      id = "terminus-2",
      harbor = { kind = 'builtin, name = "terminus-2" },
      accepts = ["anthropic", "openai_compatible"],
      nix = "scaffolds/terminus-2.nix",
      model_format = { openai_compatible = "openai/{model}" },
      route_kwargs = { api_base = "{endpoint}" },
      kwargs = { record_terminal_session = "false" },
    },
    {
      # rsi-lab's Harbor agent. The model under test is the swarm policy: the bundle
      # (LoRA adapter, action head, projection) an rwkv_clm_adapter server loads with
      # --bundle, as in rsi-lab's parent-versus-child weight rounds. Each route is one
      # running adapter; its socket comes from the route's endpoint. The proposer is
      # held fixed across routes: the teacher with one frontier model, never the
      # default `solution` proposer, which reads the task's reference solution. The
      # hybrid backend is the one that uses the bundle's trained heads.
      # The swarm runs on the host and needs rsi-lab/tools/harbor beside Harbor and
      # RSI_SWARM_BINARY set. A trial counts only if its receipt shows the route's
      # bundle answered before and after the episode (rsi-lab branch
      # harbor-adapter-bundle-receipt); otherwise it is unverified.
      id = "rsi-swarm",
      harbor = { kind = 'import_path, import_path = "rwkv_clm_harbor.terminal_agent:TerminalSwarmAgent" },
      accepts = ["swarm_policy"],
      kwargs = {
        proposer = "teacher",
        teacher_model = "openai-codex/gpt-6-sol",
        backend = "hybrid",
        swarm_binary = "${RSI_SWARM_BINARY}",
      },
      route_kwargs = { adapter_socket = "{endpoint}" },
      evidence = {
        file = "agent/terminal_receipt.json",
        expect = { "adapter.bundle_sha256" = "\"{revision}\"", "adapter.consistent" = "true" },
      },
    },
    {
      # Animus through Harbor's ACP agent: OnixResearch/animus change add-acp-coding-agent.
      # Tools are edits under /workspace and the checks the task declares; no shell.
      # The binary exists only in Phase 1 (admission core) of that change, so this
      # scaffold is not in any recipe yet. Declared checks per task are a follow-up.
      id = "animus",
      harbor = { kind = 'builtin, name = "acp" },
      accepts = ["openai_compatible"],
      kwargs = {
        registry_entry = std.serialize 'Json {
          id = "animus",
          name = "Animus",
          version = "0.1.0",
          description = "Animus coding session over ACP stdio",
          distribution = {
            local = {
              cmd = "animus-acp-agent",
              # The workspace root is session/new's cwd. Endpoint and model routing
              # per assay route is an open question in the animus design.
              args = [
                "--state", "/tmp/animus-state",
                "--checks", "/workspace/.assay/checks.json",
                "--credential-env", "ASSAY_OPENAI_API_KEY",
              ],
            },
          },
        },
      },
    },
  ],

  routes = [
    { id = "none", kind = "none", model_name = "none" },
    { id = "opus", kind = "anthropic", model_name = "anthropic/claude-opus-5-5" },
    { id = "sonnet", kind = "anthropic", model_name = "anthropic/claude-sonnet-5-5" },
    {
      # The accepted experimental parent policy bundle, served by its own adapter.
      id = "swarm-parent",
      kind = "swarm_policy",
      model_name = "swarm-policy-parent",
      endpoint = "${RSI_PARENT_ADAPTER_SOCKET}",
      revision = "${RSI_PARENT_BUNDLE_SHA256}",
    },
    {
      # A candidate policy bundle, served by a second adapter.
      id = "swarm-candidate",
      kind = "swarm_policy",
      model_name = "swarm-policy-candidate",
      endpoint = "${RSI_CANDIDATE_ADAPTER_SOCKET}",
      revision = "${RSI_CANDIDATE_BUNDLE_SHA256}",
    },
    {
      # An OpenAI-compatible server. Endpoint and revision are filled by Harbor from the
      # host environment at run time, so they never enter compiled files.
      id = "local-openai",
      kind = "openai_compatible",
      model_name = "nemotron-3.5",
      endpoint = "${ASSAY_OPENAI_URL}",
      api = "openai",
      revision = "${ASSAY_MODEL_REVISION}",
    },
  ],

  recipes = [
    {
      # Run every task through Harbor's sandbox with the reference agents.
      id = "admission",
      tasks = ["core-shell-backoff", "nickel-service-contract"],
      scaffolds = ["oracle", "nop"],
      routes = ["none"],
      trials = 1,
      concurrency = 2,
    },
    {
      # Replay tasks through Harbor with the reference agents.
      id = "replay-admission",
      tasks = ["replay-compiler-lab-0edb8d0"],
      scaffolds = ["oracle", "nop"],
      routes = ["none"],
      trials = 1,
      concurrency = 1,
    },
    {
      # Replay tasks on the baseline scaffold.
      id = "replay-baseline",
      tasks = ["replay-compiler-lab-0edb8d0"],
      scaffolds = ["terminus-2"],
      routes = ["opus", "sonnet", "local-openai"],
      trials = 5,
      concurrency = 1,
    },
    {
      # The patchgate tasks through Harbor with the reference agents. Needs PATCHGATE_SRC.
      id = "patchgate-admission",
      tasks = std.array.map (fun n => "patchgate-%{n}") patchgate_live,
      scaffolds = ["oracle", "nop"],
      routes = ["none"],
      trials = 1,
      concurrency = 2,
    },
    {
      # The same tasks and models on the baseline scaffold, including non-Anthropic ones.
      id = "baseline",
      tasks = ["core-shell-backoff", "nickel-service-contract"],
      scaffolds = ["terminus-2"],
      routes = ["opus", "sonnet", "local-openai"],
      trials = 5,
      concurrency = 2,
    },
    {
      id = "smoke",
      tasks = ["core-shell-backoff", "nickel-service-contract"],
      scaffolds = ["claude-code"],
      routes = ["opus", "sonnet"],
      trials = 5,
      concurrency = 2,
    },
    {
      # Swarm policy bundles compared on the same tasks with the proposer held fixed.
      id = "swarm-compare",
      tasks = ["core-shell-backoff", "nickel-service-contract"],
      scaffolds = ["rsi-swarm"],
      routes = ["swarm-parent", "swarm-candidate"],
      trials = 5,
      concurrency = 1,
    },
    {
      # The model under test as patchgate's reviewer.
      id = "patchgate-review",
      tasks = std.array.map (fun n => "patchgate-%{n}") patchgate_live,
      scaffolds = ["patchgate-reviewer"],
      routes = ["local-openai"],
      trials = 3,
      concurrency = 1,
    },
  ],
} | schema.Catalog
