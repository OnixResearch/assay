//! Planning: expand a recipe into task x scaffold x route cells and decide which
//! cells can run. A cell that cannot run is recorded, never dropped.

use crate::catalog::{Catalog, CatalogError, Driver, Recipe};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CellId {
    pub task: String,
    pub scaffold: String,
    pub route: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotApplicable {
    /// The scaffold cannot drive this kind of model route.
    RouteKind { route_kind: String },
    /// The scaffold cannot fill the role the task needs: a free-form agent cannot run
    /// a scripted task, and a reviewer harness cannot solve an agent task.
    Driver { driver: Driver },
    /// A catalog reference did not resolve. Validation prevents this; it is kept total.
    Unresolved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Disposition {
    Run { trials: u32 },
    NotApplicable { reason: NotApplicable },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub id: CellId,
    pub disposition: Disposition,
}

/// One Harbor job: one scaffold and one route over every task applicable to them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPlan {
    pub name: String,
    pub scaffold: String,
    pub route: String,
    pub tasks: Vec<String>,
    pub trials: u32,
    pub concurrency: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub recipe: String,
    pub cells: Vec<Cell>,
    pub jobs: Vec<JobPlan>,
}

/// Harbor job directory name for one scaffold and route. `--` never appears in catalog ids
/// accepted by the Nickel schema, so the name splits back unambiguously.
pub fn job_name(recipe: &str, scaffold: &str, route: &str) -> String {
    format!("{recipe}--{scaffold}--{route}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    Catalog(CatalogError),
    UnknownRecipe(String),
}

impl From<CatalogError> for PlanError {
    fn from(value: CatalogError) -> Self {
        Self::Catalog(value)
    }
}

fn disposition(catalog: &Catalog, recipe: &Recipe, id: &CellId) -> Disposition {
    // Validation guarantees these lookups succeed; a miss is still reported, not panicked on.
    let (Some(task), Some(scaffold), Some(route)) = (
        catalog.task(&id.task),
        catalog.scaffold(&id.scaffold),
        catalog.route(&id.route),
    ) else {
        return Disposition::NotApplicable {
            reason: NotApplicable::Unresolved,
        };
    };
    if !scaffold.drives.contains(&task.driver) {
        return Disposition::NotApplicable {
            reason: NotApplicable::Driver {
                driver: task.driver,
            },
        };
    }
    if !scaffold.accepts.contains(&route.kind) {
        return Disposition::NotApplicable {
            reason: NotApplicable::RouteKind {
                route_kind: route.kind.clone(),
            },
        };
    }
    Disposition::Run {
        trials: recipe.trials,
    }
}

/// Expand a recipe into a deterministic task-major, scaffold, route ordered plan.
pub fn plan(catalog: &Catalog, recipe_id: &str) -> Result<Plan, PlanError> {
    catalog.validate()?;
    let recipe = catalog
        .recipe(recipe_id)
        .ok_or_else(|| PlanError::UnknownRecipe(String::from(recipe_id)))?;
    let mut cells = Vec::new();
    for task in &recipe.tasks {
        for scaffold in &recipe.scaffolds {
            for route in &recipe.routes {
                let id = CellId {
                    task: task.clone(),
                    scaffold: scaffold.clone(),
                    route: route.clone(),
                };
                let disposition = disposition(catalog, recipe, &id);
                cells.push(Cell { id, disposition });
            }
        }
    }
    let mut jobs = Vec::new();
    for scaffold in &recipe.scaffolds {
        for route in &recipe.routes {
            let tasks: Vec<String> = cells
                .iter()
                .filter(|c| &c.id.scaffold == scaffold && &c.id.route == route)
                .filter(|c| matches!(c.disposition, Disposition::Run { .. }))
                .map(|c| c.id.task.clone())
                .collect();
            if tasks.is_empty() {
                continue;
            }
            jobs.push(JobPlan {
                name: job_name(&recipe.id, scaffold, route),
                scaffold: scaffold.clone(),
                route: route.clone(),
                tasks,
                trials: recipe.trials,
                concurrency: recipe.concurrency,
            });
        }
    }
    Ok(Plan {
        recipe: recipe.id.clone(),
        cells,
        jobs,
    })
}
