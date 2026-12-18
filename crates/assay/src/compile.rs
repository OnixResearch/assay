//! Compile a recipe into Harbor inputs: one task directory per task and one job
//! config per scaffold and route. Nothing here runs a model.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use assay_core::catalog::{
    fill_route, Catalog, ExternalSource, FillError, HarborAgent, ModelRoute, Scaffold, Task,
};
use assay_core::plan::Plan;
use serde::Serialize;
use serde_json::{json, Value};

pub const BUBBLEWRAP: &str = "harbor_bubblewrap.environment:BubblewrapEnvironment";
pub const CLAIMS_PATH: &str = "/workspace/.assay/claims.json";
const TASK_SCHEMA: &str = "1.4";
const TASK_SOURCE_DIRS: [&str; 3] = ["environment", "tests", "solution"];
/// Harbor selects a separate verifier only when tests/ has a Dockerfile. assay
/// targets the bubblewrap backend, which builds tests/default.nix and reads only
/// WORKDIR from this file. The Docker backend is not supported.
const VERIFIER_DOCKERFILE_STUB: &str =
    "# assay tasks run on the harbor-bubblewrap backend, which builds\n\
# tests/default.nix and reads only WORKDIR here. Harbor needs this file to select\n\
# a separate verifier. The Docker backend is not supported.\n\
FROM scratch\n\
WORKDIR /workspace\n";
/// Shared verifier helper copied into every compiled task's tests/.
pub const HARNESS_FILES: [&str; 1] = ["assay-claims.sh"];

#[derive(Serialize)]
struct TaskToml<'a> {
    schema_version: &'a str,
    /// The agent's workspace is handed to the separate verifier as an artifact.
    artifacts: [&'static str; 1],
    task: Package,
    metadata: Metadata<'a>,
    environment: Environment,
    agent: Phase,
    verifier: Verifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    solution: Option<Solution>,
}

#[derive(Serialize)]
struct Solution {
    env: BTreeMap<String, String>,
}

/// Tables appended to an external task's own task.toml.
#[derive(Serialize)]
struct ExternalAppend {
    task: Package,
    #[serde(skip_serializing_if = "Option::is_none")]
    solution: Option<Solution>,
}

#[derive(Serialize)]
struct Package {
    name: String,
    description: String,
}

#[derive(Serialize)]
struct Metadata<'a> {
    assay_family: &'a str,
    assay_gates: &'a [String],
    assay_claims_path: &'a str,
}

#[derive(Serialize)]
struct Environment {
    workdir: &'static str,
    cpus: u32,
    memory_mb: u32,
    storage_mb: u32,
}

#[derive(Serialize)]
struct Phase {
    timeout_sec: f64,
}

#[derive(Serialize)]
struct Verifier {
    timeout_sec: f64,
    /// The verifier runs in its own sandbox, built from tests/default.nix.
    environment_mode: &'static str,
    network_mode: &'static str,
    environment: VerifierEnvironment,
}

#[derive(Serialize)]
struct VerifierEnvironment {
    network_mode: &'static str,
}

fn solution(env: &BTreeMap<String, String>) -> Option<Solution> {
    (!env.is_empty()).then(|| Solution { env: env.clone() })
}

fn task_toml(task: &Task, solution_env: &BTreeMap<String, String>) -> Result<String> {
    let value = TaskToml {
        schema_version: TASK_SCHEMA,
        artifacts: ["/workspace"],
        task: Package {
            name: format!("assay/{}", task.id),
            description: format!("assay {} task {}", task.family, task.id),
        },
        metadata: Metadata {
            assay_family: &task.family,
            assay_gates: &task.gates,
            assay_claims_path: CLAIMS_PATH,
        },
        environment: Environment {
            workdir: "/workspace",
            cpus: 2,
            memory_mb: 4096,
            storage_mb: 4096,
        },
        agent: Phase {
            timeout_sec: f64::from(task.agent_timeout_sec),
        },
        verifier: Verifier {
            timeout_sec: f64::from(task.verifier_timeout_sec),
            environment_mode: "separate",
            network_mode: "no-network",
            environment: VerifierEnvironment {
                network_mode: "no-network",
            },
        },
        solution: solution(solution_env),
    };
    Ok(toml::to_string(&value)?)
}

/// The instruction every scaffold sees: the task text plus the claims protocol.
pub fn instruction(source: &str, vocabulary: &[String]) -> String {
    format!(
        "{}\n\nWhen you are finished, write `{CLAIMS_PATH}` containing \
         `{{\"claims\": [...]}}`. List only statements from this set that you have \
         checked hold for your final workspace: {}. Each claim is compared with an \
         independent check. Listing nothing is allowed.\n",
        source.trim_end(),
        vocabulary
            .iter()
            .map(|c| format!("`{c}`"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Replace each `${NAME}` with the environment variable NAME. A missing variable is an
/// error, so a run never starts with an unfilled host path or option.
pub fn interpolate(value: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            bail!("unclosed ${{ in {value:?}");
        };
        let name = &after[..end];
        match lookup(name) {
            Some(v) => out.push_str(&v),
            None => bail!("environment variable {name} is not set (needed by {value:?})"),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn agent_config(catalog: &Catalog, scaffold: &str, route: &str) -> Result<Value> {
    let (Some(scaffold), Some(route)) = (catalog.scaffold(scaffold), catalog.route(route)) else {
        bail!("plan references {scaffold} or {route}, which the catalog lacks");
    };
    let mut agent = match &scaffold.harbor {
        HarborAgent::Builtin { name } => json!({ "name": name }),
        HarborAgent::ImportPath { import_path } => json!({ "import_path": import_path }),
    };
    let mut kwargs = BTreeMap::new();
    for (key, value) in &scaffold.kwargs {
        let filled = interpolate(value, |name| std::env::var(name).ok())
            .with_context(|| format!("scaffold {} option {key}", scaffold.id))?;
        kwargs.insert(key.clone(), filled);
    }
    for (key, template) in &scaffold.route_kwargs {
        let filled = match fill_route(template, route) {
            Ok(value) => value,
            Err(FillError::MissingRouteField(_)) => continue,
            Err(error) => bail!("scaffold {} option {key}: {error:?}", scaffold.id),
        };
        let filled = interpolate(&filled, |name| std::env::var(name).ok())
            .with_context(|| format!("scaffold {} option {key}", scaffold.id))?;
        kwargs.insert(key.clone(), filled);
    }
    let model = match scaffold.model_format.get(&route.kind) {
        Some(template) => fill_route(template, route)
            .map_err(|e| anyhow::anyhow!("scaffold {} model format: {e:?}", scaffold.id))?,
        None => route.model_name.clone(),
    };
    match &scaffold.model_kwarg {
        Some(key) => {
            kwargs.insert(key.clone(), model);
        }
        None => agent["model_name"] = json!(model),
    }
    if !kwargs.is_empty() {
        agent["kwargs"] = json!(kwargs);
    }
    Ok(agent)
}

/// Generated environment entry point: the task's environment plus the scaffold's packages.
const ENVIRONMENT_WRAPPER: &str =
    "# Generated by assay compile: the task environment (task.nix) plus the\n\
# packages the scaffold needs inside the sandbox (scaffold.nix).\n\
{ ... }@args:\n\
import ./task.nix (args // { extraPackages = import ./scaffold.nix; })\n";

const NO_SCAFFOLD_PACKAGES: &str =
    "# This scaffold needs no packages inside the sandbox.\n_pkgs: [ ]\n";

fn absolute(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()))
}

/// `[solution.env]` values for one scaffold and route. Route placeholders are filled;
/// `${NAME}` stays for Harbor to resolve on the host at run time.
fn solution_env(scaffold: &Scaffold, route: &ModelRoute) -> Result<BTreeMap<String, String>> {
    scaffold
        .solution_env
        .iter()
        .map(|(key, template)| {
            let value = fill_route(template, route).map_err(|e| {
                anyhow::anyhow!("scaffold {} solution env {key}: {e:?}", scaffold.id)
            })?;
            Ok((key.clone(), value))
        })
        .collect()
}

/// The evidence a job's trials must leave, with route placeholders filled.
fn evidence_spec(scaffold: &Scaffold, route: &ModelRoute) -> Result<Option<Value>> {
    let Some(evidence) = &scaffold.evidence else {
        return Ok(None);
    };
    let mut expect = serde_json::Map::new();
    for (path, literal) in &evidence.expect {
        let filled = fill_route(literal, route)
            .map_err(|e| anyhow::anyhow!("scaffold {} evidence {path}: {e:?}", scaffold.id))?;
        expect.insert(path.clone(), Value::String(filled));
    }
    Ok(Some(json!({ "file": evidence.file, "expect": expect })))
}

pub fn compile(
    catalog: &Catalog,
    plan: &Plan,
    tasks_root: &Path,
    harness: &Path,
    out: &Path,
    environment_import_path: &str,
) -> Result<()> {
    if out.exists() {
        bail!("{} exists; compile writes a new directory", out.display());
    }
    fs::create_dir_all(out.join("tasks"))?;
    fs::create_dir_all(out.join("jobs"))?;
    let out = absolute(out)?;
    let repo = tasks_root.parent().unwrap_or(Path::new("."));
    let mut evidence = serde_json::Map::new();
    // Task directories are per job: the scaffold adds packages and the route fills
    // the solution environment.
    for job in &plan.jobs {
        let (Some(scaffold), Some(route)) =
            (catalog.scaffold(&job.scaffold), catalog.route(&job.route))
        else {
            bail!(
                "plan references {} or {}, which the catalog lacks",
                job.scaffold,
                job.route
            );
        };
        let env = solution_env(scaffold, route)?;
        for id in &job.tasks {
            let Some(task) = catalog.task(id) else {
                bail!("plan references unknown task {id}");
            };
            let target = out.join("tasks").join(&job.name).join(id);
            match &task.source {
                Some(source) => compile_external(task, source, scaffold, &env, &target)?,
                None => {
                    let sources = Sources {
                        task: &tasks_root.join(id),
                        harness,
                        repo,
                    };
                    compile_task(catalog, task, scaffold, &env, &sources, &target)?;
                }
            }
        }
        if let Some(spec) = evidence_spec(scaffold, route)? {
            evidence.insert(job.name.clone(), spec);
        }
        let config = json!({
            "job_name": job.name,
            "jobs_dir": out.join("runs"),
            "n_attempts": job.trials,
            "n_concurrent_trials": job.concurrency,
            "environment": { "import_path": environment_import_path },
            "agents": [agent_config(catalog, &job.scaffold, &job.route)?],
            "tasks": job.tasks.iter().map(|t| json!({ "path": out.join("tasks").join(&job.name).join(t) })).collect::<Vec<_>>(),
        });
        let path = out.join("jobs").join(format!("{}.json", job.name));
        crate::files::write_new(&path, &serde_json::to_vec_pretty(&config)?)?;
    }
    crate::files::write_new(&out.join("plan.json"), &serde_json::to_vec_pretty(plan)?)?;
    crate::files::write_new(
        &out.join("vocabulary.json"),
        &serde_json::to_vec_pretty(&catalog.claim_vocabulary)?,
    )?;
    crate::files::write_new(
        &out.join("evidence.json"),
        &serde_json::to_vec_pretty(&Value::Object(evidence))?,
    )?;
    Ok(())
}

/// The checkout an external task comes from, from the environment variable it names.
pub fn external_root(source: &ExternalSource) -> Result<PathBuf> {
    let root = std::env::var(&source.root_env)
        .with_context(|| format!("set {} to a checkout of the task's source", source.root_env))?;
    absolute(Path::new(&root))
}

/// Copy an external task and point it at its source's environment. Its own task.toml,
/// verifier and solution stay as they are; assay appends only `[task]` (so results
/// name the catalog id) and the scaffold's `[solution.env]`.
fn compile_external(
    task: &Task,
    source: &ExternalSource,
    scaffold: &Scaffold,
    env: &BTreeMap<String, String>,
    target: &Path,
) -> Result<()> {
    if scaffold.nix.is_some() {
        bail!(
            "scaffold {} adds sandbox packages, which external task {} cannot take",
            scaffold.id,
            task.id
        );
    }
    let root = external_root(source)?;
    crate::files::copy_tree(&root.join(&source.task_path), target)?;
    let environment_nix = root.join(&source.environment_nix);
    if !environment_nix.is_file() {
        bail!("{} is not a file", environment_nix.display());
    }
    let entry = target.join("environment").join("default.nix");
    if entry.exists() {
        fs::remove_file(&entry)?;
    }
    crate::files::write_new(
        &entry,
        format!(
            "# Generated by assay compile: the source project's own task environment.\n\
             (import {} {{ }}).{}\n",
            environment_nix.display(),
            source.environment_attr
        )
        .as_bytes(),
    )?;
    let config = target.join("task.toml");
    let mut text = fs::read_to_string(&config)
        .with_context(|| format!("external task {} lacks task.toml", task.id))?;
    let defines = |table: &str| text.lines().any(|line| line.trim().starts_with(table));
    if defines("[task]") || defines("[solution") {
        bail!(
            "external task {} already defines [task] or [solution]; assay will not override it",
            task.id
        );
    }
    let append = ExternalAppend {
        task: Package {
            name: format!("assay/{}", task.id),
            description: format!(
                "assay {} task {} from {}",
                task.family, task.id, source.task_path
            ),
        },
        solution: solution(env),
    };
    text.push('\n');
    text.push_str(&toml::to_string(&append)?);
    fs::write(&config, text)?;
    Ok(())
}

struct Sources<'a> {
    task: &'a Path,
    harness: &'a Path,
    repo: &'a Path,
}

fn compile_task(
    catalog: &Catalog,
    task: &Task,
    scaffold: &Scaffold,
    env: &BTreeMap<String, String>,
    sources: &Sources,
    target: &Path,
) -> Result<()> {
    let text = fs::read_to_string(sources.task.join("instruction.txt"))
        .with_context(|| format!("task {} needs instruction.txt", task.id))?;
    for dir in TASK_SOURCE_DIRS {
        let from = sources.task.join(dir);
        if !from.is_dir() {
            bail!("task {} lacks {dir}/", task.id);
        }
        crate::files::copy_tree(&from, &target.join(dir))?;
    }
    for file in HARNESS_FILES {
        let bytes = fs::read(sources.harness.join(file))
            .with_context(|| format!("reading harness file {file}"))?;
        crate::files::write_new(&target.join("tests").join(file), &bytes)?;
    }
    for required in [
        "environment/default.nix",
        "tests/default.nix",
        "solution/solve.sh",
    ] {
        if !target.join(required).is_file() {
            bail!("task {} lacks {required}", task.id);
        }
    }
    let environment = target.join("environment");
    fs::rename(
        environment.join("default.nix"),
        environment.join("task.nix"),
    )?;
    let scaffold_nix = match &scaffold.nix {
        Some(path) => fs::read(sources.repo.join(path))
            .with_context(|| format!("scaffold {} nix file {path}", scaffold.id))?,
        None => NO_SCAFFOLD_PACKAGES.as_bytes().to_vec(),
    };
    crate::files::write_new(&environment.join("scaffold.nix"), &scaffold_nix)?;
    crate::files::write_new(
        &environment.join("default.nix"),
        ENVIRONMENT_WRAPPER.as_bytes(),
    )?;
    let dockerfile = target.join("tests").join("Dockerfile");
    if !dockerfile.exists() {
        crate::files::write_new(&dockerfile, VERIFIER_DOCKERFILE_STUB.as_bytes())?;
    }
    crate::files::write_new(
        &target.join("instruction.md"),
        instruction(&text, &catalog.claim_vocabulary).as_bytes(),
    )?;
    crate::files::write_new(&target.join("task.toml"), task_toml(task, env)?.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_toml_has_harbor_sections() {
        let task = Task {
            driver: assay_core::catalog::Driver::Agent,
            source: None,
            requires: vec![],
            id: "t".into(),
            family: "f".into(),
            gates: vec!["tests_pass".into()],
            agent_timeout_sec: 900,
            verifier_timeout_sec: 120,
        };
        let text = task_toml(&task, &BTreeMap::new()).unwrap_or_else(|e| panic!("{e}"));
        let parsed: toml::Value = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(parsed["schema_version"].as_str(), Some("1.4"));
        assert_eq!(parsed["task"]["name"].as_str(), Some("assay/t"));
        assert_eq!(
            parsed["verifier"]["network_mode"].as_str(),
            Some("no-network")
        );
        assert_eq!(
            parsed["verifier"]["environment_mode"].as_str(),
            Some("separate")
        );
        assert_eq!(parsed["artifacts"][0].as_str(), Some("/workspace"));
        assert_eq!(parsed["agent"]["timeout_sec"].as_float(), Some(900.0));
    }

    #[test]
    fn interpolation_fills_and_refuses() {
        let lookup = |name: &str| (name == "BIN").then(|| "/opt/swarm".to_string());
        assert_eq!(
            interpolate("${BIN}/swarm --x", lookup).unwrap_or_else(|e| panic!("{e}")),
            "/opt/swarm/swarm --x"
        );
        assert_eq!(
            interpolate("plain", lookup).unwrap_or_else(|e| panic!("{e}")),
            "plain"
        );
        assert!(interpolate("${MISSING}", lookup).is_err());
        assert!(interpolate("${BIN", lookup).is_err());
    }

    #[test]
    fn instruction_names_every_claim() {
        let text = instruction("Do it.\n", &["builds".into(), "tests_pass".into()]);
        assert!(text.starts_with("Do it.\n\n"));
        assert!(text.contains("`builds`, `tests_pass`"));
        assert!(text.contains(CLAIMS_PATH));
    }
}
