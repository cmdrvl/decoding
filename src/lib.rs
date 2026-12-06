#![forbid(unsafe_code)]

pub mod bucket;
#[cfg(feature = "cli")]
pub mod cli;
pub mod compare;
pub mod contracts;
#[cfg(feature = "cli")]
pub mod doctor;
#[cfg(any(feature = "cli", test))]
pub mod fixtures;
pub mod normalize;
pub mod numeric;
#[cfg(feature = "cli")]
pub mod paths;
pub mod render;
pub mod report;
pub mod resolve;

use bucket::BucketStore;
use contracts::{claim, convergence::ConvergenceReport, policy};
use resolve::{Decision, resolve_bucket};

/// Executable operator documentation, embedded verbatim in the binary.
pub const OPERATOR_JSON: &str = include_str!("../operator.json");
pub const OUTPUT_SCHEMA: &str = include_str!("../schemas/output.schema.json");

/// Top-level entry point. Parses CLI args, loads inputs, runs the pipeline.
#[cfg(feature = "cli")]
pub fn run() -> Result<cli::Outcome, Box<dyn std::error::Error>> {
    let args = cli::parse();
    cli::execute(args)
}

/// Refusal from in-memory convergence, with the same codes as the CLI for invalid input.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ConvergenceRefusal {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for ConvergenceRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ConvergenceRefusal {}

/// Evaluate UTF-8 JSONL claims under the supplied JSON policy without host I/O.
pub fn decoding_converge_bytes(
    claims_bytes: &[u8],
    policy_bytes: &[u8],
) -> Result<ConvergenceReport, ConvergenceRefusal> {
    let policy = policy::parse_policy(policy_bytes).map_err(|error| ConvergenceRefusal {
        code: "E_POLICY_INVALID",
        message: error.to_string(),
    })?;
    let claims_text = std::str::from_utf8(claims_bytes).map_err(|error| ConvergenceRefusal {
        code: "E_CLAIM_INVALID",
        message: error.to_string(),
    })?;
    let mut claims = Vec::new();
    for (index, line) in claims_text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        claims.push(
            claim::parse_claim(line).map_err(|error| ConvergenceRefusal {
                code: "E_CLAIM_INVALID",
                message: format!("failed to parse claims line {}: {error}", index + 1),
            })?,
        );
    }
    let decisions = resolve_claims(claims, &policy);
    Ok(report::generate_report(&policy.policy_id, &decisions))
}

fn resolve_claims(claims: Vec<claim::Claim>, policy: &policy::Policy) -> Vec<Decision> {
    let mut store = BucketStore::default();
    for claim in claims {
        store.insert(claim);
    }
    store
        .buckets
        .values()
        .map(|bucket| resolve_bucket(bucket, policy))
        .collect()
}
