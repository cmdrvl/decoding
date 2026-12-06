# decoding

![decoding: deterministic convergence over claims. A painterly dashboard showing three sources making conflicting claims about feed.RT_INTAKE (feed scanner says alive, etl logs say stale, partner manifest declares structural dependencies). The three streams enter a glass prism labeled CONVERGENCE which produces a canonical entry (accepted, with explanation) and an escalation queue (requires review, with conflict reason). Three handwritten data folders on the desk show the actually-disagreeing entries from each source. Two more folders alongside hold the canonical output and the review queue of 8 items.](docs/images/decoding.webp)

> *Three systems disagree. One canonical answer comes out. The other two get audited.*

<div align="center">

[![CI](https://github.com/cmdrvl/decoding/actions/workflows/ci.yml/badge.svg)](https://github.com/cmdrvl/decoding/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![GitHub release](https://img.shields.io/github/v/release/cmdrvl/decoding)](https://github.com/cmdrvl/decoding/releases)

**Multiple legacy systems claim conflicting things about the same entity. decoding settles it.**

```bash
decoding archaeology claims/*.jsonl --policy legacy.decode.v0.json
```

</div>

> **Try `decoding` offline in your browser:** Walk through the interactive 4-step demo and copy-ready Claude Artifact prompt at **[cmdrvl.com/tools/decoding/](https://cmdrvl.com/tools/decoding/)** (zero uploads, works offline) · Browse all 17 interactive CLI demos at **[cmdrvl.com/tools/](https://cmdrvl.com/tools/)**.

---

A legacy estate has dozens of overlapping systems that each "know" something about the same report, feed, or mapping — but they disagree. One scan says a feed is alive, another says it's stale, a third doesn't mention it. One source says a report depends on three tables, another says two. These aren't parsing errors — they're genuinely conflicting claims from different vantage points.

**decoding is a deterministic convergence engine that takes messy claims from multiple legacy surfaces and produces the first usable, auditable canonical understanding of a bounded slice.** Claims that agree get resolved into canonical entries. Claims that conflict get escalated into a bounded human review queue. Nothing gets silently dropped or guessed.

### What makes this different

- **Deterministic** — same input claims + same policy = byte-identical output, every time. No ML, no heuristics, no timestamp-dependent behavior.
- **Auditable** — every canonical entry carries an explanation payload: which claims won, which corroborated, what resolution strategy was used.
- **Conservative** — structural facts auto-resolve, behavioral claims need corroboration, and liveness never overclaims death from absence alone.
- **Bounded escalation** — conflicts produce a finite review queue with actionable reasons, not an unbounded error log.
- **Pipeline-composable** — consumes `claim.v0` JSONL from `crucible scan`, emits `canon_entry.v0` + `escalation.v0` + `convergence.v0` JSONL.

---

## Quick Example

```bash
$ decoding archaeology claims/*.jsonl \
    --policy legacy.decode.v0.json \
    --output canon-map.jsonl \
    --escalations escalations.jsonl \
    --convergence convergence.json
```

```
decoding: 147 claims → 42 buckets
  converged:     31  (74%)
  single_source: 6   (14%)
  escalated:     5   (12%)

Exit 1 (escalations emitted)
```

Resolved entries land in `canon-map.jsonl`. Conflicts land in `escalations.jsonl`. The convergence report shows what settled and where the next scan should focus.

---

## The Problem

When decommissioning legacy systems, the first step is understanding what exists and how it's wired. Scanners like `crucible` crawl repositories, databases, and file systems to discover evidence. Some of that evidence is unambiguous — a table exists, a column has a type, a file is present. That goes straight into the metadata catalog.

But some evidence is inferential. A code scan suggests a report *probably* depends on a feed. A file scan says a mapping *might* still be active. A database scan finds a table that *could* be dead. These are claims, not facts — and different scanners make conflicting claims about the same subject.

Without a convergence layer, the operator is left with a pile of scan output and no way to know what's settled, what's contradicted, and what needs more evidence.

## The Solution

decoding groups claims into buckets by subject and property type, tracks corroboration across sources, and applies conservative resolution rules from a declarative policy file. The output is three artifacts:

- **Canonical entries** — resolved propositions with full provenance
- **Escalations** — conflicts that need human review, with actionable reasons
- **Convergence report** — summary of what settled and what didn't

```
legacy estate
  -> crucible scan
  -> metadata catalog (direct observations — bypass decoding)
  -> derived claim.v0 (ambiguous — goes through decoding)
  -> decoding archaeology
  -> canon_entry.v0 + escalation.v0 + convergence.v0
```

---

## How It Works

### Input: Claims

decoding consumes `claim.v0` JSONL — derived propositions emitted by `crucible` when direct observation alone is not enough:

```json
{
  "event": "claim.v0",
  "claim_id": "sha256:...",
  "source": {
    "kind": "repo_scan",
    "scanner": "crucible.scan.repo@0.1.0",
    "artifact_id": "sha256:...",
    "locator": { "kind": "file_range", "value": "src/close_pack.py#L40-L65" }
  },
  "subject": { "kind": "report", "id": "hyperion.close_pack_ebitda" },
  "property_type": "depends_on",
  "value": { "kind": "feed", "id": "fdmee.actuals_load" },
  "confidence": 0.88
}
```

### Bucketing

Claims are grouped into buckets by a logical key:

| Property type | Bucket key |
|---------------|-----------|
| Singular (`schema`, `liveness`, `valid_values`, ...) | `(subject.kind, subject.id, property_type)` |
| Edge (`reads`, `writes`, `depends_on`, `used_by`, `authoritative_for`) | `(subject.kind, subject.id, property_type, value.kind, value.id)` |

Edge properties get their own bucket per target so independent relationships don't collapse.

Scoped claims additionally supply `context` (an exact, nonempty map of string
dimensions) and `ancestry` together. For example, `"ancestry":{"status":"known",
"origin_source_ids":["filing-sha256:..."]}` identifies the underlying source even
when several parsers produce different artifact IDs. Overlapping origin sets count
as one dependence group; unknown ancestry earns no independent corroboration.
Different contexts never share a bucket, and outputs preserve their exact context.
Producers must supply every domain-required dimension and evidence for the declared
origins. See the [scoped claim contract](docs/PLAN_DECODING.md).

Check `doctor capabilities --json` → `core_command.claim_features` before submitting
scoped claims: older binaries can silently ignore these fields. Exact decimal
arithmetic preserves JSON number tokens through normalization and tolerance checks;
it does not establish financial truth. Consumers must also decode numbers exactly.
The reported limits are 1024 significant digits, normalized absolute scale 1024,
and 4096-byte number tokens; exceeding them refuses instead of rounding.

### State Machine

Each bucket moves through a small state machine:

```
EMPTY -> SINGLE_SOURCE -> CONVERGING -> CONVERGED
                          |
                          v
                     CONFLICTED -> ESCALATED
```

| State | Meaning |
|-------|---------|
| `SINGLE_SOURCE` | One claim only |
| `CONVERGING` | Multiple compatible claims |
| `CONVERGED` | Enough evidence to publish canonical entry |
| `CONFLICTED` | Incompatible claims exist |
| `ESCALATED` | Conflict or ambiguity requires human review |

### Resolution Policy

A declarative policy file controls resolution behavior:

```json
{
  "policy_id": "legacy.decode.v0",
  "auto_resolve": ["exists", "schema", "constraint"],
  "min_corroboration": {
    "reads": 2, "writes": 2, "depends_on": 2, "used_by": 2,
    "schedule": 2, "valid_values": 2, "numeric_scalar": 2,
    "semantic_label": 2, "authoritative_for": 2
  },
  "numeric_tolerance": {
    "numeric_scalar": { "relative_percent": 0.01, "absolute": 1000000 }
  },
  "numeric_scale_inference": {
    "factors": [1000, 1000000, 1000000000],
    "max_relative_after": 0.01
  },
  "source_priority": {
    "liveness": ["db_scan", "file_scan", "repo_scan"],
    "numeric_scalar": ["sec_xbrl", "dera", "balance_sheet", "parser_extraction"]
  }
}
```

- **Auto-resolve** — structural properties (`exists`, `schema`, `constraint`) resolve with a single high-confidence claim
- **Min corroboration** — behavioral and semantic properties need multiple compatible claims
- **Numeric tolerance** — financial scalar claims compare after scale normalization, using configured absolute or relative tolerance
- **Scale inference** — optional policy-gated reconciliation for unknown-unit numeric claims when one clean power-of-1000 factor ties them to explicitly scaled evidence
- **Source priority** — liveness uses source-type ranking when claims are compatible but varied

### Comparators

Each property type has a frozen compatibility rule:

| Property type | Compatible when |
|---------------|-----------------|
| `exists` | Both claims are `true` |
| `schema` | Normalized JSON deep-equal |
| `reads`, `writes`, `depends_on`, `used_by`, `authoritative_for` | Same subject ref |
| `valid_values` | Same sorted set of strings |
| `numeric_scalar` | Same normalized amount within configured absolute or relative tolerance, or unknown scale reconciles through a unique configured power-of-1000 factor |
| `semantic_label` | Same normalized string |
| `liveness` | Same state, or `alive` + `stale`, or `stale` + `unknown` |

`alive` and `dead` conflict. `dead` never auto-wins from absence alone.

---

## Output Contracts

### Canonical Entry (`canon_entry.v0`)

```json
{
  "event": "canon_entry.v0",
  "bucket_id": "sha256:...",
  "subject": { "kind": "report", "id": "hyperion.close_pack_ebitda" },
  "property_type": "depends_on",
  "canonical_value": { "kind": "feed", "id": "fdmee.actuals_load" },
  "policy_id": "legacy.decode.v0",
  "convergence": { "state": "converged", "source_count": 3, "claim_count": 4 },
  "explain": {
    "winner_claim_ids": ["sha256:...", "sha256:..."],
    "compatible_claim_ids": ["sha256:...", "sha256:..."],
    "resolution_kind": "corroborated"
  }
}
```

Resolution kinds: `single_source`, `corroborated`, `priority_break`, `liveness_fold`, `scale_inferred`.

When numeric scale inference is used, `explain.scale_inference` records
`canonical_scale:"dollars"` and sorted `{claim_id, factor}` entries for the
unknown-scale claims that were reconciled.

### Escalation (`escalation.v0`)

```json
{
  "event": "escalation.v0",
  "bucket_id": "sha256:...",
  "subject": { "kind": "mapping", "id": "adj.ebitda.rule.family" },
  "property_type": "semantic_label",
  "reason": "conflicted",
  "claim_ids": ["sha256:...", "sha256:..."],
  "candidate_values": [
    {"kind": "scalar", "value": "Adjusted EBITDA rule family"},
    {"kind": "scalar", "value": "EBITDA exception class"}
  ],
  "recommended_action": "review",
  "summary": "two incompatible semantic interpretations remain"
}
```

Escalation reasons: `conflicted`, `missing_corroboration`, `no_resolution_path`.
Recommended actions: `review`, `scan_more`, `fix_scanner`, `fix_policy`.

The candidate values above are shown as raw values for `--explicit`. By default,
each candidate value is replaced with a deterministic marker. Without
`DECODING_REDACTION_KEY`, markers are ordinal references such as
`{"redacted":true,"ref":"v1","scope":"ordinal"}`. Escalations are traversed in
emitted order and candidates in their emitted order; equal canonical JSON values
share a reference within that output set. Ordinals reveal only equality patterns
and the number of distinct values, and are not comparable across runs on
different inputs. With an operator-held `DECODING_REDACTION_KEY` of at least 16
bytes, markers instead use keyed HMAC-SHA256 and are stable across inputs for
that key. The key is never written to output, errors, witness records, or doctor
reports. An empty or short key is a typed `E_REDACTION_KEY_INVALID` refusal.

This is a breaking change from the former `candidate_values[].value.sha256`
marker: that field is gone. A repository-wide search found no consumer outside
decoding; callers should consume the new `ref`/`marker` plus `scope` fields.

### Convergence Report (`convergence.v0`)

```json
{
  "event": "convergence.v0",
  "policy_id": "legacy.decode.v0",
  "totals": {
    "buckets": 42, "converged": 31, "converging": 0,
    "single_source": 6, "conflicted": 5, "escalated": 5
  },
  "by_property_type": {},
  "by_source_kind": {},
  "top_escalations": []
}
```

---

## Archaeology Vocabulary

Phase 1 freezes a small, stable property vocabulary:

| Property type | Typical subjects | Meaning |
|---------------|------------------|---------|
| `exists` | all | Subject exists |
| `schema` | table, column, view | Structural definition |
| `constraint` | column, table | Not null, FK, check, uniqueness |
| `reads` | job, procedure, report, consumer | Reads from another subject |
| `writes` | job, procedure, feed | Writes to another subject |
| `depends_on` | report, mapping, artifact | Dependency edge |
| `used_by` | table, column, view, report | Downstream usage |
| `schedule` | job, feed | Cadence or trigger info |
| `valid_values` | column, mapping | Allowed values |
| `numeric_scalar` | fund, holding line, report line | Numeric amount with scale normalization |
| `semantic_label` | column, report line, mapping | Business meaning hint |
| `liveness` | all | Alive, dead, stale, unknown |
| `authoritative_for` | report, extract, consumer | Authoritative output hint |

---

## How decoding Compares

| Capability | decoding | Manual triage | Custom reconciliation script | MDM platform |
|------------|----------|---------------|------------------------------|-------------|
| Deterministic convergence | Same claims + policy = same output | Depends on the person | Depends on the code | Usually |
| Auditable resolution | Explanation payload per entry | Spreadsheet notes | You build it | Varies |
| Bounded escalation | Finite queue with reasons | Unbounded email threads | Error logs | Ticket system |
| Conservative liveness | Never overclaims death | Varies | Often overclaims | N/A |
| Policy-driven | Declarative JSON | Tribal knowledge | Hardcoded | Config-heavy |

**When to use decoding:**
- Converging conflicting legacy scan output into a canonical understanding
- Producing a bounded human review queue from ambiguous archaeology
- Building the first usable map of a legacy estate slice

**When decoding is not the right tool:**
- Direct observations (table existence, file inventory) — use the metadata catalog
- Entity resolution across naming variants — use `canon org`
- Broader financial claim cascade machinery beyond numeric-scalar convergence — deferred after Phase 1

---

## Installation

### Release Archives

Prebuilt archives are attached to GitHub releases. Each release publishes the Homebrew-ready per-target matrix:

- `decoding-vX.Y.Z-aarch64-apple-darwin.tar.gz`
- `decoding-vX.Y.Z-x86_64-apple-darwin.tar.gz`
- `decoding-vX.Y.Z-aarch64-unknown-linux-gnu.tar.gz`
- `decoding-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz`
- `decoding-vX.Y.Z-x86_64-pc-windows-msvc.zip`

Use `SHA256SUMS` to verify archive checksums. Releases also attach `SHA256SUMS.sig`, `SHA256SUMS.pem`, `sbom.cdx.json`, and `provenance.intoto.jsonl`.

### Homebrew

```bash
brew install cmdrvl/tap/decoding
```

### From Source

```bash
cargo build --release
./target/release/decoding --help
```

---

## CLI Reference

```
decoding archaeology <CLAIMS>... --policy <FILE> [OPTIONS]
decoding capabilities --json
decoding robot-docs guide
decoding doctor [health|capabilities|triage|robot-docs] [--json]
decoding --robot-triage
```

### Arguments

| Argument | Description |
|----------|-------------|
| `<CLAIMS>...` | One or more claim JSONL files |

### Flags

| Flag | Type | Default | Description |
|------|------|---------|-------------|
| `--policy <FILE>` | string | *(required)* | Archaeology decode policy JSON |
| `--out <FILE>` / `--output <FILE>` | string | stdout | Canon entry JSONL output (`--output` is the legacy alias) |
| `--escalations <FILE>` | string | *(none)* | Escalation JSONL output |
| `--convergence <FILE>` | string | *(none)* | Convergence report JSON output |
| `--json` | flag | `false` | JSON status messages on stderr |

### Managed Paths

`decoding` has no managed home or repo-local config, state, cache, receipt, log,
or lock path in the current inventory. It does not auto-create a local config
file. The canonical CMD+RVL root is still `~/.cmdrvl/`; if a future managed
path is added, its migration ledger and deprecation notices belong at
`~/.cmdrvl/migrations/applied.jsonl` and
`~/.cmdrvl/notices/deprecated-paths.jsonl`.

Current artifact routing is explicit:

- `canon_entry.v0` defaults to stdout unless `--out <FILE>` is supplied (`--output` remains an alias).
- `escalation.v0` is written only when `--escalations <FILE>` is supplied.
- `convergence.v0` is written only when `--convergence <FILE>` is supplied.
- The current inventory has no legacy decoding-managed paths to copy or
  deprecate.

### In-memory convergence

The Rust library builds for `wasm32-unknown-unknown` with
`default-features = false`. Call
`decoding::decoding_converge_bytes(claims_jsonl, policy_json)` with the claim
and policy bytes. It returns the same typed `convergence.v0` report as the CLI,
including source-ancestry deduplication. Serialize the result with
`serde_json`. Invalid claims or policies return a typed refusal. The
function uses only its supplied bytes.

### Doctor Mode

`decoding doctor` is a read-only diagnostic surface for operators and headless agents. It does not read claim files, policy files, output paths, stdin, or `.doctor/`, and it does not enter the archaeology resolver.

| Command | Output | Description |
|---------|--------|-------------|
| `decoding doctor [--json]` / `doctor health [--json]` | human or JSON | `cmdrvl.doctor.v1` health report |
| `decoding capabilities --json` | JSON | The canonical `operator.v1` contract |
| `decoding doctor capabilities --json` | JSON | `cmdrvl.doctor.v1` report embedding the operator contract |
| `decoding robot-docs guide` | human text | Deterministic operating notes for agents |
| `decoding doctor triage --json` | JSON | `cmdrvl.doctor.v1` prioritized next actions |
| `decoding --robot-triage` | JSON | Legacy alias for `doctor triage --json` |

`doctor --fix` is intentionally absent. Any mutation-capable doctor mode needs a separate detector, backup, inverse, fixture, and undo design.

### Exit Codes

| Code | Meaning |
|------|---------|
| `0` | No escalations — all claims converged or resolved |
| `1` | Escalations emitted — some claims could not be resolved |
| `2` | Refusal — invalid claim set, invalid policy, or contract violation |

---

## Refusal Boundary

Phase 1 keeps a hard split between invalid input and unresolved meaning.

**Refusal (exit 2):**

| Condition | Meaning |
|-----------|---------|
| Malformed JSONL | Can't parse the input |
| Missing required fields | Claim contract violated |
| Malformed `claim_id` | Content hash is invalid |
| Unknown `source.kind` | Unrecognized source type |
| Unknown `subject.kind` | Unrecognized subject type |
| Unknown `property_type` | Unrecognized property |
| Value shape mismatch | Value doesn't match the property contract |
| Unknown policy keys | Policy contains unrecognized configuration |

**Escalation (exit 1):**

| Condition | Meaning |
|-----------|---------|
| Conflicting propositions | Incompatible claims in the same bucket |
| Insufficient corroboration | Not enough sources to resolve |
| No resolution path | Policy has no declared path to resolution |

If the decoder accepts a claim into a bucket, it has already passed the validity gate.

---

## Scripting Examples

Basic archaeology run:

```bash
decoding archaeology claims/*.jsonl \
  --policy legacy.decode.v0.json \
  --output canon-map.jsonl \
  --escalations escalations.jsonl \
  --convergence convergence.json
```

Check exit code in CI:

```bash
decoding archaeology claims/*.jsonl --policy legacy.decode.v0.json > /dev/null 2>&1
echo $?  # 0 = clean, 1 = escalations, 2 = refused
```

Inspect escalations:

```bash
cat escalations.jsonl | jq 'select(.reason == "conflicted")'
```

Convergence summary:

```bash
cat convergence.json | jq '.totals'
```

Find all unresolved liveness claims:

```bash
cat escalations.jsonl | jq 'select(.property_type == "liveness")'
```

Full crucible-to-decoding pipeline:

```bash
crucible scan repo ./legacy-codebase --emit claims > claims/repo.jsonl
crucible scan db ./legacy-db --emit claims > claims/db.jsonl
decoding archaeology claims/*.jsonl \
  --policy legacy.decode.v0.json \
  --output canon-map.jsonl \
  --escalations escalations.jsonl \
  --convergence convergence.json
```

Handle refusals programmatically:

```bash
decoding archaeology claims/*.jsonl --policy legacy.decode.v0.json --json 2>status.json
if [ $? -eq 2 ]; then
  cat status.json  # refusal details
fi
```

---

## Troubleshooting

### Exit 2 on valid-looking claims

Claims are validated strictly against the frozen Phase 1 vocabulary. Check that `source.kind`, `subject.kind`, and `property_type` are all recognized values. The refusal message will name the first offending field.

### Everything escalates

If the first real slice produces mostly escalations, the vocabulary or policy surface may be too broad for the data. Check `convergence.json` — if `by_property_type` shows one property dominating escalations, tighten the policy or scan with more sources for that property.

### Bucket ID instability

If the same claims produce different `bucket_id` values across runs, canonical JSON normalization is broken. This is a stop-ship bug — fix `src/normalize.rs` before continuing.

### Edge properties collapsing

If two independent `depends_on` edges for the same subject land in the same bucket, the bucket key is not including `(value.kind, value.id)`. Check `src/bucket.rs` — edge properties must use the extended bucket key.

### Liveness overclaiming death

By design, `dead` should never auto-win from absence alone. If a subject is marked dead in the canonical map without strong executed evidence, the liveness fold logic in `src/compare.rs` needs review.

---

## Relationship to Other Tools

| Tool | Role | Relationship |
|------|------|-------------|
| **crucible** | Discovers evidence from legacy surfaces | Upstream — emits `claim.v0` that decoding consumes |
| **[canon](https://cmdrvl.com/tools/canon/)** ([GitHub](https://github.com/cmdrvl/canon)) | Resolves entity identifiers | Complementary — canon resolves *names*, decoding resolves *propositions* |
| **[shape](https://cmdrvl.com/tools/shape/)** / **[rvl](https://cmdrvl.com/tools/rvl/)** | Structural comparison and change explanation | Different domain — CSV reconciliation vs legacy archaeology |
| **metadata catalog** | Stores directly observed facts | Parallel — direct observations bypass decoding entirely |

---

## Limitations

| Limitation | Detail |
|------------|--------|
| **Archaeology mode only** | Phase 1 supports legacy-system archaeology. Document extraction mode is deferred. |
| **No mutation emission** | Produces canonical entries and escalations only. Does not write to production databases. |
| **No entity resolution** | Does not resolve entity identity. Use `canon org` for that. |
| **Frozen vocabulary** | Phase 1 freezes the property and subject vocabularies. Unknown types are refusal conditions. |
| **No model-assisted reasoning** | Resolution is purely deterministic. No LLM or ML in the loop. |

---

## Repo Structure

| Path | Role |
|------|------|
| `src/main.rs` | Thin binary entrypoint |
| `src/lib.rs` | Module root and shared library surface |
| `src/cli.rs` | Clap argument parsing, exit-code mapping |
| `src/contracts/claim.rs` | `claim.v0` parsing and validation |
| `src/contracts/vocabulary.rs` | Frozen Phase 1 enums (`SourceKind`, `SubjectKind`, `PropertyType`) |
| `src/contracts/canon_entry.rs` | `canon_entry.v0` output schema |
| `src/contracts/escalation.rs` | `escalation.v0` output schema |
| `src/contracts/convergence.rs` | `convergence.v0` report schema |
| `src/contracts/policy.rs` | `legacy.decode.v0` policy loader |
| `src/normalize.rs` | Canonical JSON, hashing, string normalization |
| `src/bucket.rs` | Logical bucket keys, grouping, bucket store |
| `src/compare.rs` | Property-aware comparator registry, liveness fold |
| `src/resolve.rs` | State machine, resolution decisions |
| `src/render.rs` | JSONL output rendering for canonical entries and escalations |
| `src/report.rs` | Convergence summary generation |
| `src/fixtures.rs` | Fixture path helpers for tests |
| `tests/fixture_loaders.rs` | Shared fixture loading integration tests |
| `tests/output_snapshots.rs` | Locked output snapshot tests |
| `tests/fixtures/` | Claim fixtures, policy fixtures, expected outputs |
| `.github/workflows/ci.yml` | Fast quality-gate CI (fmt + clippy + test) |
| `.github/workflows/release.yml` | Cargo.toml-triggered per-target release matrix with checksums, signing, SBOM, and provenance |
| `.github/workflows/smoke.yml` | CLI smoke tests with runtime metrics |
| `docs/PLAN_DECODING.md` | Full implementation spec |

---

## Contributing

If you are working in this repo:

1. Read [docs/PLAN_DECODING.md](./docs/PLAN_DECODING.md)
2. Read [AGENTS.md](./AGENTS.md)
3. Inspect ready work with `br ready`
4. Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and `ubs .`
5. Implement only behavior already specified in the plan

Current work should improve one of:

- contract fidelity
- bucket and comparator correctness
- test and fixture coverage
- documentation and release hygiene

---

## Roadmap

Current baseline:

- All Phase 1 modules implemented (contracts, bucketing, comparators, resolver, outputs)
- CI quality-gate workflow
- Per-target GitHub release archives and Homebrew formula
- CLI smoke tests
- 75+ tests with snapshot locking

Near-term:

- Run against first real Hyperion archaeology slice

Deferred by design:

- Document extraction mode
- Mutation emission for production databases
- Entity resolution (`canon org` owns this)
- Neo4j / data-fabric graph integration
- Model-assisted reasoning

---

## Source of Truth

If the README and the plan ever disagree, follow:

1. [docs/PLAN_DECODING.md](./docs/PLAN_DECODING.md)
2. [AGENTS.md](./AGENTS.md)
3. this README

---

## FAQ

### Why "decoding"?

Legacy systems encode knowledge in scattered, overlapping, sometimes contradictory forms. decoding is the process of converging that mess into something canonical and usable.

### How does decoding relate to crucible?

`crucible` discovers evidence. `decoding` converges only the subset of that evidence that is a claim-resolution problem. Directly observed metadata goes to the catalog, not through decoding.

### How does decoding relate to coverage and assess?

`decoding` settles per-claim corroboration and shared-origin ancestry (whether two sources genuinely provide independent observations). [`coverage`](https://github.com/cmdrvl/coverage) sits alongside it to measure population completeness (`k/N`, `$obs/$declared`) and sample adequacy (`n`, `n_eff`, ancestry-adjusted `n_indep` over origin IDs), and [`assess`](https://github.com/cmdrvl/assess) routes on the resulting bands into `PROCEED`, `PROCEED_WITH_RISK`, `ESCALATE`, or `BLOCK`.

### Why not just use the strongest signal?

Because "strongest" is often wrong. A code scan might show a dependency that was removed last month. A database scan might show a table that's technically alive but functionally dead. Conservative convergence with corroboration requirements catches these.

### What if everything escalates?

If the first real slice produces an unbounded escalation queue, the vocabulary or policy surface is too broad. Phase 1 is intentionally narrow to avoid this.

### Can I use this in CI/CD?

Yes. Exit codes (0/1/2) and JSONL output are designed for automation.

---

## Agent Surface

The embedded [operator.json](./operator.json) is the machine-readable command and safety contract.

| Surface | Command |
|---------|---------|
| Operator manifest | `decoding --describe` |
| Canonical stdout schema | `decoding --schema` |
| Capabilities | `decoding capabilities --json` |
| Operating guide | `decoding robot-docs guide` |
| Read-only triage | `decoding doctor triage --json` (`decoding --robot-triage` is a legacy alias) |

Discovery commands need no claim or policy files and write no artifacts. `--describe`
emits the embedded manifest byte for byte. Archaeology always emits canonical JSONL
on stdout; `--json` selects JSON **status on stderr**, including stable
`/refusal/code` and `/refusal/detail` fields. `E_CLAIM_INVALID` and
`E_POLICY_INVALID` require corrected inputs; `E_IO` identifies an operational error.
Decoding has no ambient witness recording and no `--no-witness` switch.

For the full toolchain guide, see the [Agent Operator Guide](https://github.com/cmdrvl/.github/blob/main/profile/AGENT_PROMPT.md).

---

## Spec

The full specification is [`docs/PLAN_DECODING.md`](./docs/PLAN_DECODING.md). This README covers everything needed to use the tool; the spec adds implementation details, edge-case definitions, test coverage requirements, and go/no-go checkpoints.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

---

## License

MIT

---

## Part of the CMD+RVL Open-Source Suite

- **Interactive offline demo & Claude Artifact prompt: [cmdrvl.com/tools/decoding/](https://cmdrvl.com/tools/decoding/)**
- **`canon`** ([demo](https://cmdrvl.com/tools/canon/) · [GitHub](https://github.com/cmdrvl/canon)) — resolve messy identifiers and entities against versioned local registries
- **`assess`** ([demo](https://cmdrvl.com/tools/assess/) · [GitHub](https://github.com/cmdrvl/assess)) — classify an evidence bundle into `PROCEED`, `PROCEED_WITH_RISK`, `ESCALATE`, or `BLOCK`
- **`benchmark`** ([demo](https://cmdrvl.com/tools/benchmark/) · [GitHub](https://github.com/cmdrvl/benchmark)) — score candidate extractions against gold assertions (`wrong_value` vs `missing`)
- **`verify`** ([demo](https://cmdrvl.com/tools/verify/) · [GitHub](https://github.com/cmdrvl/verify)) — evaluate declared constraints and ground quotes against pinned sources
- **`pack`** ([demo](https://cmdrvl.com/tools/pack/) · [GitHub](https://github.com/cmdrvl/pack)) — seal locks, reports, and profiles into an offline-verifiable evidence pack

**Pairing with hosted data & MCPs:** `decoding` reconciles conflicting multi-source claims locally. When reconciling against public filings, retained news, or warehouse lineage, pair it with [**Evidence MCP**](https://cmdrvl.com/tools/evidence/) (keyed source lineage), [**Receipts MCP**](https://cmdrvl.com/tools/receipts/) (free CMBS claim checks), and [**News MCP**](https://cmdrvl.com/tools/news/) (keyed retained CRE & data-center reporting).

Browse all 17 interactive CLI demos at **[cmdrvl.com/tools/](https://cmdrvl.com/tools/)**, embed browser verification with **[`@cmdrvl/web`](https://github.com/cmdrvl/web)**, or inspect the full open-source suite at **[github.com/cmdrvl](https://github.com/cmdrvl)**.

---

*`decoding` is part of the open-source toolchain from [CMD+RVL](https://cmdrvl.com) ([CLI demos](https://cmdrvl.com/tools/) · [MCP servers](https://cmdrvl.com/mcp-servers/) · [workshops & engagements](https://cmdrvl.com/packages/)). MIT-licensed. Contributions welcome from any practice or stack.*
