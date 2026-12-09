# decoding — Phase 1

## Operator contract

`operator.json` is executable operator.v1 documentation, validated with the pinned
spine-rules contract types. `decoding --describe` emits its embedded bytes unchanged;
its tool version must equal Cargo.toml. `--schema` emits the embedded JSON Schema for
each canon_entry.v0 stdout record. These flags require no domain inputs.
Top-level `capabilities --json` emits the same operator.v1 document as `--describe`.
`doctor capabilities --json` wraps that document in a `cmdrvl.doctor.v1` capabilities
report, while `robot-docs guide` is canonical and the old doctor forms remain aliases.

Archaeology stdout remains canonical JSONL. `--json` selects stderr status, with
`version` and stable `/refusal/code` and `/refusal/detail` fields for invalid claims
(`E_CLAIM_INVALID`) and invalid policies (`E_POLICY_INVALID`). Operational failures
use `/error/code` (`E_IO`) and `/error/detail`, exit 2, and never become escalations.
Usage failures remain clap diagnostics on stderr. No discovery path reads domain
inputs, invokes resolution, writes outputs, probes the network or records ambient
witness events. Witness recording is explicitly `not_applicable` in the manifest.

## Scoped claims and source dependence (bd-ou1)

Native probes reproduced two distinct problems: unrecognized context/ancestry
fields were silently discarded, and different representations of one document
earned independent corroboration through their artifact IDs. Scoped `claim.v0`
records therefore carry both `context` and `ancestry`; neither may appear alone.
Unknown claim/source/locator fields are refused rather than silently ignored.

`context` is a nonempty string-to-string map. All keys and values must be nonblank.
Its exact contents participate in bucket identity and appear unchanged in canonical
entries and escalations. No normalization or inference equates different contexts.
The producer owns the domain schema: BDC producers must bind accession, document,
amendment, as-of date, currency, unit, consolidation scope and subject grain before
submission. Different contexts and unscoped claims cannot corroborate one another.

`ancestry` has `status` (`known` or `unknown`) and `origin_source_ids` (unique,
nonblank strings). Known ancestry requires at least one origin. Unknown ancestry
earns zero independent-source credit. Within one bucket, known claims whose origin
sets overlap form a single dependence component, transitively. One derived claim
with several origins is still one component, not several votes. The source artifact
ID continues to identify the representation, not its independent origin. Conflicts
remain conflicts regardless of dependence or repeated agreeing representations.
These declarations are producer evidence, not decoder authentication of the source.

For liveness buckets with multiple candidate values, source-priority folding is only
allowed after at least two independent source components are present. Dependent
representations of one origin therefore cannot use priority to hide missing
corroboration.

Unscoped legacy claims retain artifact-ID counting. Scoped outputs use `source_count`
for the number of known independent origin components. Duplicate IDs and reordered
inputs retain the existing deterministic replay contract. Context and ancestry
declarations still require source-backed producer validation; arithmetic correctness
does not grant BDC financial acceptance.

### Release-aware conflict reporting

`source.release_id` is an optional nonblank string. Use a distinct claim ID
for each release observation. Release IDs participate in conflict classification
only. Context, subject, property, and edge target still determine which claims
are compared, and source credit follows the existing ancestry rules.

When incompatible claims from the same `(source.kind, source.scanner)` declare
different release IDs, the escalation carries `has_cross_release_drift: true`.
A bucket from one logical source uses the `cross_release_drift` reason and
reports the number of distinct releases involved in incompatible pairs. A
bucket with other logical sources keeps the `conflicted` reason. Neither form
reports release IDs or raw values in the summary. The convergence report counts
each affected bucket once in the optional `totals.buckets_with_cross_release_drift`
breakdown of `totals.conflicted`.

### Exact numeric contract

Numeric scalar amounts, absolute/relative tolerances, inference factors and inference
thresholds are decoded from the original JSON number tokens using arbitrary-precision
JSON and pinned `bigdecimal` 0.4.11. They never pass through f64. Equality is exact;
there is no implicit epsilon. Absolute tolerance is inclusive. Relative percent uses
`abs(a-b) * 100 <= max(abs(a),abs(b)) * percent`, without division or rounding.
Scale normalization uses exact integer powers of 1000. Outputs remain JSON numbers
and retain every significant digit; consumers must likewise avoid float decoding.

Resource limits refuse (exit 2), never round or truncate: number tokens at most 4096
bytes, at most 1024 significant digits, and normalized absolute scale at most 1024.
Normalization to declared units must also fit these limits. JSON strings are not
numeric scalar amounts or tolerance values. The legacy optional scale-inference
policy remains explicit and auditable; BDC acceptance must disable inference based
solely on matching a desired total and use source-supported units instead.

## One-line promise
**Turn ambiguous archaeology propositions into a deterministic canonical map
for one bounded legacy outcome slice.**

This repo is no longer planning the whole end-state decode universe as the
current implementation wedge. Phase 1 is intentionally narrow:

- archaeology mode only
- consume derived `claim.v0` from `crucible scan`
- converge claims into a canonical map
- emit escalations where ambiguity remains

Document extraction mode, entity resolution, and broader claim-resolution
surfaces are deferred.

---

## What Phase 1 is

Phase 1 is a deterministic convergence engine for legacy-system archaeology.

For the first Hyperion-style slices, `decoding` does not need to:

- canonicalize extracted financial rows
- resolve entity identity graphs
- talk to Neo4j
- drive twins
- mutate production databases

It needs to do one thing well:

**take messy claims from multiple legacy surfaces and produce the first usable,
auditable canonical understanding of the slice.**

That does NOT mean every scan fact should pass through `decoding`. Directly
observed metadata should land in the catalog first and bypass decode entirely.

---

## What Phase 1 is not

Phase 1 is NOT:

- document extraction decode
- mutation emission for production targets
- hot-path entity resolution
- a database
- a workflow engine
- a model-assisted reasoner

Those may return later. They are not part of the current build wedge.

---

## Direct observation vs decode

Phase 1 should keep a hard split between:

1. **Observed metadata**
   Facts directly recoverable from scans and normalized into the metadata
   catalog.
2. **Derived claims**
   Propositions that are ambiguous, inferential, or contradicted across
   sources.

`decoding` only owns the second category.

In other words, `decoding` consumes only the claim channel from the
two-channel Crucible scanner contract. It does not ingest catalog hydration
records.

Examples that should bypass `decoding`:

- table and column existence
- file inventory
- directly observed applications, jobs, reports, feeds, mappings, and
  consumers
- mechanically extractable lineage or dependency edges

Examples that should go through `decoding`:

- inferred `valid_values`
- `liveness` assessments
- `authoritative_for`
- semantic labels
- weak or conflicting dependency edges

---

## Target user story

An operator should be able to run:

```bash
decoding archaeology claims/*.jsonl \
  --policy legacy.decode.v0.json \
  --output canon-map.jsonl \
  --escalations escalations.jsonl \
  --convergence convergence.json
```

and receive:

- canonical entries for resolved archaeology subjects
- escalations for unresolved or conflicting subjects
- a convergence report showing what is settled and what still needs work

That is the Phase 1 bar.

---

## Phase 1 input contract

Phase 1 consumes the derived `claim.v0` contract emitted by `crucible` when
direct observation alone is not enough.

Required shape:

```json
{
  "event": "claim.v0",
  "claim_id": "sha256:...",
  "source": {
    "kind": "repo_scan",
    "scanner": "crucible.scan.repo@0.1.0",
    "artifact_id": "sha256:...",
    "locator": {
      "kind": "file_range",
      "value": "src/close_pack.py#L40-L65"
    }
  },
  "subject": {
    "kind": "report",
    "id": "hyperion.close_pack_ebitda"
  },
  "property_type": "depends_on",
  "value": {
    "kind": "feed",
    "id": "fdmee.actuals_load"
  },
  "confidence": 0.88
}
```

Rules:

- `claim_id` is content-addressed from normalized payload
- decoding trusts provenance, not narrative
- identical claims must replay identically
- unknown `source.kind` values are refusal conditions in Phase 1
- unknown `subject.kind` or `property_type` values are refusal conditions in
  Phase 1
- malformed JSON, malformed `claim_id`, or property/value shape mismatches are
  refusal conditions in Phase 1

### Refusal boundary

Phase 1 must keep a hard boundary between invalid input and unresolved meaning.

Refusal (`exit 2`) conditions:

- malformed JSONL
- missing required fields
- malformed `claim_id`
- unknown `source.kind`
- unknown `subject.kind`
- unknown `property_type`
- `value` shape that does not match the frozen property contract
- unknown policy keys

Escalation conditions:

- compatible contract, but conflicting propositions
- compatible contract, but insufficient corroboration
- compatible contract, but no declared policy path to resolution

If the decoder accepts a claim into a bucket, that claim has already passed the
Phase 1 validity gate.

The decoder should therefore be thought of as a convergence layer above the
catalog, not as the ingestion path for all scan output.

If a future implementation finds itself parsing table/file/resource/link
catalog records directly, the boundary has drifted and should be corrected.

---

## Core model

### Why the old archaeology model was too narrow

The earlier archaeology plan bucketed claims around
`(table, column, property_type)`. That is too SQL-centric for the first
Hyperion slices.

We need to reason about more than tables and columns:

- jobs
- reports
- feeds
- mappings
- downstream consumers
- artifacts on disk

So Phase 1 uses a more general bucket key:

```text
(subject.kind, subject.id, property_type)
```

This is still simple and deterministic, but it fits the real legacy surfaces
better.

### Edge-aware buckets

The simple bucket key works for singular or set-valued properties such as
`schema`, `valid_values`, or `liveness`. It is too coarse for edge properties
like `reads` or `depends_on`, where one subject can have many independent
targets.

Phase 1 therefore uses a logical bucket key:

```text
base bucket: (subject.kind, subject.id, property_type)
edge bucket: (subject.kind, subject.id, property_type, value.kind, value.id)
```

Edge bucket rules apply to:

- `reads`
- `writes`
- `depends_on`
- `used_by`
- `authoritative_for`

The rest stay on the base bucket key.

### Buckets

Each unique logical bucket key is a bucket.

Duplicate claim handling is deterministic:

- repeated identical `claim_id`s collapse to one logical claim before bucketing
- `convergence.claim_count` counts distinct claims after that collapse
- source-artifact distinct counting is computed from the surviving distinct
  claims
- explanation payloads never repeat the same `claim_id`

Claims pour into buckets from multiple sources. The bucket moves through a
small state machine:

```text
EMPTY -> SINGLE_SOURCE -> CONVERGING -> CONVERGED
                          |
                          v
                     CONFLICTED -> ESCALATED
```

### State meanings

| State | Meaning |
|-------|---------|
| `EMPTY` | no claim yet |
| `SINGLE_SOURCE` | one claim only |
| `CONVERGING` | multiple compatible claims |
| `CONVERGED` | enough evidence to publish canonical entry |
| `CONFLICTED` | incompatible claims exist |
| `ESCALATED` | conflict or ambiguity requires human review |

`bucket_id` must be computed from canonical JSON of the logical bucket key:

- base bucket object:
  `{"subject":{"kind":"...","id":"..."},"property_type":"..."}`
- edge bucket object:
  `{"subject":{"kind":"...","id":"..."},"property_type":"...","value":{"kind":"...","id":"..."}}`

The hash format is always `sha256:<64 lowercase hex>`.

---

## Phase 1 archaeology vocabulary

Phase 1 needs a small stable property vocabulary. Do not over-design it.

Initial property types:

| Property type | Typical subjects | Meaning |
|---------------|------------------|---------|
| `exists` | all | subject exists |
| `schema` | table, column, view | structural definition |
| `constraint` | column, table | not null, FK, check, uniqueness |
| `reads` | job, procedure, report, consumer | reads from another subject |
| `writes` | job, procedure, feed | writes to another subject |
| `depends_on` | report, mapping, artifact | dependency edge |
| `used_by` | table, column, view, report | downstream usage |
| `schedule` | job, feed | cadence or trigger info |
| `valid_values` | column, mapping | allowed values |
| `numeric_scalar` | fund, holding line, report line | numeric amount with scale normalization |
| `semantic_label` | column, report line, mapping | business meaning hint |
| `liveness` | all | alive, dead, stale, unknown |
| `authoritative_for` | report, extract, consumer | authoritative output hint |

This list may grow, but Phase 1 should freeze a versioned vocabulary before
code starts.

Frozen financial claim additions:

- `source.kind`: `sec_xbrl`, `dera`, `parser_extraction`, and
  `balance_sheet` are accepted alongside the archaeology scanner source kinds.
- `subject.kind`: `fund` and `holding_line` are accepted for financial-value
  adjudication.
- `numeric_scalar` values use
  `{"kind":"numeric_scalar","value":<number>,"scale":"count|dollars|thousands|millions|billions|unknown"}`.
  `scale` may be omitted when the claimant does not know the document unit.
  Compatibility and canonical output compare the value after scale
  normalization to dollars when scale is explicit. Unknown-scale claims do not
  resolve by assumption; they only converge when policy-gated scale inference
  finds a unique clean power-of-1000 factor against explicitly scaled monetary evidence.
  Counts compare only against other declared counts, using the configured numeric
  tolerance. Canonical counts keep `scale: "count"` and never enter scale inference.

### Value compatibility rules

Phase 1 needs a small property-aware comparator registry. Freeze the
compatibility rules before code starts:

| Property type | Compatible when |
|---------------|-----------------|
| `exists` | both claims are `true` |
| `schema` | normalized JSON deep-equal |
| `constraint` | normalized JSON deep-equal |
| `reads` | same subject ref |
| `writes` | same subject ref |
| `depends_on` | same subject ref |
| `used_by` | same subject ref |
| `schedule` | normalized JSON deep-equal |
| `valid_values` | same sorted set of strings |
| `numeric_scalar` | normalized numeric values are within configured absolute or relative tolerance |
| `semantic_label` | same normalized string |
| `liveness` | same state, or `alive` + `stale`, or `stale` + `unknown` |
| `authoritative_for` | same subject ref |

`alive` and `dead` conflict. `dead` should never auto-win from absence alone.

---

## Resolution rules

Phase 1 should stay conservative.

### Auto-resolve

These can resolve with little or no corroboration:

- `exists` from high-confidence structural scans
- `schema` from database metadata
- `constraint` from database metadata

### Need corroboration

These should normally require multiple compatible claims:

- `reads`
- `writes`
- `depends_on`
- `used_by`
- `schedule`
- `valid_values`
- `numeric_scalar`
- `semantic_label`
- `authoritative_for`

### Liveness

`liveness` is special:

- structural evidence alone is weak
- executed evidence is stronger
- absence of evidence is not death

Phase 1 should prefer `alive`, `stale`, or `unknown` and avoid overclaiming
that something is dead.

---

## Phase 1 output contracts

### `canon_entry.v0`

Resolved buckets emit canonical entries.

Required shape:

```json
{
  "event": "canon_entry.v0",
  "bucket_id": "sha256:...",
  "subject": {
    "kind": "report",
    "id": "hyperion.close_pack_ebitda"
  },
  "property_type": "depends_on",
  "canonical_value": {
    "kind": "feed",
    "id": "fdmee.actuals_load"
  },
  "policy_id": "legacy.decode.v0",
  "convergence": {
    "state": "converged",
    "source_count": 3,
    "claim_count": 4
  },
  "explain": {
    "winner_claim_ids": ["sha256:...", "sha256:..."],
    "compatible_claim_ids": ["sha256:...", "sha256:..."],
    "resolution_kind": "corroborated"
  }
}
```

Frozen field contract:

| Field | Type | Rules |
|-------|------|-------|
| `event` | string | exactly `canon_entry.v0` |
| `bucket_id` | string | `sha256:<64 lowercase hex>` of the logical bucket key |
| `subject.kind` | enum | same frozen vocabulary as input |
| `subject.id` | string | same normalized ID as input |
| `property_type` | enum | same frozen vocabulary as input |
| `canonical_value` | JSON | normalized value chosen by policy |
| `policy_id` | string | `legacy.decode.v0` for Phase 1 |
| `convergence.state` | enum | `single_source`, `converging`, `converged` |
| `convergence.source_count` | integer | number of distinct source artifacts contributing |
| `convergence.claim_count` | integer | total contributing claims |
| `explain.winner_claim_ids` | array | sorted winning claim IDs |
| `explain.compatible_claim_ids` | array | sorted compatible claim IDs included in support |
| `explain.resolution_kind` | enum | `single_source`, `corroborated`, `priority_break`, `liveness_fold`, `scale_inferred` |

The explanation payload should stay structured. Free-text commentary can wait.
When `resolution_kind` is `scale_inferred`, `explain` also carries
`scale_inference` with `canonical_scale:"dollars"` and sorted
`inferred_factors` entries of `{claim_id, factor}` for each unknown-scale claim
that required inference. Other resolution kinds omit this field.

### `escalation.v0`

Unresolved or conflicting buckets emit escalations.

Required shape:

```json
{
  "event": "escalation.v0",
  "bucket_id": "sha256:...",
  "subject": {
    "kind": "mapping",
    "id": "adj.ebitda.rule.family"
  },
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

Frozen field contract:

| Field | Type | Rules |
|-------|------|-------|
| `event` | string | exactly `escalation.v0` |
| `bucket_id` | string | same bucket hash used for canonical entries |
| `subject.kind` | enum | same frozen vocabulary as input |
| `subject.id` | string | same normalized ID as input |
| `property_type` | enum | same frozen vocabulary as input |
| `reason` | enum | `conflicted`, `cross_release_drift`, `missing_corroboration`, `no_resolution_path` |
| `has_cross_release_drift` | optional boolean | True when incompatible claims from one logical source carry distinct release IDs |
| `claim_ids` | array | sorted claim IDs in the bucket |
| `candidate_values` | array | normalized candidate values under review; each entry is either `{"kind":"scalar","value":...}` or a subject ref object |
| `recommended_action` | enum | `review`, `scan_more`, `fix_scanner`, `fix_policy` |
| `summary` | string | short human-readable one-line explanation |

Escalation candidate values are redacted unless `--explicit` is selected. The
candidate discriminator is retained while only its payload is replaced: scalar
values use `{"kind":"scalar","value":{"redacted":true,"ref":"v1","scope":"ordinal"}}`,
and subject refs use `{"kind":"consumer","id":{"redacted":true,"ref":"v2","scope":"ordinal"}}`.
`kind` is always one of the frozen vocabulary names and carries no caller data.
The default marker is `{"redacted":true,"ref":"v1","scope":"ordinal"}` (then
`v2`, `v3`, ...), assigned by first appearance in escalation output order and
candidate emission order. Equality uses canonical JSON, so equal values share a
reference within one output set. Ordinals reveal only equality patterns and the
number of distinct values, not the values, and are not comparable across runs on
different inputs. With an operator-held `DECODING_REDACTION_KEY` of at least 16
bytes, the marker is instead `hmac-sha256:<hex>` over the canonical JSON using
HMAC-SHA256 and `scope:"key"`, in the same `value` or `id` payload position.
Empty or short keys refuse with `E_REDACTION_KEY_INVALID`; key material is never
emitted in output, errors, witness records, or doctor reports. `--explicit`
continues to emit the original scalar values and subject-reference IDs.

This replaces the former `candidate_values[].value.sha256` field. No consumer
outside this repository was found in the workspace search; downstream callers
must migrate to the `ref`/`marker` and `scope` fields.

Escalations are the bounded review queue. If a bucket cannot produce one of
the above reasons, the reason model is still underspecified.

### `convergence.v0`

Phase 1 also emits one report summarizing:

- bucket counts by state
- top conflicted subjects
- marginal value by source class
- unresolved areas by surface

At minimum the convergence report must contain:

```json
{
  "event": "convergence.v0",
  "policy_id": "legacy.decode.v0",
  "totals": {
    "buckets": 0,
    "converged": 0,
    "converging": 0,
    "single_source": 0,
    "conflicted": 0,
    "escalated": 0
  },
  "by_property_type": {},
  "by_source_kind": {},
  "top_escalations": []
}
```

### `legacy.decode.v0.json`

Phase 1 also needs a frozen minimal policy contract:

```json
{
  "policy_id": "legacy.decode.v0",
  "auto_resolve": ["exists", "schema", "constraint"],
  "min_corroboration": {
    "reads": 2,
    "writes": 2,
    "depends_on": 2,
    "used_by": 2,
    "schedule": 2,
    "valid_values": 2,
    "numeric_scalar": 2,
    "semantic_label": 2,
    "authoritative_for": 2
  },
  "source_priority": {
    "liveness": ["db_scan", "file_scan", "repo_scan"],
    "numeric_scalar": ["sec_xbrl", "dera", "balance_sheet", "parser_extraction"]
  },
  "numeric_tolerance": {
    "numeric_scalar": {
      "relative_percent": 0.01,
      "absolute": 1000000
    }
  },
  "numeric_scale_inference": {
    "factors": [1000, 1000000, 1000000000],
    "max_relative_after": 0.01
  }
}
```

Phase 1 policy should remain declarative and small. If the engine needs
property-specific code beyond the comparator registry, numeric tolerance, and
liveness fold, the policy surface is too ambitious. Numeric `absolute`
tolerance is measured after scale normalization to dollars. Numeric
`relative_percent` is a percent value, so `0.01` means one basis point.
`numeric_scale_inference` is optional and disabled when omitted. When enabled,
factors must be clean powers of 1000 greater than 1. `max_relative_after` is a
unitless relative error threshold after applying the candidate factor. If more
than one configured factor matches, or no explicitly scaled claim anchors the
bucket, the bucket remains unresolved instead of assuming dollars.

---

## CLI

Phase 1 should ship a narrow CLI:

```text
decoding archaeology <CLAIMS>... --policy <FILE> [OPTIONS]

Arguments:
  <CLAIMS>...              Claim JSONL files

Options:
  --policy <FILE>          Archaeology decode policy
  --out <FILE>             Canon entry JSONL output (`--output` remains an alias)
  --escalations <FILE>     Escalation JSONL output
  --convergence <FILE>     Convergence report JSON output
  --json                   JSON status messages
```

Exit codes:

- `0` no escalations
- `1` escalations emitted
- `2` refusal / invalid claim set / invalid policy

Do not ship a broader CLI in Phase 1.

The only accepted diagnostic exception is read-only doctor mode:

```text
decoding doctor [--json]
decoding doctor health [--json]              (legacy alias)
decoding doctor capabilities [--json]        (legacy alias)
decoding doctor triage --json
decoding doctor robot-docs [guide]           (legacy alias)
decoding robot-docs guide
decoding --robot-triage                       (legacy alias)
```

Doctor mode is not part of the archaeology domain surface. It must return
before claim loading, policy loading, bucketing, resolution, and artifact
writing. It must not parse catalog records, read derived claim files, write
`.doctor/`, or offer `doctor --fix`.

### Config footprint

The current code inventory has no decoding-managed home or repo-local config,
state, cache, receipt, log, or lock path. `canon_entry.v0` defaults to stdout,
and `--out` (`--output` remains an alias), `--escalations`, and `--convergence` write only to explicit
operator-supplied paths.

The canonical CMD+RVL root remains `~/.cmdrvl/` for any future managed path.
Migration and deprecation records belong under:

- `~/.cmdrvl/migrations/applied.jsonl`
- `~/.cmdrvl/notices/deprecated-paths.jsonl`

No first-run copy is required for this version because there are no legacy
decoding-managed paths in the inventory.

---

## Build order

1. **Freeze archaeology vocabulary**
   Finalize `subject.kind`, `property_type`, and the normalized claim schema.

2. **Bucket state machine**
   Insert claims deterministically and drive state transitions.

3. **Convergence tracker**
   Count sources, detect compatible vs conflicting claims, and generate
   convergence summaries.

4. **Archaeology policy engine**
   Encode the conservative resolution rules for structural, behavioral, and
   semantic properties.

5. **`canon_entry.v0` / `escalation.v0` outputs**
   Emit stable JSONL outputs with explanation payloads.

6. **Convergence report**
   Show what settled, what conflicted, and where the next scan should focus.

That is enough for Phase 1.

---

## Test strategy

Phase 1 does not need a massive gold-set system to start. It needs strong
determinism and fixture coverage.

Required test layers:

1. synthetic bucket transition tests
2. conflicting claim fixtures
3. replay determinism tests
4. mixed-source archaeology fixtures
5. explanation payload snapshots

If archaeology decode proves valuable on the first real slices, we can promote
repeating fixtures into a larger regression harness later.

---

## Phase 1 implementation checklist

Decoding is Phase 1 implementation-ready when this checklist is concrete enough
to code without reopening the model:

1. **Contract module**
   - input claim parser
   - frozen enum for `source.kind`
   - frozen enums for `subject.kind` and `property_type`
   - bucket-id builder
   - normalized value helpers

2. **Bucket store**
   - deterministic grouping by the logical bucket key
   - claim ordering by canonical claim ID
   - source-artifact distinct counting

3. **Comparator registry**
   - one comparator per frozen property type
   - compatibility tests for every comparator
   - liveness fold logic isolated and explicit

4. **Policy loader**
   - parse `legacy.decode.v0.json`
   - refuse unknown policy keys in Phase 1
   - wire `auto_resolve`, `min_corroboration`, and `source_priority`

5. **State machine + resolver**
   - drive bucket states
   - choose canonical value or escalation
   - emit structured explanation payloads

6. **Output writers**
   - `canon_entry.v0` JSONL
   - `escalation.v0` JSONL
   - `convergence.v0` JSON

7. **Determinism and fixture tests**
   - replay-identical input test
   - mixed-source archaeology fixture
   - conflicted bucket fixture
   - invalid-contract refusal fixture

Phase 1 coding should start only after the comparator registry and minimal
policy contract are frozen.

---

## Implementation notes

### Implementation scope

| Component | Source | LOC estimate |
|-----------|--------|-------------|
| CLI surface | `clap` derive + custom validation | ~200-400 |
| Claim contract parser / normalizer | Custom | ~500-800 |
| Bucket key / hashing layer | Custom | ~200-400 |
| Bucket store and ordering | Custom | ~400-700 |
| Comparator registry | Custom | ~300-600 |
| Resolver + state machine | Custom | ~500-900 |
| Policy loader / validator | Custom | ~200-400 |
| Output writers (`canon_entry`, `escalation`, `convergence`) | Custom | ~300-600 |
| Fixture harness and snapshots | Custom | ~300-600 |
| **Total** | | **~2.9-5.4K lines of Rust** |

This is intentionally small. If the Phase 1 implementation starts pulling in a
database, graph runtime, or model workflow substrate, the plan has drifted.

### Swarm-safe module map

The implementation should converge on a file layout that keeps contract,
resolution, and reporting work from colliding constantly.

Recommended module ownership:

| Path | Responsibility |
|------|----------------|
| `src/cli.rs` | Clap surface, exit-code mapping, file loading orchestration |
| `src/contracts/{mod,claim,canon_entry,escalation,convergence,policy}.rs` | Wire contracts, serde schemas, contract validation |
| `src/normalize.rs` | Canonical JSON, string normalization, sorted-set helpers, hash helpers |
| `src/bucket.rs` | Logical bucket keys, edge/base bucket construction, bucket grouping |
| `src/compare.rs` | Property-aware comparator registry |
| `src/resolve.rs` | State machine and resolution decisions |
| `src/report.rs` | Convergence summary generation |
| `tests/contracts/*.rs` | Parse/refusal and schema tests |
| `tests/fixtures/*.rs` | Mixed-source archaeology fixtures |
| `tests/snapshots/*.rs` | Explanation and output snapshots |

The exact filenames can vary slightly, but v0 should preserve this separation.

### Candidate crates

| Need | Crate | Notes |
|------|-------|-------|
| CLI | `clap` | derive-based CLI surface |
| JSON parsing | `serde`, `serde_json` | contracts, policy, outputs |
| Content hashing | `sha2` | `claim_id` and `bucket_id` helpers |
| Deterministic map ordering | `indexmap` or `BTreeMap` | preserve stable rendering where needed |
| Snapshot assertions | `insta` | explanation/output snapshots |

Avoid pulling in graph databases, workflow engines, or heavy rule frameworks in
Phase 1. The resolver is small enough to keep explicit.

### Implementation standards

Phase 1 should follow the same standards as the other spine primitives:

- `#![forbid(unsafe_code)]`
- clap derive CLI
- MIT license
- CI gate of `fmt -> clippy -> test`
- cross-platform release builds
- deterministic artifact rendering for every output format

### Release infra

Minimum release/CI surface for v0:

1. GitHub Actions or equivalent running:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test`
2. One fixture corpus checked into the repo and run on every PR.
3. Snapshot tests for structured explanation payloads.
4. A release workflow that builds tagged binaries for the supported platforms.
5. A smoke test that runs the CLI on fixture claims and verifies stable output
   artifacts.

Phase 1 does not need perf benchmarking infrastructure, but it does need
deterministic release confidence.

### Release process

Before each release:

1. Run the quality gate locally.
2. Verify fixture outputs and explanation snapshots intentionally changed, if
   at all.
3. Bump the crate version semver appropriately.
4. Ensure `Cargo.lock` is current.
5. Tag and publish only after the fixture corpus passes cleanly on CI.

---

## Deferred after Phase 1

These are explicitly parked:

- document extraction mode
- mutation emission for target databases
- entity resolution
- `canon org` hot-path integration
- Neo4j / data-fabric graph queries
- extraction-mode gold set infrastructure
- broader cascade machinery for financial claim resolution

Phase 1 should not carry these abstractions.

---

## Relationship to `crucible`

`crucible` discovers evidence. `decoding` converges only the subset of that
evidence that is actually a claim-resolution problem.

```text
legacy estate
  -> crucible scan
  -> metadata catalog / lineage / inventory
  -> derived claim.v0 where needed
  -> decoding archaeology
  -> canon_entry.v0 + escalation.v0 + convergence.v0
```

For the first Hyperion slices, that is the entire product surface of
`decoding`.

---

## Hyperion slice #1 readiness

Decoding Phase 1 is implementation-ready when all of the following are true:

- `claim.v0` is frozen with stable subject and property vocabularies
- archaeology CLI scope is fixed
- canonical entry and escalation outputs are fixed
- a conservative default policy exists
- determinism and fixture tests can be written without open design questions

Decoding Phase 1 is functionally successful when one real legacy slice can be
fed from `crucible scan` into `decoding` and produce:

- a useful first canonical map
- a bounded human review queue
- clear next-scan guidance

That is enough to start the manual replacement loop.

---

## Initial success criteria

`decoding` is credible for Phase 1 when all of the following are true:

- The same input claim set and policy file always produce byte-for-byte stable
  `canon_entry.v0`, `escalation.v0`, and `convergence.v0` outputs.
- Malformed or unknown claims fail fast at the refusal boundary instead of
  leaking into escalation handling.
- Edge properties such as `depends_on` and `reads` retain independent targets
  without collapsing into one bucket.
- One real archaeology slice produces a useful canonical map plus a bounded
  review queue.
- The fixture corpus can catch regressions in bucket identity, comparator
  behavior, and explanation payloads.

## Test coverage

The test strategy should be implemented as named suites, not informal good
intentions.

- **Contract suite:** parse valid `claim.v0`, reject malformed or unknown
  contract shapes, validate policy loading and refusal behavior.
- **Bucket suite:** verify base vs edge bucket identity, bucket hashing, claim
  ordering, and source-artifact distinct counting.
- **Comparator suite:** one focused corpus per property type, including
  compatibility and incompatibility cases.
- **Resolver suite:** state-transition fixtures for `single_source`,
  `converging`, `converged`, `conflicted`, and `escalated`.
- **Snapshot suite:** stable snapshots for `canon_entry.v0`,
  `escalation.v0`, and `convergence.v0`.
- **Real-slice suite:** one bounded legacy archaeology fixture representative
  of the first Hyperion-style slice.

Coverage goals for v0:

- every frozen `property_type` exercised by at least one comparator test
- every refusal condition exercised by at least one contract test
- every `resolution_kind` exercised by at least one resolver fixture
- every `escalation.reason` exercised by at least one resolver fixture

## Go / no-go checkpoints

- If edge properties are still collapsing under the bucket store, stop and fix
  bucket identity before adding more vocabulary.
- If malformed claims can reach the resolver, stop and fix the refusal boundary
  before adding more policy behavior.
- If explanation payloads are unstable across identical reruns, stop and fix
  normalization before widening the fixture corpus.
- If the first real slice produces an unbounded escalation queue, stop and
  tighten the vocabulary/policy surface before adding more property types.
