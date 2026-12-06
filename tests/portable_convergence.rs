#![cfg(feature = "cli")]

use std::{fs, process::Command};

use decoding::decoding_converge_bytes;
use serde_json::Value;

const CLAIMS: &[u8] = include_bytes!("fixtures/claims/mixed_source.jsonl");
const POLICY: &[u8] = include_bytes!("fixtures/policies/legacy.decode.v0.json");
const INVALID: &[u8] = include_bytes!("fixtures/claims/refusal_invalid.jsonl");

#[test]
fn in_memory_report_matches_cli_bytes_and_released_contract() {
    let work = tempfile::tempdir().unwrap();
    let p = work.path();
    fs::write(p.join("claims.jsonl"), CLAIMS).unwrap();
    fs::write(p.join("policy.json"), POLICY).unwrap();
    let run = |claims: &str| {
        Command::new(env!("CARGO_BIN_EXE_decoding"))
            .current_dir(p)
            .env_remove("DECODING_REDACTION_KEY")
            .args([
                "archaeology",
                claims,
                "--policy",
                "policy.json",
                "--convergence",
                "convergence.json",
                "--json",
            ])
            .output()
            .unwrap()
    };
    let output = run("claims.jsonl");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = decoding_converge_bytes(CLAIMS, POLICY).unwrap();
    let mut bytes = serde_json::to_vec(&report).unwrap();
    bytes.push(b'\n');
    assert_eq!(bytes, fs::read(p.join("convergence.json")).unwrap());
    let expected: Value = serde_json::from_slice(include_bytes!(
        "fixtures/expected/archaeology/mixed_source.convergence.json"
    ))
    .unwrap();
    assert_eq!(serde_json::to_value(&report).unwrap(), expected);

    fs::write(p.join("invalid.jsonl"), INVALID).unwrap();
    let output = run("invalid.jsonl");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let error = decoding_converge_bytes(INVALID, POLICY).unwrap_err();
    assert_eq!(error.code, "E_CLAIM_INVALID");
    assert!(String::from_utf8_lossy(&output.stderr).contains(error.code));
    let error = decoding_converge_bytes(CLAIMS, b"{}").unwrap_err();
    assert_eq!(error.code, "E_POLICY_INVALID");
}
