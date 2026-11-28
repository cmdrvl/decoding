# decoding 0.6.0 (draft)

These notes record only behavior exercised during the 0.5.0-to-main release
comparison. This is a local release-preparation draft; no tag or release was
created as part of this comparison.

## Operator and doctor surfaces

- JSON doctor responses use the `cmdrvl.doctor.v1` contract. The 0.5.0 binary
  already emitted this schema for the tested health, capabilities, and triage
  commands, so those existing health and triage bytes did not change in this
  comparison.
- `doctor capabilities --json` now includes an additive `core_command` report
  describing the archaeology command, input/output contracts, policy contract,
  claim-feature limits, and exit meanings. Existing doctor fields remain
  present.
- The operator contract remains `operator.v1`. Its two `--explicit`
  descriptions now state that default output preserves each fixed candidate
  kind and redacts only a scalar value or reference id.

## Redaction

- Default output preserves each fixed candidate discriminator kind and redacts
  only the scalar value or subject-reference id. Ordinal markers are
  deterministic (`v1`, `v2`, ...); keyed mode uses the existing HMAC-SHA256
  marker convention.
- In the mixed-source escalation fixture, the default and keyed outputs changed
  the reference candidate from a `scalar`/`value` candidate to its
  `consumer`/`id` shape while retaining the same redaction marker. No raw
  candidate value or id appeared in the tested default or keyed output.
- `--explicit` output was byte-identical to 0.5.0 for the tested fixture and
  remains the raw-value surface.

## Compatibility checks performed

- The released Intel macOS 0.5.0 archive passed its published `SHA256SUMS`
  check before comparison.
- The paired command matrix covered 22 introspection/help/doctor/robot
  commands, 11 archaeology invocations (including JSON, explicit, keyed,
  invalid-input, and invalid-policy cases), and 10 output-file variants.
- All 11 archaeology invocations had identical exit codes, stdout, and stderr.
  Canonical and convergence files were identical in all 10 output-file
  variants. Six variants changed only their escalation file: default and keyed
  redaction through both output aliases, with and without status JSON.
- The three differing introspection cases were `--describe`,
  `capabilities --json`, and `doctor capabilities --json`; they differed only
  by the bd-aoq additive doctor field and the bd-n68 redaction description.
- The forced unhealthy doctor check continued to exit 1. Invalid claim and
  policy checks continued to exit 2. No ambient witness lines or files were
  produced by the tested archaeology runs.
