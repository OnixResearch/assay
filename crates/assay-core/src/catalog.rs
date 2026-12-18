//! Catalog values. The catalog is authored in Nickel and arrives here as
//! already-exported data; this module only validates it.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// Who drives a task to its end state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Driver {
    /// A free-form agent reads the instruction and works in the sandbox.
    Agent,
    /// The task's own solution script drives; the model under test sits inside the
    /// software it exercises (a component route), and sees only that software's prompts.
    Scripted,
}

fn agent_driver() -> Driver {
    Driver::Agent
}

fn agent_drivers() -> Vec<Driver> {
    alloc::vec![Driver::Agent]
}

/// A task kept in another repository and run with that repository's own environment
/// and verifier. `assay compile` copies it from `$root_env/task_path`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSource {
    /// Environment variable naming a checkout of the source repository.
    pub root_env: String,
    /// Task directory inside that checkout.
    pub task_path: String,
    /// Nix file, inside that checkout, whose attribute `environment_attr` is the sandbox.
    pub environment_nix: String,
    pub environment_attr: String,
    /// Local admission commands, run with the source's tools on PATH. `{dir}` is the
    /// scenario directory and `{reward}` the reward file path.
    pub selftest: Option<ExternalSelftest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSelftest {
    pub setup: Vec<String>,
    pub solve: Vec<String>,
    pub check: Vec<String>,
    /// Environment variable that points `solve` at a model endpoint.
    pub model_url_env: String,
    /// Further variables a live `solve` needs (model name, API, revision). `{policy}`
    /// is replaced with the stub reviewer's policy.
    #[serde(default)]
    pub model_env: BTreeMap<String, String>,
    /// Stub reviewer policies that must each score 0 (the task's mutants).
    pub mutant_reviewers: Vec<String>,
    /// Stub reviewer policies that answer this task correctly through the live path
    /// and must each score 1 (the task's variants).
    #[serde(default)]
    pub variant_reviewers: Vec<String>,
    /// A command that serves the source project's own correct reviewer and prints its
    /// base URL as the first line of stdout. When set, a live run against it is a
    /// variant: it shows a correct reviewer scores 1 through the live path.
    #[serde(default)]
    pub oracle_server: Vec<String>,
}

/// A benchmark task. Tasks never name a scaffold or a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub family: String,
    #[serde(default = "agent_driver")]
    pub driver: Driver,
    /// Objective gates the verifier reports as `gate.<name>` rewards. External tasks
    /// may report only `reward`.
    #[serde(default)]
    pub gates: Vec<String>,
    pub agent_timeout_sec: u32,
    pub verifier_timeout_sec: u32,
    #[serde(default)]
    pub source: Option<ExternalSource>,
    /// Programs local admission needs on the host. `assay selftest` skips the task
    /// when one is missing, instead of reporting a failure it did not check.
    #[serde(default)]
    pub requires: Vec<String>,
}

/// How Harbor loads a scaffold: a built-in agent name or a Python import path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HarborAgent {
    Builtin { name: String },
    ImportPath { import_path: String },
}

/// An agent scaffold that drives a model, such as Claude Code or the rsi-lab swarm.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scaffold {
    pub id: String,
    pub harbor: HarborAgent,
    /// Model route kinds this scaffold can drive.
    pub accepts: Vec<String>,
    /// Agent option that receives the route's model name. `None` uses Harbor's `model_name`.
    #[serde(default)]
    pub model_kwarg: Option<String>,
    /// Further agent options. `${NAME}` in a value is filled from the environment at compile time.
    #[serde(default)]
    pub kwargs: BTreeMap<String, String>,
    /// Nix file, relative to the repository, giving packages this scaffold needs inside
    /// the sandbox. `None` when the scaffold runs on the host or needs nothing extra.
    #[serde(default)]
    pub nix: Option<String>,
    /// Task drivers this scaffold can fill.
    #[serde(default = "agent_drivers")]
    pub drives: Vec<Driver>,
    /// Values added to the task's `[solution.env]`. `{model}`, `{endpoint}`, `{api}` and
    /// `{revision}` are filled from the route; `${NAME}` is left for Harbor to fill
    /// from the host environment at run time, so secrets never enter compiled files.
    #[serde(default)]
    pub solution_env: BTreeMap<String, String>,
    /// Evidence each trial must leave before its reward counts.
    #[serde(default)]
    pub evidence: Option<Evidence>,
    /// Agent options filled from the route (`{endpoint}` and the like). An option whose
    /// template names a field the route does not set is left out, so one scaffold can
    /// serve routes with and without an endpoint.
    #[serde(default)]
    pub route_kwargs: BTreeMap<String, String>,
    /// How to spell the model name for each route kind, for example `openai/{model}`
    /// for LiteLLM. Kinds not listed use the route's model name as is.
    #[serde(default)]
    pub model_format: BTreeMap<String, String>,
}

/// A JSON file in the trial directory and the values it must hold. Keys are dotted
/// paths; values are JSON literals after route placeholders are filled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub file: String,
    pub expect: BTreeMap<String, String>,
}

/// A model route: one model behind one serving interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRoute {
    pub id: String,
    /// Route kind, such as `anthropic`, `openai_compatible` or `rwkv_clm_local`.
    pub kind: String,
    /// The model name passed to Harbor.
    pub model_name: String,
    /// Serving endpoint, API flavour and checkpoint revision, for scaffolds that pass
    /// them to the software under test.
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub api: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FillError {
    /// The template names a route field the route does not set.
    MissingRouteField(&'static str),
    Unclosed,
}

/// Fill `{model}`, `{endpoint}`, `{api}` and `{revision}` from a route. `${...}` and
/// other text pass through unchanged.
pub fn fill_route(template: &str, route: &ModelRoute) -> Result<String, FillError> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let dollar = start > 0 && rest.as_bytes()[start - 1] == b'$';
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('}').ok_or(FillError::Unclosed)?;
        let name = &after[..end];
        let value: Option<&str> = match (dollar, name) {
            (true, _) => None,
            (false, "model") => Some(&route.model_name),
            (false, "endpoint") => Some(
                route
                    .endpoint
                    .as_deref()
                    .ok_or(FillError::MissingRouteField("endpoint"))?,
            ),
            (false, "api") => Some(
                route
                    .api
                    .as_deref()
                    .ok_or(FillError::MissingRouteField("api"))?,
            ),
            (false, "revision") => Some(
                route
                    .revision
                    .as_deref()
                    .ok_or(FillError::MissingRouteField("revision"))?,
            ),
            (false, _) => None,
        };
        match value {
            Some(v) => out.push_str(v),
            None => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// A selection over the catalog, run as one comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipe {
    pub id: String,
    pub tasks: Vec<String>,
    pub scaffolds: Vec<String>,
    pub routes: Vec<String>,
    pub trials: u32,
    pub concurrency: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: String,
    /// The closed vocabulary of claims an agent may make.
    pub claim_vocabulary: Vec<String>,
    pub tasks: Vec<Task>,
    pub scaffolds: Vec<Scaffold>,
    pub routes: Vec<ModelRoute>,
    pub recipes: Vec<Recipe>,
}

pub const CATALOG_SCHEMA: &str = "assay.catalog.v1";

/// Upper bound on trials per cell, so a recipe cannot plan unbounded work.
pub const MAX_TRIALS: u32 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogError {
    Schema(String),
    Duplicate { kind: &'static str, id: String },
    Unknown { kind: &'static str, id: String },
    Empty { what: &'static str, id: String },
    Bounds { recipe: String },
}

fn duplicates<'a, I: Iterator<Item = &'a String>>(
    kind: &'static str,
    ids: I,
) -> Result<(), CatalogError> {
    let mut seen: Vec<&String> = Vec::new();
    for id in ids {
        if seen.contains(&id) {
            return Err(CatalogError::Duplicate {
                kind,
                id: id.clone(),
            });
        }
        seen.push(id);
    }
    Ok(())
}

fn known(kind: &'static str, wanted: &[String], have: &[&String]) -> Result<(), CatalogError> {
    match wanted.iter().find(|w| !have.contains(w)) {
        Some(id) => Err(CatalogError::Unknown {
            kind,
            id: id.clone(),
        }),
        None => Ok(()),
    }
}

impl Catalog {
    /// Validate identities, references and bounds. A catalog that fails here is never planned.
    pub fn validate(&self) -> Result<(), CatalogError> {
        if self.schema != CATALOG_SCHEMA {
            return Err(CatalogError::Schema(self.schema.clone()));
        }
        duplicates("task", self.tasks.iter().map(|t| &t.id))?;
        duplicates("scaffold", self.scaffolds.iter().map(|s| &s.id))?;
        duplicates("route", self.routes.iter().map(|r| &r.id))?;
        duplicates("recipe", self.recipes.iter().map(|r| &r.id))?;
        duplicates("claim", self.claim_vocabulary.iter())?;
        for task in &self.tasks {
            if task.gates.is_empty() && task.source.is_none() {
                return Err(CatalogError::Empty {
                    what: "gates",
                    id: task.id.clone(),
                });
            }
        }
        let tasks: Vec<&String> = self.tasks.iter().map(|t| &t.id).collect();
        let scaffolds: Vec<&String> = self.scaffolds.iter().map(|s| &s.id).collect();
        let routes: Vec<&String> = self.routes.iter().map(|r| &r.id).collect();
        for recipe in &self.recipes {
            known("task", &recipe.tasks, &tasks)?;
            known("scaffold", &recipe.scaffolds, &scaffolds)?;
            known("route", &recipe.routes, &routes)?;
            let empty =
                recipe.tasks.is_empty() || recipe.scaffolds.is_empty() || recipe.routes.is_empty();
            if empty {
                return Err(CatalogError::Empty {
                    what: "recipe selection",
                    id: recipe.id.clone(),
                });
            }
            let in_bounds = (1..=MAX_TRIALS).contains(&recipe.trials) && recipe.concurrency >= 1;
            if !in_bounds {
                return Err(CatalogError::Bounds {
                    recipe: recipe.id.clone(),
                });
            }
        }
        Ok(())
    }

    pub fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn scaffold(&self, id: &str) -> Option<&Scaffold> {
        self.scaffolds.iter().find(|s| s.id == id)
    }

    pub fn route(&self, id: &str) -> Option<&ModelRoute> {
        self.routes.iter().find(|r| r.id == id)
    }

    pub fn recipe(&self, id: &str) -> Option<&Recipe> {
        self.recipes.iter().find(|r| r.id == id)
    }
}
