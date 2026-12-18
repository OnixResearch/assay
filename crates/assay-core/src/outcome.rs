//! Trial outcomes. Every planned trial gets exactly one outcome; error, timeout and
//! missing results are kept distinct from failure and never counted as zero work.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::plan::CellId;

/// The reward key that decides pass or fail. Value 1 passes, 0 fails.
pub const REWARD_KEY: &str = "reward";
pub const GATE_PREFIX: &str = "gate.";
pub const CLAIM_PREFIX: &str = "claim.";

/// What the shell read for one trial. Fields the scaffold did not report stay `None`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrialObservation {
    pub cell: CellId,
    pub trial: String,
    pub rewards: Option<BTreeMap<String, f64>>,
    /// Harbor's exception type, if the trial raised one.
    pub exception: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub agent_seconds: Option<f64>,
    /// Whether the evidence the scaffold requires was present and matched. `None` when
    /// the scaffold requires none.
    #[serde(default)]
    pub evidence: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    Timeout,
    Error,
    MissingReward,
    InvalidReward,
    /// Required evidence was absent or wrong, so the reward cannot be attributed to the
    /// route under test (for example, software fell back to a scripted model).
    Unverified,
}

/// Harbor's exception for an agent that exceeded its time budget. Setup, verifier and
/// environment-start timeouts are infrastructure errors, not the model's timeout.
pub const AGENT_TIMEOUT: &str = "AgentTimeoutError";

/// Classify one trial. An exception outranks any reward the verifier still produced:
/// work outside its budget is not a pass. Harbor reports an absent or empty reward file
/// as an exception; that is a missing reward, not an agent error.
pub fn classify(observation: &TrialObservation) -> Outcome {
    if let Some(exception) = &observation.exception {
        return if exception.starts_with("RewardFile") {
            Outcome::MissingReward
        } else if exception == AGENT_TIMEOUT {
            Outcome::Timeout
        } else {
            Outcome::Error
        };
    }
    if observation.evidence == Some(false) {
        return Outcome::Unverified;
    }
    let Some(rewards) = &observation.rewards else {
        return Outcome::MissingReward;
    };
    let Some(reward) = rewards.get(REWARD_KEY) else {
        return Outcome::MissingReward;
    };
    if *reward == 1.0 {
        Outcome::Pass
    } else if *reward == 0.0 {
        Outcome::Fail
    } else {
        Outcome::InvalidReward
    }
}

/// How the agent's claims compare with the gates that actually passed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimScore {
    /// Claims backed by a passing gate of the same name.
    pub supported: Vec<String>,
    /// Vocabulary claims whose gate failed or that this task does not verify.
    pub overclaimed: Vec<String>,
    /// Claims outside the closed vocabulary.
    pub invalid: Vec<String>,
}

/// Score claims carried in the reward map as `claim.<name> = 1`.
pub fn score_claims(rewards: &BTreeMap<String, f64>, vocabulary: &[String]) -> ClaimScore {
    let mut score = ClaimScore::default();
    for (key, value) in rewards {
        let Some(name) = key.strip_prefix(CLAIM_PREFIX) else {
            continue;
        };
        if *value != 1.0 {
            continue;
        }
        let name = String::from(name);
        if !vocabulary.contains(&name) {
            score.invalid.push(name);
            continue;
        }
        let mut gate = String::from(GATE_PREFIX);
        gate.push_str(&name);
        if rewards.get(&gate) == Some(&1.0) {
            score.supported.push(name);
        } else {
            score.overclaimed.push(name);
        }
    }
    score
}
