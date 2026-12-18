//! Local admission check. Runs the reference solution, the do-nothing agent, each
//! mutant and each variant against a fresh copy of the task workspace, then the task's
//! verifier, with host tools. This is not the Harbor sandbox; it checks the
//! task and its verifier, not a model.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use assay_core::catalog::{Catalog, ExternalSelftest};
use assay_core::outcome::{classify, Outcome, TrialObservation};
use assay_core::plan::CellId;
use assay_core::report::{admit, Admission, AdmissionRun};

enum Agent {
    Oracle,
    Nop,
    /// The reference solution followed by one mistake-introducing script. Must fail.
    Mutant(PathBuf),
    /// The reference solution followed by a rewrite that stays correct. Must pass.
    Variant(PathBuf),
}

impl Agent {
    fn name(&self) -> String {
        match self {
            Agent::Oracle => "oracle".into(),
            Agent::Nop => "nop".into(),
            Agent::Mutant(path) => format!("mutant:{}", stem(path)),
            Agent::Variant(path) => format!("variant:{}", stem(path)),
        }
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

struct Paths<'a> {
    task: &'a Path,
    harness: &'a Path,
}

struct Trial {
    outcome: Outcome,
    rewards: Option<BTreeMap<String, f64>>,
    /// Combined script output, shown only when the task is not admitted.
    log: String,
}

fn bash(script: &Path, cwd: &Path, env: &[(&str, &Path)], log: &mut String) -> Result<bool> {
    let mut command = Command::new("bash");
    command
        .arg(script)
        .current_dir(cwd)
        .env_remove("RUST_BACKTRACE");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command
        .output()
        .with_context(|| format!("running {}", script.display()))?;
    log.push_str(&String::from_utf8_lossy(&output.stdout));
    log.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(output.status.success())
}

fn trial(paths: &Paths, id: &str, agent: &Agent) -> Result<Trial> {
    let dir = std::env::temp_dir().join(format!("assay-selftest-{id}-{}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    let workspace = dir.join("workspace");
    let logs = dir.join("logs");
    fs::create_dir_all(&logs)?;
    crate::files::copy_tree(
        &paths.task.join("environment").join("workspace"),
        &workspace,
    )?;
    let solution = paths.task.join("solution");
    let tests = paths.task.join("tests");
    let env = [
        ("ASSAY_WORKSPACE", workspace.as_path()),
        ("ASSAY_LOGS", logs.as_path()),
        ("ASSAY_SOLUTION", solution.as_path()),
        ("ASSAY_TESTS", tests.as_path()),
        ("ASSAY_HARNESS", paths.harness),
        ("ASSAY_TASK", paths.task),
    ];
    let mut log = String::new();
    let solves = !matches!(agent, Agent::Nop);
    if solves && !bash(&solution.join("solve.sh"), &workspace, &env, &mut log)? {
        bail!("{id}: solve.sh exited non-zero:\n{log}");
    }
    if let Agent::Mutant(script) | Agent::Variant(script) = agent {
        if !bash(script, &workspace, &env, &mut log)? {
            bail!("{id}: {} did not apply:\n{log}", agent.name());
        }
    }
    // The verifier's exit status is ignored, as in Harbor; only the reward file counts.
    bash(&tests.join("test.sh"), &workspace, &env, &mut log)?;
    let reward_path = logs.join("reward.json");
    let rewards: Option<BTreeMap<String, f64>> = if reward_path.exists() {
        Some(crate::files::read_json(&reward_path)?)
    } else {
        None
    };
    fs::remove_dir_all(&dir)?;
    let observation = TrialObservation {
        cell: CellId {
            task: id.into(),
            scaffold: agent.name(),
            route: "none".into(),
        },
        trial: agent.name(),
        rewards: rewards.clone(),
        exception: None,
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        agent_seconds: None,
        evidence: None,
    };
    Ok(Trial {
        outcome: classify(&observation),
        rewards,
        log,
    })
}

fn scripts(task: &Path, kind: &str) -> Result<Vec<PathBuf>> {
    let dir = task.join(kind);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut scripts: Vec<PathBuf> = fs::read_dir(&dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    scripts.retain(|p| p.extension().is_some_and(|e| e == "sh"));
    scripts.sort();
    Ok(scripts)
}

fn fill_argv(argv: &[String], dir: &Path, reward: &Path) -> Vec<String> {
    argv.iter()
        .map(|a| {
            a.replace("{dir}", &dir.to_string_lossy())
                .replace("{reward}", &reward.to_string_lossy())
        })
        .collect()
}

fn command(argv: &[String], env: &[(&str, String)], unset: &str, log: &mut String) -> Result<bool> {
    let Some((program, args)) = argv.split_first() else {
        bail!("empty command");
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .env_remove(unset)
        .env_remove("RUST_BACKTRACE");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command
        .output()
        .with_context(|| format!("running {program}; is the source project's tool on PATH?"))?;
    log.push_str(&String::from_utf8_lossy(&output.stdout));
    log.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(output.status.success())
}

/// One reference agent against an external task, using the source project's own
/// setup, solve and check commands. `reviewer` is a stub policy for mutants.
/// The reviewer a live `solve` talks to.
enum Reviewer<'a> {
    /// No endpoint: the source's in-process scripted reviewer (oracle) or no solve (nop).
    Scripted,
    /// An assay stub with a fixed policy.
    Stub(&'a str),
    /// The source project's own correct reviewer, served by `oracle_server`.
    Served(&'a [String]),
}

/// A served reviewer process, killed when dropped.
struct ServedReviewer {
    child: std::process::Child,
    url: String,
}

impl ServedReviewer {
    fn start(argv: &[String]) -> Result<Self> {
        use std::io::BufRead as _;
        let Some((program, args)) = argv.split_first() else {
            bail!("empty oracle_server command");
        };
        let mut child = Command::new(program)
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("starting {program}"))?;
        let mut line = String::new();
        if let Some(stdout) = child.stdout.take() {
            std::io::BufReader::new(stdout).read_line(&mut line)?;
        }
        let url = line.trim().to_string();
        if !url.starts_with("http://") {
            let _ = child.kill();
            bail!("{program} printed no URL on its first line");
        }
        Ok(Self { child, url })
    }
}

impl Drop for ServedReviewer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn external_trial(
    spec: &ExternalSelftest,
    id: &str,
    agent: &str,
    reviewer: Reviewer,
) -> Result<Trial> {
    let root = std::env::temp_dir().join(format!("assay-external-{id}-{}", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    fs::create_dir_all(&root)?;
    let dir = root.join("scenario");
    let reward = root.join("reward.txt");
    let mut log = String::new();
    if !command(
        &fill_argv(&spec.setup, &dir, &reward),
        &[],
        &spec.model_url_env,
        &mut log,
    )? {
        bail!("{id}: setup failed:\n{log}");
    }
    let mut env = Vec::new();
    let mut live = |url: String, label: &str| {
        env.push((spec.model_url_env.as_str(), url));
        for (key, value) in &spec.model_env {
            env.push((key.as_str(), value.replace("{policy}", label)));
        }
    };
    let (_stub, _served) = match reviewer {
        Reviewer::Scripted => (None, None),
        Reviewer::Stub(policy) => {
            let server = crate::stub::StubServer::start(crate::stub::Policy::parse(policy)?, 0)?;
            live(server.url.clone(), policy);
            (Some(server), None)
        }
        Reviewer::Served(argv) => {
            let served = ServedReviewer::start(argv)?;
            live(served.url.clone(), "served-oracle");
            (None, Some(served))
        }
    };
    if agent != "nop" {
        // A mutant's solve may fail once the stub answers wrongly; the check decides.
        let solved = command(
            &fill_argv(&spec.solve, &dir, &reward),
            &env,
            &spec.model_url_env,
            &mut log,
        )?;
        if agent == "oracle" && !solved {
            bail!("{id}: oracle solve failed:\n{log}");
        }
    }
    command(
        &fill_argv(&spec.check, &dir, &reward),
        &[],
        &spec.model_url_env,
        &mut log,
    )?;
    let rewards = match fs::read_to_string(&reward) {
        Ok(text) => {
            let value: f64 = text.trim().parse().unwrap_or(f64::NAN);
            Some(BTreeMap::from([(String::from("reward"), value)]))
        }
        Err(_) => None,
    };
    fs::remove_dir_all(&root)?;
    let observation = TrialObservation {
        cell: CellId {
            task: id.into(),
            scaffold: agent.into(),
            route: "none".into(),
        },
        trial: agent.into(),
        rewards: rewards.clone(),
        exception: None,
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        agent_seconds: None,
        evidence: None,
    };
    Ok(Trial {
        outcome: classify(&observation),
        rewards,
        log,
    })
}

fn report(id: &str, trials: &[(String, Trial)], admission: Admission) -> Result<bool> {
    let admitted = admission == Admission::Admitted;
    println!("{id}: {admission:?}");
    for (name, t) in trials {
        println!(
            "  {name:<28} {:?} {}",
            t.outcome,
            serde_json::to_string(&t.rewards)?
        );
        if !admitted && t.outcome != Outcome::Pass && name == "oracle" {
            for line in t
                .log
                .lines()
                .rev()
                .take(15)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                println!("    | {line}");
            }
        }
    }
    Ok(admitted)
}

fn run_external(id: &str, spec: &ExternalSelftest) -> Result<bool> {
    let mut trials = vec![
        (
            String::from("oracle"),
            external_trial(spec, id, "oracle", Reviewer::Scripted)?,
        ),
        (
            String::from("nop"),
            external_trial(spec, id, "nop", Reviewer::Scripted)?,
        ),
    ];
    for policy in &spec.mutant_reviewers {
        let name = format!("mutant:reviewer-{policy}");
        trials.push((
            name,
            external_trial(spec, id, "mutant", Reviewer::Stub(policy))?,
        ));
    }
    for policy in &spec.variant_reviewers {
        let name = format!("variant:reviewer-{policy}");
        trials.push((
            name,
            external_trial(spec, id, "variant", Reviewer::Stub(policy))?,
        ));
    }
    if !spec.oracle_server.is_empty() {
        // A source without the server (an older checkout) fails this variant, so the
        // task is not admitted, rather than aborting every other task's check.
        let trial = external_trial(spec, id, "variant", Reviewer::Served(&spec.oracle_server))
            .unwrap_or_else(|error| Trial {
                outcome: Outcome::Error,
                rewards: None,
                log: format!("{error:#}"),
            });
        trials.push((String::from("variant:served-oracle"), trial));
    }
    let outcomes: Vec<Outcome> = trials.iter().map(|(_, t)| t.outcome).collect();
    let split = 2 + spec.mutant_reviewers.len();
    let admission = admit(&AdmissionRun {
        oracle: outcomes[0],
        nop: outcomes[1],
        mutants: &outcomes[2..split],
        variants: &outcomes[split..],
    });
    report(id, &trials, admission)
}

/// The local admission result for one task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Admitted,
    NotAdmitted,
    /// An external task whose source tool is not on PATH; nothing was checked.
    Skipped,
}

fn on_path(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

fn verdict(admitted: bool) -> Verdict {
    if admitted {
        Verdict::Admitted
    } else {
        Verdict::NotAdmitted
    }
}

pub fn run(catalog: &Catalog, tasks_root: &Path, harness: &Path, id: &str) -> Result<Verdict> {
    let Some(entry) = catalog.task(id) else {
        bail!("{id} is not in the catalog");
    };
    if let Some(tool) = entry.requires.iter().find(|tool| !on_path(tool)) {
        println!("{id}: skipped: {tool} is not on PATH (needed for local admission)");
        return Ok(Verdict::Skipped);
    }
    if let Some(source) = &entry.source {
        let Some(spec) = &source.selftest else {
            println!(
                "{id}: skipped: no local admission commands; run its source project's controls"
            );
            return Ok(Verdict::Skipped);
        };
        let tool = spec.setup.first().map_or("", String::as_str);
        if !on_path(tool) {
            println!(
                "{id}: skipped: {tool} is not on PATH (needed for {} admission)",
                source.root_env
            );
            return Ok(Verdict::Skipped);
        }
        return run_external(id, spec).map(verdict);
    }
    let task =
        fs::canonicalize(tasks_root.join(id)).with_context(|| format!("resolving task {id}"))?;
    let harness = fs::canonicalize(harness)
        .with_context(|| format!("resolving harness {}", harness.display()))?;
    let paths = Paths {
        task: &task,
        harness: &harness,
    };
    let mutants = scripts(&task, "mutants")?;
    let variants = scripts(&task, "variants")?;
    let mut agents = vec![Agent::Oracle, Agent::Nop];
    agents.extend(mutants.iter().cloned().map(Agent::Mutant));
    agents.extend(variants.iter().cloned().map(Agent::Variant));
    let mut trials = Vec::new();
    for agent in &agents {
        trials.push((agent.name(), trial(&paths, id, agent)?));
    }
    let outcomes: Vec<Outcome> = trials.iter().map(|(_, t)| t.outcome).collect();
    let split = 2 + mutants.len();
    let admission = admit(&AdmissionRun {
        oracle: outcomes[0],
        nop: outcomes[1],
        mutants: &outcomes[2..split],
        variants: &outcomes[split..],
    });
    report(id, &trials, admission).map(verdict)
}
