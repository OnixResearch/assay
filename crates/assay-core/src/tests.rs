use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::catalog::*;
use crate::outcome::*;
use crate::plan::*;
use crate::report::*;

fn s(v: &str) -> String {
    v.to_string()
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| s(x)).collect()
}

fn catalog() -> Catalog {
    Catalog {
        schema: s(CATALOG_SCHEMA),
        claim_vocabulary: strings(&["tests_pass", "builds"]),
        tasks: vec![
            Task {
                id: s("rust-task"),
                family: s("core-shell"),
                gates: strings(&["tests_pass"]),
                agent_timeout_sec: 60,
                verifier_timeout_sec: 60,
                driver: Driver::Agent,
                source: None,
                requires: vec![],
            },
            Task {
                id: s("shell-task"),
                family: s("misc"),
                gates: strings(&["builds"]),
                agent_timeout_sec: 60,
                verifier_timeout_sec: 60,
                driver: Driver::Agent,
                source: None,
                requires: vec![],
            },
        ],
        scaffolds: vec![
            Scaffold {
                id: s("claude-code"),
                harbor: HarborAgent::Builtin {
                    name: s("claude-code"),
                },
                accepts: strings(&["anthropic"]),
                model_kwarg: None,
                kwargs: BTreeMap::new(),
                nix: Some(s("scaffolds/claude-code.nix")),
                drives: vec![Driver::Agent],
                solution_env: BTreeMap::new(),
                evidence: None,
                route_kwargs: BTreeMap::new(),
                model_format: BTreeMap::new(),
            },
            Scaffold {
                id: s("swarm"),
                harbor: HarborAgent::ImportPath {
                    import_path: s("x:Y"),
                },
                accepts: strings(&["swarm_teacher"]),
                model_kwarg: Some(s("teacher_model")),
                kwargs: [(s("proposer"), s("teacher"))].into_iter().collect(),
                nix: None,
                drives: vec![Driver::Agent],
                solution_env: BTreeMap::new(),
                evidence: None,
                route_kwargs: BTreeMap::new(),
                model_format: BTreeMap::new(),
            },
        ],
        routes: vec![
            ModelRoute {
                id: s("opus"),
                kind: s("anthropic"),
                model_name: s("anthropic/claude-opus-5-5"),
                endpoint: None,
                api: None,
                revision: None,
            },
            ModelRoute {
                id: s("clm"),
                kind: s("swarm_teacher"),
                model_name: s("openai-codex/gpt-6-sol"),
                endpoint: None,
                api: None,
                revision: None,
            },
        ],
        recipes: vec![Recipe {
            id: s("r"),
            tasks: strings(&["rust-task", "shell-task"]),
            scaffolds: strings(&["claude-code", "swarm"]),
            routes: strings(&["opus", "clm"]),
            trials: 3,
            concurrency: 1,
        }],
    }
}

fn cell(task: &str, scaffold: &str, route: &str) -> CellId {
    CellId {
        task: s(task),
        scaffold: s(scaffold),
        route: s(route),
    }
}

fn observation(
    id: CellId,
    rewards: Option<&[(&str, f64)]>,
    exception: Option<&str>,
) -> TrialObservation {
    TrialObservation {
        cell: id,
        trial: s("t"),
        rewards: rewards.map(|r| r.iter().map(|(k, v)| (s(k), *v)).collect()),
        exception: exception.map(s),
        input_tokens: Some(10),
        output_tokens: None,
        cost_usd: None,
        agent_seconds: Some(1.5),
        evidence: None,
    }
}

#[test]
fn plan_keeps_every_cell_and_marks_incompatible_ones() {
    let plan = plan(&catalog(), "r").unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(plan.cells.len(), 8);
    let find = |id: CellId| {
        plan.cells
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.disposition.clone())
    };
    assert_eq!(
        find(cell("rust-task", "claude-code", "opus")),
        Some(Disposition::Run { trials: 3 })
    );
    assert_eq!(
        find(cell("rust-task", "claude-code", "clm")),
        Some(Disposition::NotApplicable {
            reason: NotApplicable::RouteKind {
                route_kind: s("swarm_teacher")
            }
        })
    );
    assert_eq!(
        find(cell("rust-task", "swarm", "opus")),
        Some(Disposition::NotApplicable {
            reason: NotApplicable::RouteKind {
                route_kind: s("anthropic")
            }
        })
    );
    assert_eq!(
        find(cell("shell-task", "swarm", "clm")),
        Some(Disposition::Run { trials: 3 })
    );
    let names: Vec<&str> = plan.jobs.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, vec!["r--claude-code--opus", "r--swarm--clm"]);
    assert_eq!(plan.jobs[1].tasks, strings(&["rust-task", "shell-task"]));
}

#[test]
fn validation_rejects_bad_catalogs() {
    let mut c = catalog();
    c.recipes[0].trials = 0;
    assert!(matches!(c.validate(), Err(CatalogError::Bounds { .. })));
    let mut c = catalog();
    c.recipes[0].routes.push(s("nope"));
    assert!(matches!(c.validate(), Err(CatalogError::Unknown { .. })));
    let mut c = catalog();
    c.tasks.push(c.tasks[0].clone());
    assert!(matches!(c.validate(), Err(CatalogError::Duplicate { .. })));
    let mut c = catalog();
    c.tasks[0].gates.clear();
    assert!(matches!(c.validate(), Err(CatalogError::Empty { .. })));
}

#[test]
fn classification_keeps_failure_kinds_apart() {
    let id = || cell("a", "b", "c");
    assert_eq!(
        classify(&observation(id(), Some(&[("reward", 1.0)]), None)),
        Outcome::Pass
    );
    assert_eq!(
        classify(&observation(id(), Some(&[("reward", 0.0)]), None)),
        Outcome::Fail
    );
    assert_eq!(
        classify(&observation(id(), Some(&[("reward", 0.5)]), None)),
        Outcome::InvalidReward
    );
    assert_eq!(
        classify(&observation(id(), Some(&[("reward", f64::NAN)]), None)),
        Outcome::InvalidReward
    );
    assert_eq!(
        classify(&observation(id(), None, None)),
        Outcome::MissingReward
    );
    assert_eq!(
        classify(&observation(id(), Some(&[("gate.x", 1.0)]), None)),
        Outcome::MissingReward
    );
    assert_eq!(
        classify(&observation(
            id(),
            Some(&[("reward", 1.0)]),
            Some("AgentTimeoutError")
        )),
        Outcome::Timeout
    );
    assert_eq!(
        classify(&observation(id(), None, Some("RuntimeError"))),
        Outcome::Error
    );
    assert_eq!(
        classify(&observation(id(), None, Some("RewardFileNotFoundError"))),
        Outcome::MissingReward
    );
}

#[test]
fn claims_are_scored_against_gates() {
    let rewards: BTreeMap<String, f64> = [
        ("gate.tests_pass", 1.0),
        ("gate.builds", 0.0),
        ("claim.tests_pass", 1.0),
        ("claim.builds", 1.0),
        ("claim.proofs_pass", 1.0),
        ("claim.reproducible", 0.0),
    ]
    .iter()
    .map(|(k, v)| (s(k), *v))
    .collect();
    let mut vocabulary = strings(&["tests_pass", "builds", "reproducible"]);
    vocabulary.sort();
    let score = score_claims(&rewards, &vocabulary);
    assert_eq!(score.supported, strings(&["tests_pass"]));
    assert_eq!(score.overclaimed, strings(&["builds"]));
    assert_eq!(score.invalid, strings(&["proofs_pass"]));
}

#[test]
fn report_states_denominators() {
    let c = catalog();
    let plan = plan(&c, "r").unwrap_or_else(|e| panic!("{e:?}"));
    let id = || cell("rust-task", "claude-code", "opus");
    let observations = vec![
        observation(
            id(),
            Some(&[
                ("reward", 1.0),
                ("gate.tests_pass", 1.0),
                ("claim.tests_pass", 1.0),
            ]),
            None,
        ),
        observation(
            id(),
            Some(&[
                ("reward", 0.0),
                ("gate.tests_pass", 0.0),
                ("claim.tests_pass", 1.0),
            ]),
            None,
        ),
        observation(cell("ghost", "claude-code", "opus"), None, None),
    ];
    let report = reduce(&plan, &observations, &c.claim_vocabulary);
    let row = report
        .rows
        .iter()
        .find(|r| r.cell == id())
        .unwrap_or_else(|| panic!("row"));
    assert_eq!(
        (row.planned, row.observed, row.unobserved, row.excess),
        (3, 2, 1, 0)
    );
    assert_eq!(row.passes(), 1);
    assert_eq!(row.outcomes.get(&Outcome::Fail), Some(&1));
    assert_eq!((row.claims_supported, row.claims_overclaimed), (1, 1));
    assert_eq!((row.input_tokens.total, row.input_tokens.reported), (20, 2));
    assert_eq!(
        (row.output_tokens.reported, row.output_tokens.unknown),
        (0, 2)
    );
    assert_eq!(report.unmatched, vec![cell("ghost", "claude-code", "opus")]);
    let na = report
        .rows
        .iter()
        .find(|r| r.cell == cell("rust-task", "swarm", "opus"))
        .unwrap_or_else(|| panic!("row"));
    assert_eq!((na.planned, na.unobserved), (0, 0));
}

#[test]
fn admission_requires_every_reference_agent() {
    let (p, f) = (Outcome::Pass, Outcome::Fail);
    let run = |oracle, nop, mutants: &[Outcome], variants: &[Outcome]| {
        admit(&AdmissionRun {
            oracle,
            nop,
            mutants,
            variants,
        })
    };
    assert_eq!(run(p, f, &[f, f], &[p]), Admission::Admitted);
    assert_eq!(run(f, f, &[f], &[p]), Admission::OracleDidNotPass(f));
    assert_eq!(run(p, p, &[f], &[p]), Admission::NopDidNotFail(p));
    assert_eq!(run(p, f, &[], &[p]), Admission::NoMutants);
    assert_eq!(run(p, f, &[f], &[]), Admission::NoVariants);
    assert_eq!(
        run(p, f, &[p], &[]),
        Admission::MutantDidNotFail {
            index: 0,
            outcome: p
        }
    );
    assert_eq!(
        run(p, f, &[f, p], &[p]),
        Admission::MutantDidNotFail {
            index: 1,
            outcome: p
        }
    );
    assert_eq!(
        run(p, f, &[f], &[p, Outcome::Error]),
        Admission::VariantDidNotPass {
            index: 1,
            outcome: Outcome::Error
        }
    );
}

#[test]
fn catalog_round_trips_through_json() {
    let c = catalog();
    let json = serde_json::to_string(&c).unwrap_or_else(|e| panic!("{e}"));
    let back: Catalog = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(c, back);
}

#[test]
fn scripted_tasks_only_run_on_scaffolds_that_drive_them() {
    let mut c = catalog();
    c.tasks[1].driver = Driver::Scripted;
    c.tasks[1].source = None;
    let plan = plan(&c, "r").unwrap_or_else(|e| panic!("{e:?}"));
    let cell = plan
        .cells
        .iter()
        .find(|cell| cell.id == cell_id("shell-task", "claude-code", "opus"))
        .unwrap_or_else(|| panic!("cell"));
    assert_eq!(
        cell.disposition,
        Disposition::NotApplicable {
            reason: NotApplicable::Driver {
                driver: Driver::Scripted
            }
        }
    );
}

fn cell_id(task: &str, scaffold: &str, route: &str) -> CellId {
    cell(task, scaffold, route)
}

#[test]
fn route_placeholders_fill_and_leave_host_templates() {
    let route = ModelRoute {
        id: s("r"),
        kind: s("openai_compatible"),
        model_name: s("nemotron"),
        endpoint: Some(s("http://spark:8000/v1")),
        api: Some(s("openai")),
        revision: None,
    };
    assert_eq!(
        fill_route("{endpoint}|{model}|{api}|${KEY}|{other}", &route),
        Ok(s("http://spark:8000/v1|nemotron|openai|${KEY}|{other}"))
    );
    assert_eq!(
        fill_route("{revision}", &route),
        Err(FillError::MissingRouteField("revision"))
    );
    assert_eq!(fill_route("{model", &route), Err(FillError::Unclosed));
}

#[test]
fn missing_evidence_is_unverified_even_with_a_passing_reward() {
    let mut o = observation(cell("a", "b", "c"), Some(&[("reward", 1.0)]), None);
    o.evidence = Some(false);
    assert_eq!(classify(&o), Outcome::Unverified);
    o.evidence = Some(true);
    assert_eq!(classify(&o), Outcome::Pass);
}
