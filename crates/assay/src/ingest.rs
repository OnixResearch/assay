//! Read Harbor trial results (`<runs>/<job>/<trial>/result.json`) into observations.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use assay_core::outcome::TrialObservation;
use assay_core::plan::{CellId, Plan};
use assay_core::report::{reduce, Report};
use chrono::{DateTime, NaiveDateTime};
use serde_json::Value;

fn timestamp(value: &Value) -> Option<f64> {
    let text = value.as_str()?;
    if let Ok(t) = DateTime::parse_from_rfc3339(text) {
        return Some(t.timestamp_micros() as f64 / 1e6);
    }
    let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    Some(naive.and_utc().timestamp_micros() as f64 / 1e6)
}

fn seconds(timing: &Value) -> Option<f64> {
    let started = timestamp(&timing["started_at"])?;
    let finished = timestamp(&timing["finished_at"])?;
    (finished >= started).then_some(finished - started)
}

/// Harbor names a local task by its `[task].name`, which compile sets to `assay/<id>`.
fn task_id(result: &Value) -> Option<String> {
    let name = result["task_name"].as_str()?;
    Some(name.strip_prefix("assay/").unwrap_or(name).to_string())
}

fn rewards(result: &Value) -> Option<BTreeMap<String, f64>> {
    let map = result["verifier_result"]["rewards"].as_object()?;
    // A non-numeric reward value becomes NaN, which classifies as invalid rather than vanishing.
    Some(
        map.iter()
            .map(|(k, v)| (k.clone(), v.as_f64().unwrap_or(f64::NAN)))
            .collect(),
    )
}

pub fn observation(
    result: &Value,
    scaffold: &str,
    route: &str,
    trial: &str,
) -> Option<TrialObservation> {
    let agent = &result["agent_result"];
    Some(TrialObservation {
        cell: CellId {
            task: task_id(result)?,
            scaffold: scaffold.into(),
            route: route.into(),
        },
        trial: trial.into(),
        rewards: rewards(result),
        exception: result["exception_info"]["exception_type"]
            .as_str()
            .map(String::from),
        input_tokens: agent["n_input_tokens"].as_u64(),
        output_tokens: agent["n_output_tokens"].as_u64(),
        cost_usd: agent["cost_usd"].as_f64(),
        agent_seconds: seconds(&result["agent_execution"]),
        evidence: None,
    })
}

fn at_path<'a>(value: &'a Value, dotted: &str) -> Option<&'a Value> {
    dotted.split('.').try_fold(value, |v, key| v.get(key))
}

/// Whether a trial left the evidence its scaffold requires. Expected values are JSON
/// literals; `${NAME}` in them is filled from this process's environment, matching
/// what Harbor filled when the trial ran.
pub fn evidence_holds(spec: &Value, trial_dir: &Path) -> Result<bool> {
    let file = spec["file"].as_str().unwrap_or_default();
    let Ok(bytes) = fs::read(trial_dir.join(file)) else {
        return Ok(false);
    };
    let Ok(found) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    let Some(expect) = spec["expect"].as_object() else {
        return Ok(true);
    };
    for (path, literal) in expect {
        let literal = crate::compile::interpolate(literal.as_str().unwrap_or_default(), |n| {
            std::env::var(n).ok()
        })?;
        let wanted: Value =
            serde_json::from_str(&literal).unwrap_or_else(|_| Value::String(literal.clone()));
        if at_path(&found, path) != Some(&wanted) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn ingest(build: &Path) -> Result<Report> {
    let plan: Plan = crate::files::read_json(&build.join("plan.json"))?;
    let evidence: Value = crate::files::read_json(&build.join("evidence.json"))
        .unwrap_or_else(|_| Value::Object(serde_json::Map::new()));
    let vocabulary: Vec<String> = crate::files::read_json(&build.join("vocabulary.json"))?;
    let mut observations = Vec::new();
    for job in &plan.jobs {
        let job_dir = build.join("runs").join(&job.name);
        if !job_dir.is_dir() {
            // Every planned trial of this job stays unobserved in the report.
            continue;
        }
        let mut trials: Vec<_> = fs::read_dir(&job_dir)
            .with_context(|| format!("reading {}", job_dir.display()))?
            .collect::<Result<_, _>>()?;
        trials.sort_by_key(|e| e.file_name());
        for entry in trials {
            let path = entry.path().join("result.json");
            if !entry.file_type()?.is_dir() || !path.is_file() {
                continue;
            }
            let result: Value = crate::files::read_json(&path)?;
            let trial = entry.file_name().to_string_lossy().into_owned();
            match observation(&result, &job.scaffold, &job.route, &trial) {
                Some(mut o) => {
                    if let Some(spec) = evidence.get(&job.name) {
                        o.evidence = Some(evidence_holds(spec, &entry.path())?);
                    }
                    observations.push(o)
                }
                None => eprintln!("skipping {}: no task_name", path.display()),
            }
        }
    }
    Ok(reduce(&plan, &observations, &vocabulary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_harbor_trial_result() {
        let result = json!({
            "task_name": "assay/core-shell-backoff",
            "verifier_result": { "rewards": { "reward": 1, "gate.tests_pass": 1, "claim.tests_pass": 1 } },
            "exception_info": null,
            "agent_result": { "n_input_tokens": 1200, "n_output_tokens": 300, "cost_usd": null },
            "agent_execution": { "started_at": "2026-11-15T10:00:00.000000", "finished_at": "2026-11-15T10:01:30.500000" }
        });
        let o = observation(&result, "claude-code", "opus", "t1").unwrap_or_else(|| panic!("none"));
        assert_eq!(o.cell.task, "core-shell-backoff");
        assert_eq!(o.rewards.as_ref().and_then(|r| r.get("reward")), Some(&1.0));
        assert_eq!(
            (o.input_tokens, o.output_tokens, o.cost_usd),
            (Some(1200), Some(300), None)
        );
        assert_eq!(o.agent_seconds, Some(90.5));
        assert_eq!(o.exception, None);
    }

    #[test]
    fn evidence_must_match_every_expected_value() {
        let dir = std::env::temp_dir().join(format!("assay-evidence-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("agent")).unwrap_or_else(|e| panic!("{e}"));
        let spec = json!({"file": "agent/m.json", "expect": {
            "live": "true", "model": "\"nemotron\"", "command.success": "true"}});
        assert!(!evidence_holds(&spec, &dir).unwrap_or(true), "absent file");
        std::fs::write(
            dir.join("agent/m.json"),
            r#"{"live": true, "model": "nemotron", "command": {"success": true}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(evidence_holds(&spec, &dir).unwrap_or(false));
        std::fs::write(
            dir.join("agent/m.json"),
            r#"{"live": false, "model": "nemotron", "command": {"success": true}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            !evidence_holds(&spec, &dir).unwrap_or(true),
            "scripted fallback"
        );
        std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn keeps_exceptions_and_missing_rewards() {
        let result = json!({
            "task_name": "x",
            "verifier_result": null,
            "exception_info": { "exception_type": "AgentTimeoutError" },
            "agent_result": null
        });
        let o = observation(&result, "s", "r", "t").unwrap_or_else(|| panic!("none"));
        assert_eq!(o.rewards, None);
        assert_eq!(o.exception.as_deref(), Some("AgentTimeoutError"));
        assert_eq!(o.agent_seconds, None);
    }
}
