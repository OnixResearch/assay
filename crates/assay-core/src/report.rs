//! Reduce observations into per-cell rows. Every row states its denominator:
//! planned trials, observed trials, and each outcome count separately.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::outcome::{classify, score_claims, Outcome, TrialObservation};
use crate::plan::{CellId, Disposition, Plan};

/// A sum over trials that reported a value, with the count that did not.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PartialSum<T> {
    pub total: T,
    pub reported: u32,
    pub unknown: u32,
}

impl<T: core::ops::AddAssign + Copy> PartialSum<T> {
    fn add(&mut self, value: Option<T>) {
        match value {
            Some(v) => {
                self.total += v;
                self.reported += 1;
            }
            None => self.unknown += 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub cell: CellId,
    pub disposition: Disposition,
    pub planned: u32,
    pub observed: u32,
    /// Planned trials with no observation at all.
    pub unobserved: u32,
    /// Observations beyond the planned count. Kept, and flagged.
    pub excess: u32,
    pub outcomes: BTreeMap<Outcome, u32>,
    pub claims_supported: u32,
    pub claims_overclaimed: u32,
    pub claims_invalid: u32,
    pub input_tokens: PartialSum<u64>,
    pub output_tokens: PartialSum<u64>,
    pub cost_usd: PartialSum<f64>,
    pub agent_seconds: PartialSum<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub recipe: String,
    pub rows: Vec<Row>,
    /// Observations that match no planned cell. Never silently dropped.
    pub unmatched: Vec<CellId>,
}

pub const REPORT_SCHEMA: &str = "assay.report.v1";

impl Row {
    fn new(cell: CellId, disposition: Disposition) -> Self {
        let planned = match disposition {
            Disposition::Run { trials } => trials,
            Disposition::NotApplicable { .. } => 0,
        };
        Self {
            cell,
            disposition,
            planned,
            observed: 0,
            unobserved: planned,
            excess: 0,
            outcomes: BTreeMap::new(),
            claims_supported: 0,
            claims_overclaimed: 0,
            claims_invalid: 0,
            input_tokens: PartialSum::default(),
            output_tokens: PartialSum::default(),
            cost_usd: PartialSum::default(),
            agent_seconds: PartialSum::default(),
        }
    }

    fn record(&mut self, observation: &TrialObservation, vocabulary: &[String]) {
        self.observed += 1;
        if self.unobserved > 0 {
            self.unobserved -= 1;
        } else {
            self.excess += 1;
        }
        *self.outcomes.entry(classify(observation)).or_insert(0) += 1;
        if let Some(rewards) = &observation.rewards {
            let score = score_claims(rewards, vocabulary);
            self.claims_supported += count(&score.supported);
            self.claims_overclaimed += count(&score.overclaimed);
            self.claims_invalid += count(&score.invalid);
        }
        self.input_tokens.add(observation.input_tokens);
        self.output_tokens.add(observation.output_tokens);
        self.cost_usd.add(observation.cost_usd);
        self.agent_seconds.add(observation.agent_seconds);
    }

    pub fn passes(&self) -> u32 {
        self.outcomes.get(&Outcome::Pass).copied().unwrap_or(0)
    }
}

fn count<T>(items: &[T]) -> u32 {
    u32::try_from(items.len()).unwrap_or(u32::MAX)
}

pub fn reduce(plan: &Plan, observations: &[TrialObservation], vocabulary: &[String]) -> Report {
    let mut rows: Vec<Row> = plan
        .cells
        .iter()
        .map(|c| Row::new(c.id.clone(), c.disposition.clone()))
        .collect();
    let mut unmatched = Vec::new();
    for observation in observations {
        match rows.iter_mut().find(|r| r.cell == observation.cell) {
            Some(row) => row.record(observation, vocabulary),
            None => unmatched.push(observation.cell.clone()),
        }
    }
    Report {
        schema: String::from(REPORT_SCHEMA),
        recipe: plan.recipe.clone(),
        rows,
        unmatched,
    }
}

/// Admission for one task. The reference solution must pass and doing nothing must
/// fail. Every mutant (the reference with one plausible mistake) must fail, showing the
/// verifier tells a near miss from a solution. Every variant (a correct solution written
/// differently from the reference) must pass, showing it does not grade by resemblance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Admission {
    Admitted,
    OracleDidNotPass(Outcome),
    NopDidNotFail(Outcome),
    MutantDidNotFail { index: usize, outcome: Outcome },
    VariantDidNotPass { index: usize, outcome: Outcome },
    NoMutants,
    NoVariants,
}

/// The outcomes a task's reference agents produced in one admission run.
pub struct AdmissionRun<'a> {
    pub oracle: Outcome,
    pub nop: Outcome,
    pub mutants: &'a [Outcome],
    pub variants: &'a [Outcome],
}

fn first_other(outcomes: &[Outcome], wanted: Outcome) -> Option<(usize, Outcome)> {
    outcomes
        .iter()
        .position(|o| *o != wanted)
        .map(|index| (index, outcomes[index]))
}

pub fn admit(run: &AdmissionRun) -> Admission {
    if run.oracle != Outcome::Pass {
        return Admission::OracleDidNotPass(run.oracle);
    }
    if run.nop != Outcome::Fail {
        return Admission::NopDidNotFail(run.nop);
    }
    // A mutant that passes is the most informative failure, so it is reported first.
    if let Some((index, outcome)) = first_other(run.mutants, Outcome::Fail) {
        return Admission::MutantDidNotFail { index, outcome };
    }
    if let Some((index, outcome)) = first_other(run.variants, Outcome::Pass) {
        return Admission::VariantDidNotPass { index, outcome };
    }
    if run.mutants.is_empty() {
        return Admission::NoMutants;
    }
    if run.variants.is_empty() {
        return Admission::NoVariants;
    }
    Admission::Admitted
}
