use decoding::contracts::claim::parse_claim;
use decoding::contracts::convergence::ConvergenceReport;
use serde_json::{Value, json};
use std::{fs, process::Command};

fn claim(id: usize, origins: &[&str]) -> Value {
    json!({
        "event":"claim.v0", "claim_id":format!("sha256:{id:064x}"),
        "source":{"kind":"parser_extraction","scanner":"scoped-fixture",
            "artifact_id":format!("sha256:{:064x}", id + 100),
            "locator":{"kind":"fixture","value":id.to_string()}},
        "subject":{"kind":"fund","id":"test-fund"},
        "property_type":"numeric_scalar",
        "value":{"kind":"numeric_scalar","value":100,"scale":"dollars"},
        "confidence":0.9,
        "context":{"accession":"filing-a","document":"document-a","amendment":"original",
            "asof":"2026-03-31","currency":"USD","unit":"dollars",
            "scope":"consolidated","grain":"position:row-1"},
        "ancestry":{"status":"known","origin_source_ids":origins}
    })
}

fn liveness_claim(id: usize, source_kind: &str, origin: &str, value: &str) -> Value {
    let mut claim = claim(id, &[origin]);
    claim["source"]["kind"] = json!(source_kind);
    claim["property_type"] = json!("liveness");
    claim["value"] = json!({"kind":"scalar","value":value});
    claim
}

fn run(claims: &[Value]) -> (i32, String, String, String) {
    run_with_redaction(claims, None).0
}

type CliOutput = (i32, String, String, String);

fn run_with_redaction(
    claims: &[Value],
    key: Option<&str>,
) -> (CliOutput, Option<ConvergenceReport>) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("claims.jsonl"),
        claims.iter().map(|v| format!("{v}\n")).collect::<String>(),
    )
    .unwrap();
    fs::write(
        dir.path().join("policy.json"),
        json!({
            "policy_id":"legacy.decode.v0","auto_resolve":[],
            "min_corroboration":{"numeric_scalar":2},"source_priority":{},
            "numeric_tolerance":{"numeric_scalar":{"absolute":0}}
        })
        .to_string(),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_decoding"));
    command.env_remove("DECODING_REDACTION_KEY");
    if let Some(key) = key {
        command.env("DECODING_REDACTION_KEY", key);
    }
    let output = command
        .current_dir(dir.path())
        .args([
            "archaeology",
            "claims.jsonl",
            "--policy",
            "policy.json",
            "--output",
            "canon.jsonl",
            "--escalations",
            "escalations.jsonl",
            "--convergence",
            "convergence.json",
        ])
        .output()
        .unwrap();
    let portable = decoding::decoding_converge_bytes(
        &fs::read(dir.path().join("claims.jsonl")).unwrap(),
        &fs::read(dir.path().join("policy.json")).unwrap(),
    );
    match &portable {
        Ok(report) => {
            let mut report_bytes = serde_json::to_vec(report).unwrap();
            report_bytes.push(b'\n');
            assert_eq!(
                report_bytes,
                fs::read(dir.path().join("convergence.json")).unwrap()
            );
        }
        Err(refusal) => {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(refusal.code, "E_CLAIM_INVALID");
        }
    }
    (
        (
            output.status.code().unwrap(),
            fs::read_to_string(dir.path().join("canon.jsonl")).unwrap_or_default(),
            fs::read_to_string(dir.path().join("escalations.jsonl")).unwrap_or_default(),
            String::from_utf8(output.stderr).unwrap(),
        ),
        portable.ok(),
    )
}

fn run_liveness(claims: &[Value]) -> (i32, String, String, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("claims.jsonl"),
        claims.iter().map(|v| format!("{v}\n")).collect::<String>(),
    )
    .unwrap();
    fs::write(
        dir.path().join("policy.json"),
        json!({
            "policy_id":"legacy.decode.v0","auto_resolve":[],
            "min_corroboration":{},
            "source_priority":{"liveness":["db_scan","repo_scan"]},
            "numeric_tolerance":{}
        })
        .to_string(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_decoding"))
        .current_dir(dir.path())
        .args([
            "archaeology",
            "claims.jsonl",
            "--policy",
            "policy.json",
            "--output",
            "canon.jsonl",
            "--escalations",
            "escalations.jsonl",
            "--convergence",
            "convergence.json",
        ])
        .output()
        .unwrap();
    (
        output.status.code().unwrap(),
        fs::read_to_string(dir.path().join("canon.jsonl")).unwrap_or_default(),
        fs::read_to_string(dir.path().join("escalations.jsonl")).unwrap_or_default(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn independent_origins_converge_and_retain_exact_context() {
    let first = claim(1, &["issuer-filing"]);
    let (code, canonical, escalations, _) =
        run(&[first.clone(), claim(2, &["independent-document"])]);
    assert_eq!(code, 0);
    assert!(escalations.is_empty());
    let value: Value = serde_json::from_str(&canonical).unwrap();
    assert_eq!(value["context"], first["context"]);
    assert_eq!(value["convergence"]["source_count"], 2);
}

#[test]
fn five_copies_of_one_source_do_not_earn_corroboration() {
    let claims: Vec<_> = (1..=5).map(|i| claim(i, &["filing-a"])).collect();
    let (code, canonical, escalations, _) = run(&claims);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    let value: Value = serde_json::from_str(&escalations).unwrap();
    assert_eq!(value["reason"], "missing_corroboration");
    assert_eq!(value["claim_ids"].as_array().unwrap().len(), 5);
    assert_eq!(value["context"], claims[0]["context"]);
}

#[test]
fn release_labels_distinguish_pure_and_mixed_drift_without_leaking_values() {
    let mut earlier = claim(1, &["same-origin"]);
    earlier["source"]["release_id"] = json!("release-private-feb");
    let mut later = claim(2, &["same-origin"]);
    later["source"]["release_id"] = json!("release-private-aug");
    later["value"]["value"] = json!(987654321);
    let mut other = claim(3, &["independent"]);
    other["source"]["scanner"] = json!("second-scanner");

    for (claims, reason) in [
        (vec![earlier.clone(), later.clone()], "cross_release_drift"),
        (vec![earlier.clone(), later.clone(), other], "conflicted"),
    ] {
        for (key, scope) in [
            (None, "ordinal"),
            (Some("local-test-key-at-least-16-bytes"), "key"),
        ] {
            let ((code, canonical, escalations, diagnostic), report) =
                run_with_redaction(&claims, key);
            assert_eq!(code, 1, "{diagnostic}");
            assert!(canonical.is_empty());
            let row: Value = serde_json::from_str(&escalations).unwrap();
            assert_eq!(row["reason"], reason);
            assert_eq!(row["has_cross_release_drift"], true);
            assert_eq!(row["candidate_values"][0]["value"]["scope"], scope);
            let report = report.unwrap();
            assert_eq!(report.totals.buckets, 1);
            assert_eq!(report.totals.conflicted, 1);
            assert_eq!(report.totals.escalated, 1);
            assert_eq!(report.totals.buckets_with_cross_release_drift, Some(1));
            assert_eq!(report.top_escalations[0]["has_cross_release_drift"], true);
            if reason == "cross_release_drift" {
                assert_eq!(
                    row["summary"],
                    "incompatible values across 2 releases of one source"
                );
            }
            let report_json = serde_json::to_string(&report).unwrap();
            for stream in [&escalations, &report_json, &diagnostic] {
                assert!(!stream.contains("987654321"));
                assert!(!stream.contains("release-private-"));
            }
            let reversed: Vec<Value> = claims.iter().rev().cloned().collect();
            let ((_, _, replay, _), report) = run_with_redaction(&reversed, key);
            assert_eq!(replay, escalations);
            assert_eq!(
                serde_json::to_string(&report.unwrap()).unwrap(),
                report_json
            );
        }
    }

    for label in [None, Some("release-private-feb")] {
        if let Some(label) = label {
            later["source"]["release_id"] = json!(label);
        } else {
            later["source"]
                .as_object_mut()
                .unwrap()
                .remove("release_id");
        }
        let (_, _, escalations, _) = run(&[earlier.clone(), later.clone()]);
        let row: Value = serde_json::from_str(&escalations).unwrap();
        assert_eq!(row["reason"], "conflicted");
        assert!(row.get("has_cross_release_drift").is_none());
    }
}

#[test]
fn agreeing_releases_preserve_ancestry_and_blank_release_ids_refuse() {
    let mut earlier = claim(1, &["shared-origin"]);
    earlier["source"]["release_id"] = json!("a");
    let mut later = claim(2, &["shared-origin"]);
    later["source"]["release_id"] = json!("b");
    let (code, canonical, escalations, _) = run(&[earlier.clone(), later.clone()]);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    let row: Value = serde_json::from_str(&escalations).unwrap();
    assert_eq!(row["reason"], "missing_corroboration");
    assert_eq!(
        row["summary"],
        "need at least 2 corroborating sources, found 1"
    );

    for label in ["", " \t "] {
        later["source"]["release_id"] = json!(label);
        let (code, canonical, escalations, diagnostic) = run(&[earlier.clone(), later.clone()]);
        assert_eq!(code, 2);
        assert!(canonical.is_empty() && escalations.is_empty());
        assert!(diagnostic.contains("source.release_id must be nonblank"));
    }
}

#[test]
fn overlapping_derivations_are_transitively_dependent() {
    let claims = [claim(1, &["a"]), claim(2, &["b"]), claim(3, &["a", "b"])];
    let (code, canonical, escalations, _) = run(&claims);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    assert!(escalations.contains("missing_corroboration"));
    let (code, canonical, _, _) = run(&[
        claims[0].clone(),
        claims[1].clone(),
        claims[2].clone(),
        claim(4, &["c"]),
    ]);
    assert_eq!(code, 0);
    let value: Value = serde_json::from_str(&canonical).unwrap();
    assert_eq!(value["convergence"]["source_count"], 2);
}

#[test]
fn unknown_ancestry_earns_no_independent_credit() {
    let mut unknown = claim(2, &["b"]);
    unknown["ancestry"]["status"] = json!("unknown");
    let (code, canonical, escalations, _) = run(&[claim(1, &["a"]), unknown]);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    assert!(escalations.contains("missing_corroboration"));
}

#[test]
fn dependent_liveness_values_cannot_be_resolved_by_source_priority() {
    let (code, canonical, escalations, _) = run_liveness(&[
        liveness_claim(1, "db_scan", "same-origin", "stale"),
        liveness_claim(2, "repo_scan", "same-origin", "alive"),
    ]);

    // The old implementation selected db_scan's value before checking that the
    // two representations had independent origins. This must remain an escalation.
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    let escalation: Value = serde_json::from_str(&escalations).unwrap();
    assert_eq!(escalation["reason"], "missing_corroboration");
    assert_eq!(
        escalation["summary"],
        "need at least 2 corroborating sources, found 1"
    );
}

#[test]
fn every_context_dimension_separates_equal_values() {
    for field in [
        "accession",
        "document",
        "amendment",
        "asof",
        "currency",
        "unit",
        "scope",
        "grain",
    ] {
        let first = claim(1, &["a"]);
        let mut second = claim(2, &["b"]);
        second["context"][field] = json!("other");
        let (code, canonical, escalations, _) = run(&[first, second]);
        assert_eq!(code, 1, "{field}");
        assert!(canonical.is_empty(), "{field}");
        let rows: Vec<Value> = escalations
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 2, "{field}");
        assert_ne!(rows[0]["bucket_id"], rows[1]["bucket_id"], "{field}");
    }
}

#[test]
fn scoped_and_legacy_claims_do_not_mix() {
    let mut legacy = claim(2, &["b"]);
    legacy.as_object_mut().unwrap().remove("context");
    legacy.as_object_mut().unwrap().remove("ancestry");
    let (code, canonical, escalations, _) = run(&[claim(1, &["a"]), legacy]);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    assert_eq!(escalations.lines().count(), 2);
}

#[test]
fn conflict_cannot_be_outvoted_by_copies_or_independent_agreement() {
    let mut claims: Vec<_> = (1..=5).map(|i| claim(i, &["a"])).collect();
    claims.push(claim(6, &["b"]));
    let mut conflict = claim(7, &["c"]);
    conflict["value"]["value"] = json!(200);
    claims.push(conflict);
    let (code, canonical, escalations, _) = run(&claims);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    assert!(escalations.contains("conflicted"));
}

#[test]
fn duplicate_and_reordered_claims_replay_identically() {
    let a = claim(1, &["a"]);
    let b = claim(2, &["b"]);
    let mut other = claim(3, &["c"]);
    other["context"]["asof"] = json!("2025-12-31");
    let mut fourth = claim(4, &["d"]);
    fourth["context"] = other["context"].clone();
    let first = run(&[a.clone(), b.clone(), other.clone(), fourth.clone()]);
    let second = run(&[fourth, other, b, a.clone(), a]);
    assert_eq!(first.0, second.0);
    assert_eq!(first.1, second.1);
    assert_eq!(first.2, second.2);
}

#[test]
fn absent_unit_anchor_is_not_inferred_from_agreement() {
    let mut first = claim(1, &["a"]);
    let mut second = claim(2, &["b"]);
    first["value"]["scale"] = json!("unknown");
    second["value"]["scale"] = json!("unknown");
    let (code, canonical, escalations, _) = run(&[first, second]);
    assert_eq!(code, 1);
    assert!(canonical.is_empty());
    assert!(escalations.contains("no_resolution_path"));
}

#[test]
fn malformed_scope_and_ancestry_are_refused() {
    let mut variants = Vec::new();
    let mut unknown = claim(1, &["a"]);
    unknown["ancestry"]["status"] = json!("guessed");
    variants.push(unknown);
    let mut empty = claim(1, &[]);
    variants.push(empty.clone());
    empty["ancestry"]["status"] = json!("unknown");
    assert!(parse_claim(&empty.to_string()).is_ok());
    let mut missing = claim(1, &["a"]);
    missing.as_object_mut().unwrap().remove("ancestry");
    variants.push(missing);
    let mut blank = claim(1, &["a"]);
    blank["context"]["asof"] = json!(" ");
    variants.push(blank);
    let mut extra = claim(1, &["a"]);
    extra["ancestry"]["trust_me"] = json!(true);
    variants.push(extra);
    variants.push(claim(1, &["a", "a"]));
    for value in variants {
        let (code, canonical, escalations, _) = run(&[value]);
        assert_eq!(code, 2);
        assert!(canonical.is_empty());
        assert!(escalations.is_empty());
    }
}
