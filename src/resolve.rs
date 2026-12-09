//! Resolver engine: drives bucket state transitions and produces decision records.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::bucket::Bucket;
use crate::compare::{
    Compatibility, compare, compare_with_numeric_policy, infer_unknown_scale_factor,
};
use crate::contracts::canon_entry::{
    CanonEntry, ConvergenceState, ConvergenceStateKind, Explanation, InferredScaleFactor,
    ResolutionKind, ScaleInferenceExplanation,
};
use crate::contracts::claim::ClaimSource;
use crate::contracts::escalation::{
    CandidateValue, Escalation, EscalationReason, RecommendedAction, ScalarCandidateKind,
    ScalarCandidateValue,
};
use crate::contracts::policy::Policy;
use crate::contracts::vocabulary::{
    NumericScalarValue, NumericScale, PropertyType, SourceKind, ValueRef,
};
use crate::normalize::{canonical_json, normalize_string, sorted_set};
use crate::numeric::ExactDecimal;
use bigdecimal::BigDecimal;
use serde::Deserialize;
use serde_json::{Value, json};

/// The decision produced for a single bucket after resolution.
#[derive(Debug)]
pub enum Decision {
    /// Bucket resolved to a canonical entry.
    Resolved(ResolvedDecision),
    /// Bucket escalated for human review.
    Escalated(EscalatedDecision),
}

/// Resolver output for a canonicalized bucket, including source-kind metadata for reporting.
#[derive(Debug)]
pub struct ResolvedDecision {
    pub entry: CanonEntry,
    pub source_kinds: Vec<SourceKind>,
}

/// Resolver output for an escalated bucket, including source-kind metadata for reporting.
#[derive(Debug)]
pub struct EscalatedDecision {
    pub escalation: Escalation,
    pub source_kinds: Vec<SourceKind>,
}

/// Resolve a single bucket against the policy. Returns a decision record.
pub fn resolve_bucket(bucket: &Bucket, policy: &Policy) -> Decision {
    if bucket.claims.is_empty() {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::NoResolutionPath,
                Vec::new(),
                RecommendedAction::FixPolicy,
                "bucket contained no surviving claims".to_string(),
            ),
            source_kinds: Vec::new(),
        });
    }

    let property_type = bucket.key.property_type();
    let groups = candidate_groups(bucket, property_type, policy);

    if let Some((reason, drifting_release_count)) = bucket_conflict(bucket, property_type, policy) {
        let summary = if reason == EscalationReason::CrossReleaseDrift {
            format!("incompatible values across {drifting_release_count} releases of one source")
        } else {
            format!("{} incompatible candidate values remain", groups.len())
        };
        let mut escalation = build_escalation(
            bucket,
            reason,
            build_candidate_values(property_type, &groups),
            recommended_action_for_conflict(policy, property_type),
            summary,
        );
        escalation.has_cross_release_drift = (drifting_release_count > 0).then_some(true);
        return Decision::Escalated(EscalatedDecision {
            escalation,
            source_kinds: source_kinds(bucket),
        });
    }

    if property_type == PropertyType::Liveness {
        return resolve_liveness(bucket, policy, &groups);
    }

    resolve_non_liveness(bucket, policy, property_type, &groups)
}

#[derive(Debug, Clone)]
struct CandidateGroup {
    canonical_key: String,
    canonical_value: serde_json::Value,
    display_value: serde_json::Value,
    display_key: String,
    claim_ids: Vec<String>,
    source_artifact_ids: BTreeSet<String>,
    source_kinds: Vec<SourceKind>,
    raw_values: Vec<serde_json::Value>,
    raw_claim_values: Vec<RawClaimValue>,
    selection_rank: usize,
    selection_claim_id: String,
    resolvable: bool,
    scale_inference: Option<ScaleInferenceExplanation>,
}

impl CandidateGroup {
    fn source_count(&self) -> usize {
        self.source_artifact_ids.len()
    }
}

#[derive(Debug, Clone)]
struct RawClaimValue {
    claim_id: String,
    value: serde_json::Value,
}

const MIN_LIVENESS_CORROBORATION: usize = 2;

fn resolve_liveness(bucket: &Bucket, policy: &Policy, groups: &[CandidateGroup]) -> Decision {
    if groups.is_empty() {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::NoResolutionPath,
                Vec::new(),
                RecommendedAction::FixPolicy,
                "policy does not define a resolution path for liveness".to_string(),
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    if groups.len() == 1 {
        let chosen = &groups[0];
        if is_dead_value(&chosen.canonical_value)
            && bucket.source_artifact_count() < MIN_LIVENESS_CORROBORATION
        {
            return Decision::Escalated(EscalatedDecision {
                escalation: build_escalation(
                    bucket,
                    EscalationReason::MissingCorroboration,
                    build_candidate_values(PropertyType::Liveness, groups),
                    RecommendedAction::ScanMore,
                    format!(
                        "need at least {MIN_LIVENESS_CORROBORATION} corroborating sources, found {}",
                        bucket.source_artifact_count()
                    ),
                ),
                source_kinds: source_kinds(bucket),
            });
        }

        let (state, resolution_kind) = if bucket.claim_count() == 1
            || (bucket.key.context().is_some() && bucket.source_artifact_count() < 2)
        {
            (
                ConvergenceStateKind::SingleSource,
                ResolutionKind::SingleSource,
            )
        } else {
            (
                ConvergenceStateKind::Converged,
                ResolutionKind::Corroborated,
            )
        };

        return Decision::Resolved(ResolvedDecision {
            entry: build_canon_entry(
                bucket,
                policy,
                chosen.canonical_value.clone(),
                CanonEntryResolution {
                    state,
                    winner_claim_ids: chosen.claim_ids.clone(),
                    compatible_claim_ids: claim_ids(bucket),
                    resolution_kind,
                    scale_inference: None,
                },
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    let Some(source_priority) = policy.source_priority_for(PropertyType::Liveness) else {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::NoResolutionPath,
                build_candidate_values(PropertyType::Liveness, groups),
                RecommendedAction::FixPolicy,
                "policy does not define a resolution path for liveness".to_string(),
            ),
            source_kinds: source_kinds(bucket),
        });
    };

    let source_count = bucket.source_artifact_count();
    if source_count < MIN_LIVENESS_CORROBORATION {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::MissingCorroboration,
                build_candidate_values(PropertyType::Liveness, groups),
                RecommendedAction::ScanMore,
                format!(
                    "need at least {MIN_LIVENESS_CORROBORATION} corroborating sources, found {source_count}"
                ),
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    let chosen = select_group_by_source_priority(groups, source_priority);
    let resolution_kind = if source_priority_break_applied(groups, chosen, source_priority) {
        ResolutionKind::PriorityBreak
    } else {
        ResolutionKind::LivenessFold
    };

    Decision::Resolved(ResolvedDecision {
        entry: build_canon_entry(
            bucket,
            policy,
            chosen.canonical_value.clone(),
            CanonEntryResolution {
                state: ConvergenceStateKind::Converging,
                winner_claim_ids: chosen.claim_ids.clone(),
                compatible_claim_ids: claim_ids(bucket),
                resolution_kind,
                scale_inference: None,
            },
        ),
        source_kinds: source_kinds(bucket),
    })
}

fn resolve_non_liveness(
    bucket: &Bucket,
    policy: &Policy,
    property_type: PropertyType,
    groups: &[CandidateGroup],
) -> Decision {
    if groups.len() != 1 {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::NoResolutionPath,
                build_candidate_values(property_type, groups),
                RecommendedAction::FixPolicy,
                format!(
                    "policy does not define a resolution path for {}",
                    property_type_name(property_type)
                ),
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    let chosen = &groups[0];

    if property_type == PropertyType::NumericScalar && !chosen.resolvable {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::NoResolutionPath,
                build_candidate_values(property_type, groups),
                RecommendedAction::ScanMore,
                "numeric_scalar scale is unknown and no explicit scale anchor was available"
                    .to_string(),
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    if policy.auto_resolves(property_type) {
        let (state, resolution_kind) = if bucket.claim_count() == 1 {
            (
                ConvergenceStateKind::SingleSource,
                ResolutionKind::SingleSource,
            )
        } else {
            (
                ConvergenceStateKind::Converged,
                ResolutionKind::Corroborated,
            )
        };

        return Decision::Resolved(ResolvedDecision {
            entry: build_canon_entry(
                bucket,
                policy,
                chosen.canonical_value.clone(),
                CanonEntryResolution {
                    state,
                    winner_claim_ids: chosen.claim_ids.clone(),
                    compatible_claim_ids: claim_ids(bucket),
                    resolution_kind,
                    scale_inference: None,
                },
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    let Some(threshold) = policy.corroboration_threshold(property_type) else {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::NoResolutionPath,
                build_candidate_values(property_type, groups),
                RecommendedAction::FixPolicy,
                format!(
                    "policy does not define a resolution path for {}",
                    property_type_name(property_type)
                ),
            ),
            source_kinds: source_kinds(bucket),
        });
    };

    if bucket.source_artifact_count() < threshold {
        return Decision::Escalated(EscalatedDecision {
            escalation: build_escalation(
                bucket,
                EscalationReason::MissingCorroboration,
                build_candidate_values(property_type, groups),
                RecommendedAction::ScanMore,
                format!(
                    "need at least {threshold} corroborating sources, found {}",
                    bucket.source_artifact_count()
                ),
            ),
            source_kinds: source_kinds(bucket),
        });
    }

    let (state, resolution_kind) = if chosen.scale_inference.is_some() {
        (
            ConvergenceStateKind::Converged,
            ResolutionKind::ScaleInferred,
        )
    } else if bucket.claim_count() == 1
        || (bucket.key.context().is_some() && bucket.source_artifact_count() < 2)
    {
        (
            ConvergenceStateKind::SingleSource,
            ResolutionKind::SingleSource,
        )
    } else {
        (
            ConvergenceStateKind::Converged,
            ResolutionKind::Corroborated,
        )
    };

    Decision::Resolved(ResolvedDecision {
        entry: build_canon_entry(
            bucket,
            policy,
            chosen.canonical_value.clone(),
            CanonEntryResolution {
                state,
                winner_claim_ids: chosen.claim_ids.clone(),
                compatible_claim_ids: claim_ids(bucket),
                resolution_kind,
                scale_inference: chosen.scale_inference.clone(),
            },
        ),
        source_kinds: source_kinds(bucket),
    })
}

struct CanonEntryResolution {
    state: ConvergenceStateKind,
    winner_claim_ids: Vec<String>,
    compatible_claim_ids: Vec<String>,
    resolution_kind: ResolutionKind,
    scale_inference: Option<ScaleInferenceExplanation>,
}

fn build_canon_entry(
    bucket: &Bucket,
    policy: &Policy,
    canonical_value: serde_json::Value,
    resolution: CanonEntryResolution,
) -> CanonEntry {
    CanonEntry {
        context: bucket.key.context().clone(),
        event: "canon_entry.v0".to_string(),
        bucket_id: bucket.bucket_id.clone(),
        subject: bucket.key.subject().clone(),
        property_type: bucket.key.property_type(),
        canonical_value,
        policy_id: policy.policy_id.clone(),
        convergence: ConvergenceState {
            state: resolution.state,
            source_count: bucket.source_artifact_count(),
            claim_count: bucket.claim_count(),
        },
        explain: Explanation {
            winner_claim_ids: resolution.winner_claim_ids,
            compatible_claim_ids: resolution.compatible_claim_ids,
            resolution_kind: resolution.resolution_kind,
            scale_inference: resolution.scale_inference,
        },
    }
}

fn build_escalation(
    bucket: &Bucket,
    reason: EscalationReason,
    candidate_values: Vec<CandidateValue>,
    recommended_action: RecommendedAction,
    summary: String,
) -> Escalation {
    Escalation {
        context: bucket.key.context().clone(),
        event: "escalation.v0".to_string(),
        bucket_id: bucket.bucket_id.clone(),
        subject: bucket.key.subject().clone(),
        property_type: bucket.key.property_type(),
        reason,
        claim_ids: claim_ids(bucket),
        candidate_values,
        recommended_action,
        summary,
        has_cross_release_drift: None,
    }
}

fn claim_ids(bucket: &Bucket) -> Vec<String> {
    bucket
        .claims
        .iter()
        .map(|claim| claim.claim_id.clone())
        .collect()
}

fn source_kinds(bucket: &Bucket) -> Vec<SourceKind> {
    let mut source_kinds = bucket
        .claims
        .iter()
        .map(|claim| claim.source.kind)
        .collect::<Vec<_>>();
    source_kinds.sort_by_key(|kind| source_kind_name(*kind));
    source_kinds.dedup();
    source_kinds
}

fn candidate_groups(
    bucket: &Bucket,
    property_type: PropertyType,
    policy: &Policy,
) -> Vec<CandidateGroup> {
    if property_type == PropertyType::NumericScalar {
        return numeric_candidate_groups(bucket, policy);
    }

    let mut groups = BTreeMap::<String, CandidateGroup>::new();

    for claim in &bucket.claims {
        let canonical_value = canonical_output_value(property_type, &claim.value)
            .unwrap_or_else(|| canonicalize_json_value(&claim.value));
        let display_value = display_output_value(property_type, &claim.value)
            .unwrap_or_else(|| canonical_value.clone());
        let canonical_key = canonical_json(&canonical_value);
        let display_key = canonical_json(&display_value);

        match groups.get_mut(&canonical_key) {
            Some(group) => {
                group.claim_ids.push(claim.claim_id.clone());
                group
                    .source_artifact_ids
                    .insert(claim.source.artifact_id.clone());
                group.source_kinds.push(claim.source.kind);
                if display_key < group.display_key {
                    group.display_key = display_key;
                    group.display_value = display_value;
                }
                group.raw_values.push(claim.value.clone());
                group.raw_claim_values.push(RawClaimValue {
                    claim_id: claim.claim_id.clone(),
                    value: claim.value.clone(),
                });
            }
            None => {
                let mut source_artifact_ids = BTreeSet::new();
                source_artifact_ids.insert(claim.source.artifact_id.clone());
                groups.insert(
                    canonical_key.clone(),
                    CandidateGroup {
                        canonical_key,
                        canonical_value,
                        display_value,
                        display_key,
                        claim_ids: vec![claim.claim_id.clone()],
                        source_artifact_ids,
                        source_kinds: vec![claim.source.kind],
                        raw_values: vec![claim.value.clone()],
                        raw_claim_values: vec![RawClaimValue {
                            claim_id: claim.claim_id.clone(),
                            value: claim.value.clone(),
                        }],
                        selection_rank: usize::MAX,
                        selection_claim_id: claim.claim_id.clone(),
                        resolvable: true,
                        scale_inference: None,
                    },
                );
            }
        }
    }

    let mut groups = groups.into_values().collect::<Vec<_>>();
    for group in &mut groups {
        group.claim_ids.sort_unstable();
    }
    groups
}

fn numeric_candidate_groups(bucket: &Bucket, policy: &Policy) -> Vec<CandidateGroup> {
    let mut groups = Vec::<CandidateGroup>::new();
    let tolerance = policy.numeric_tolerance_for(PropertyType::NumericScalar);
    let scale_inference_policy = policy.numeric_scale_inference();
    let source_priority = policy.source_priority_for(PropertyType::NumericScalar);

    for claim in &bucket.claims {
        let canonical_value = numeric_scalar_output_value(&claim.value, false);
        let display_value = canonical_value.clone().unwrap_or_else(|| {
            numeric_scalar_output_value(&claim.value, true)
                .unwrap_or_else(|| canonicalize_json_value(&claim.value))
        });
        let can_resolve_claim = canonical_value.is_some();
        let canonical_value = canonical_value.unwrap_or_else(|| display_value.clone());
        let canonical_key = canonical_json(&canonical_value);
        let display_key = canonical_json(&display_value);
        let selection_rank = numeric_selection_rank(claim.source.kind, source_priority);

        if let Some(group) = groups.iter_mut().find(|group| {
            group.raw_values.iter().all(|group_value| {
                compare_with_numeric_policy(
                    PropertyType::NumericScalar,
                    &claim.value,
                    group_value,
                    tolerance,
                    scale_inference_policy,
                ) == Compatibility::Compatible
            })
        }) {
            group.claim_ids.push(claim.claim_id.clone());
            group
                .source_artifact_ids
                .insert(claim.source.artifact_id.clone());
            group.source_kinds.push(claim.source.kind);
            group.raw_values.push(claim.value.clone());
            group.raw_claim_values.push(RawClaimValue {
                claim_id: claim.claim_id.clone(),
                value: claim.value.clone(),
            });

            if display_key < group.display_key {
                group.display_key = display_key.clone();
                group.display_value = display_value.clone();
            }

            let claim_selection_key = numeric_claim_selection_key(selection_rank, &claim.claim_id);
            let group_selection_key =
                numeric_claim_selection_key(group.selection_rank, &group.selection_claim_id);

            if can_resolve_claim && (!group.resolvable || claim_selection_key < group_selection_key)
            {
                group.canonical_key = canonical_key;
                group.canonical_value = canonical_value;
                group.selection_rank = selection_rank;
                group.selection_claim_id = claim.claim_id.clone();
                group.resolvable = true;
            } else if !group.resolvable && canonical_key < group.canonical_key {
                group.canonical_key = canonical_key;
                group.canonical_value = canonical_value;
            }
        } else {
            let mut source_artifact_ids = BTreeSet::new();
            source_artifact_ids.insert(claim.source.artifact_id.clone());
            groups.push(CandidateGroup {
                canonical_key,
                canonical_value,
                display_value,
                display_key,
                claim_ids: vec![claim.claim_id.clone()],
                source_artifact_ids,
                source_kinds: vec![claim.source.kind],
                raw_values: vec![claim.value.clone()],
                raw_claim_values: vec![RawClaimValue {
                    claim_id: claim.claim_id.clone(),
                    value: claim.value.clone(),
                }],
                selection_rank,
                selection_claim_id: claim.claim_id.clone(),
                resolvable: can_resolve_claim,
                scale_inference: None,
            });
        }
    }

    for group in &mut groups {
        group.claim_ids.sort_unstable();
        if group.resolvable {
            group.scale_inference = numeric_scale_inference_explanation(group, policy);
        }
    }
    groups.sort_by(|left, right| left.canonical_key.cmp(&right.canonical_key));
    groups
}

fn numeric_scale_inference_explanation(
    group: &CandidateGroup,
    policy: &Policy,
) -> Option<ScaleInferenceExplanation> {
    let target_amount = numeric_output_amount(&group.canonical_value)?;
    let tolerance = policy.numeric_tolerance_for(PropertyType::NumericScalar);
    let scale_inference = policy.numeric_scale_inference();

    let mut inferred_factors = group
        .raw_claim_values
        .iter()
        .filter_map(|raw_claim| {
            let numeric: NumericScalarValue =
                serde_json::from_value(raw_claim.value.clone()).ok()?;
            if numeric.scale_factor().is_some() {
                return None;
            }

            infer_unknown_scale_factor(&numeric.value.0, &target_amount, tolerance, scale_inference)
                .map(|factor| InferredScaleFactor {
                    claim_id: raw_claim.claim_id.clone(),
                    factor,
                })
        })
        .collect::<Vec<_>>();

    if inferred_factors.is_empty() {
        return None;
    }

    inferred_factors.sort_by(|left, right| left.claim_id.cmp(&right.claim_id));

    Some(ScaleInferenceExplanation {
        canonical_scale: "dollars".to_string(),
        inferred_factors,
    })
}

fn numeric_selection_rank(
    source_kind: SourceKind,
    source_priority: Option<&[SourceKind]>,
) -> usize {
    source_priority
        .and_then(|source_priority| {
            source_priority
                .iter()
                .position(|candidate| *candidate == source_kind)
        })
        .unwrap_or(usize::MAX)
}

fn numeric_claim_selection_key(rank: usize, claim_id: &str) -> (usize, &str) {
    (rank, claim_id)
}

fn build_candidate_values(
    property_type: PropertyType,
    groups: &[CandidateGroup],
) -> Vec<CandidateValue> {
    groups
        .iter()
        .map(|group| candidate_value(property_type, &group.display_value))
        .collect()
}

fn candidate_value(property_type: PropertyType, value: &serde_json::Value) -> CandidateValue {
    if property_type.is_edge() {
        match serde_json::from_value::<ValueRef>(value.clone()) {
            Ok(value_ref) => CandidateValue::Ref(value_ref),
            Err(_) => CandidateValue::Scalar(ScalarCandidateValue {
                kind: ScalarCandidateKind::Scalar,
                value: value.clone(),
            }),
        }
    } else {
        CandidateValue::Scalar(ScalarCandidateValue {
            kind: ScalarCandidateKind::Scalar,
            value: value.clone(),
        })
    }
}

fn bucket_conflict(
    bucket: &Bucket,
    property_type: PropertyType,
    policy: &Policy,
) -> Option<(EscalationReason, usize)> {
    let can_detect_drift = bucket
        .claims
        .iter()
        .filter(|claim| claim.source.release_id.is_some())
        .take(2)
        .count()
        == 2;
    let mut incompatible = false;
    let mut drifting_releases = BTreeSet::new();
    for (index, left) in bucket.claims.iter().enumerate() {
        for right in bucket.claims.iter().skip(index + 1) {
            let compatibility = if property_type == PropertyType::NumericScalar {
                compare_with_numeric_policy(
                    property_type,
                    &left.value,
                    &right.value,
                    policy.numeric_tolerance_for(property_type),
                    policy.numeric_scale_inference(),
                )
            } else {
                compare(property_type, &left.value, &right.value)
            };

            if compatibility == Compatibility::Incompatible {
                if !can_detect_drift {
                    return Some((EscalationReason::Conflicted, 0));
                }
                incompatible = true;
                if same_logical_source(&left.source, &right.source)
                    && let (Some(left_release), Some(right_release)) =
                        (&left.source.release_id, &right.source.release_id)
                    && left_release != right_release
                {
                    drifting_releases.extend([left_release, right_release]);
                }
            }
        }
    }

    if !incompatible {
        return None;
    }
    let pure_drift = !drifting_releases.is_empty()
        && bucket
            .claims
            .iter()
            .all(|claim| same_logical_source(&claim.source, &bucket.claims[0].source));
    let reason = if pure_drift {
        EscalationReason::CrossReleaseDrift
    } else {
        EscalationReason::Conflicted
    };
    Some((reason, drifting_releases.len()))
}

fn same_logical_source(left: &ClaimSource, right: &ClaimSource) -> bool {
    left.kind == right.kind && left.scanner == right.scanner
}

fn select_group_by_source_priority<'a>(
    groups: &'a [CandidateGroup],
    source_priority: &[SourceKind],
) -> &'a CandidateGroup {
    let mut best = &groups[0];

    for group in groups.iter().skip(1) {
        if compare_group_priority(group, best, source_priority) == Ordering::Less {
            best = group;
        }
    }

    best
}

fn compare_group_priority(
    left: &CandidateGroup,
    right: &CandidateGroup,
    source_priority: &[SourceKind],
) -> Ordering {
    let left_rank = best_source_rank(left, source_priority);
    let right_rank = best_source_rank(right, source_priority);

    match left_rank.cmp(&right_rank) {
        Ordering::Equal => match right.source_count().cmp(&left.source_count()) {
            Ordering::Equal => match right.claim_ids.len().cmp(&left.claim_ids.len()) {
                Ordering::Equal => left.canonical_key.cmp(&right.canonical_key),
                other => other,
            },
            other => other,
        },
        other => other,
    }
}

fn best_source_rank(group: &CandidateGroup, source_priority: &[SourceKind]) -> usize {
    group
        .source_kinds
        .iter()
        .map(|kind| {
            source_priority
                .iter()
                .position(|candidate| candidate == kind)
                .unwrap_or(source_priority.len() + 1)
        })
        .min()
        .unwrap_or(source_priority.len() + 1)
}

fn source_priority_break_applied(
    groups: &[CandidateGroup],
    chosen: &CandidateGroup,
    source_priority: &[SourceKind],
) -> bool {
    let Some(best_without_priority) = select_group_without_source_priority(groups) else {
        return false;
    };

    best_source_rank(chosen, source_priority)
        < best_source_rank(best_without_priority, source_priority)
        && chosen.canonical_key != best_without_priority.canonical_key
}

fn select_group_without_source_priority(groups: &[CandidateGroup]) -> Option<&CandidateGroup> {
    let mut best = groups.first()?;

    for group in groups.iter().skip(1) {
        if compare_group_without_source_priority(group, best) == Ordering::Less {
            best = group;
        }
    }

    Some(best)
}

fn compare_group_without_source_priority(
    left: &CandidateGroup,
    right: &CandidateGroup,
) -> Ordering {
    match right.source_count().cmp(&left.source_count()) {
        Ordering::Equal => match right.claim_ids.len().cmp(&left.claim_ids.len()) {
            Ordering::Equal => left.canonical_key.cmp(&right.canonical_key),
            other => other,
        },
        other => other,
    }
}

fn canonical_output_value(
    property_type: PropertyType,
    value: &serde_json::Value,
) -> Option<serde_json::Value> {
    match property_type {
        PropertyType::Exists => value.as_bool().map(serde_json::Value::Bool),
        PropertyType::Schema | PropertyType::Constraint | PropertyType::Schedule => {
            Some(canonicalize_json_value(value))
        }
        PropertyType::Reads
        | PropertyType::Writes
        | PropertyType::DependsOn
        | PropertyType::UsedBy
        | PropertyType::AuthoritativeFor => serde_json::from_value::<ValueRef>(value.clone())
            .ok()
            .and_then(|value_ref| serde_json::to_value(value_ref).ok()),
        PropertyType::ValidValues => parse_string_set(value).map(|values| json!(values)),
        PropertyType::NumericScalar => numeric_scalar_output_value(value, false),
        PropertyType::SemanticLabel | PropertyType::Liveness => {
            parse_scalar_string(value).map(|scalar| json!(normalize_string(&scalar)))
        }
    }
}

fn display_output_value(
    property_type: PropertyType,
    value: &serde_json::Value,
) -> Option<serde_json::Value> {
    match property_type {
        PropertyType::Exists => value.as_bool().map(serde_json::Value::Bool),
        PropertyType::Schema | PropertyType::Constraint | PropertyType::Schedule => {
            Some(canonicalize_json_value(value))
        }
        PropertyType::Reads
        | PropertyType::Writes
        | PropertyType::DependsOn
        | PropertyType::UsedBy
        | PropertyType::AuthoritativeFor => serde_json::from_value::<ValueRef>(value.clone())
            .ok()
            .and_then(|value_ref| serde_json::to_value(value_ref).ok()),
        PropertyType::ValidValues => parse_string_set(value).map(|values| json!(values)),
        PropertyType::NumericScalar => numeric_scalar_output_value(value, false),
        PropertyType::SemanticLabel => parse_scalar_string(value)
            .map(|scalar| serde_json::Value::String(scalar.trim().to_string())),
        PropertyType::Liveness => {
            parse_scalar_string(value).map(|scalar| json!(normalize_string(&scalar)))
        }
    }
}

fn canonicalize_json_value(value: &serde_json::Value) -> serde_json::Value {
    match serde_json::from_str(&canonical_json(value)) {
        Ok(canonical) => canonical,
        Err(_) => value.clone(),
    }
}

fn parse_scalar_string(value: &serde_json::Value) -> Option<String> {
    let scalar: ScalarStringValue = serde_json::from_value(value.clone()).ok()?;
    if scalar.kind != "scalar" {
        return None;
    }

    Some(scalar.value)
}

fn parse_string_set(value: &serde_json::Value) -> Option<Vec<String>> {
    let string_set: StringSetValue = serde_json::from_value(value.clone()).ok()?;
    if string_set.kind != "string_set" {
        return None;
    }

    Some(sorted_set(&string_set.values))
}

fn numeric_scalar_output_value(value: &Value, allow_unknown: bool) -> Option<Value> {
    let numeric: NumericScalarValue = serde_json::from_value(value.clone()).ok()?;
    if !numeric.is_valid_kind() {
        return None;
    }

    if numeric.scale == Some(NumericScale::Count) {
        return numeric_output_value_from_amount(numeric.value.0, "count");
    }
    match numeric.normalized_amount() {
        Some(amount) => numeric_output_value_from_amount(amount, "dollars"),
        None if allow_unknown => numeric_output_value_from_amount(numeric.value.0, "unknown"),
        None => None,
    }
}

fn numeric_output_value_from_amount(amount: BigDecimal, scale: &str) -> Option<serde_json::Value> {
    let amount = serde_json::to_value(ExactDecimal(amount)).ok()?;
    let mut output = serde_json::Map::new();
    output.insert(
        "kind".to_string(),
        Value::String("numeric_scalar".to_string()),
    );
    output.insert("scale".to_string(), Value::String(scale.to_string()));
    output.insert("value".to_string(), amount);

    Some(Value::Object(output))
}

fn numeric_output_amount(value: &serde_json::Value) -> Option<BigDecimal> {
    let numeric: NumericScalarValue = serde_json::from_value(value.clone()).ok()?;
    if !numeric.is_valid_kind() {
        return None;
    }

    numeric.normalized_amount()
}

fn is_dead_value(value: &serde_json::Value) -> bool {
    matches!(value, serde_json::Value::String(state) if state == "dead")
}

fn recommended_action_for_conflict(
    policy: &Policy,
    property_type: PropertyType,
) -> RecommendedAction {
    if policy.auto_resolves(property_type) {
        RecommendedAction::FixScanner
    } else if property_type == PropertyType::Liveness {
        RecommendedAction::ScanMore
    } else {
        RecommendedAction::Review
    }
}

fn property_type_name(property_type: PropertyType) -> &'static str {
    match property_type {
        PropertyType::Exists => "exists",
        PropertyType::Schema => "schema",
        PropertyType::Constraint => "constraint",
        PropertyType::Reads => "reads",
        PropertyType::Writes => "writes",
        PropertyType::DependsOn => "depends_on",
        PropertyType::UsedBy => "used_by",
        PropertyType::Schedule => "schedule",
        PropertyType::ValidValues => "valid_values",
        PropertyType::NumericScalar => "numeric_scalar",
        PropertyType::SemanticLabel => "semantic_label",
        PropertyType::Liveness => "liveness",
        PropertyType::AuthoritativeFor => "authoritative_for",
    }
}

fn source_kind_name(source_kind: SourceKind) -> &'static str {
    match source_kind {
        SourceKind::RepoScan => "repo_scan",
        SourceKind::DbScan => "db_scan",
        SourceKind::FileScan => "file_scan",
        SourceKind::SecXbrl => "sec_xbrl",
        SourceKind::Dera => "dera",
        SourceKind::ParserExtraction => "parser_extraction",
        SourceKind::BalanceSheet => "balance_sheet",
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScalarStringValue {
    kind: String,
    value: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StringSetValue {
    kind: String,
    values: Vec<String>,
}

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;
    use serde_json::json;

    use super::Decision;
    use crate::bucket::BucketStore;
    use crate::contracts::canon_entry::{ConvergenceStateKind, ResolutionKind};
    use crate::contracts::claim::parse_claim;
    use crate::contracts::escalation::{
        CandidateValue, EscalationReason, RecommendedAction, ScalarCandidateKind,
        ScalarCandidateValue,
    };
    use crate::contracts::policy::Policy;
    use crate::contracts::vocabulary::{PropertyType, SubjectKind, SubjectRef};
    use crate::fixtures::{load_claim_fixture, load_policy_fixture};
    use crate::resolve::resolve_bucket;

    #[test]
    fn resolves_single_source_auto_resolve_bucket() {
        let mut store = BucketStore::default();
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:abababababababababababababababababababababababababababababababab","source":{"kind":"db_scan","scanner":"crucible.scan.db@0.1.0","artifact_id":"sha256:1616161616161616161616161616161616161616161616161616161616161616","locator":{"kind":"table_row","value":"ops.report_catalog#hyperion.close_pack_ebitda"}},"subject":{"kind":"report","id":"hyperion.close_pack_ebitda"},"property_type":"exists","value":true,"confidence":0.99}"#).unwrap(),
        );

        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = store.buckets.values().next().unwrap();

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Resolved(_)));

        if let Decision::Resolved(decision) = decision {
            let entry = decision.entry;
            assert_eq!(entry.property_type, PropertyType::Exists);
            assert_eq!(entry.canonical_value, json!(true));
            assert_eq!(entry.convergence.state, ConvergenceStateKind::SingleSource);
            assert_eq!(entry.explain.resolution_kind, ResolutionKind::SingleSource);
            assert_eq!(
                entry.explain.winner_claim_ids,
                vec![
                    "sha256:abababababababababababababababababababababababababababababababab"
                        .to_string(),
                ]
            );
            assert_eq!(
                entry.explain.compatible_claim_ids,
                entry.explain.winner_claim_ids
            );
        }
    }

    #[test]
    fn resolves_corroborated_edge_bucket_from_fixture() {
        let store = mixed_source_store();
        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = fixture_bucket(
            &store,
            "hyperion.close_pack_ebitda",
            PropertyType::DependsOn,
        );

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Resolved(_)));

        if let Decision::Resolved(decision) = decision {
            let entry = decision.entry;
            assert_eq!(entry.subject.kind, SubjectKind::Report);
            assert_eq!(
                entry.canonical_value,
                json!({"kind":"feed","id":"fdmee.actuals_load"})
            );
            assert_eq!(entry.convergence.state, ConvergenceStateKind::Converged);
            assert_eq!(entry.convergence.source_count, 3);
            assert_eq!(entry.convergence.claim_count, 3);
            assert_eq!(entry.explain.resolution_kind, ResolutionKind::Corroborated);
            assert_eq!(
                entry.explain.winner_claim_ids,
                vec![
                    "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                        .to_string(),
                    "sha256:2222222222222222222222222222222222222222222222222222222222222222"
                        .to_string(),
                    "sha256:3333333333333333333333333333333333333333333333333333333333333333"
                        .to_string(),
                ]
            );
            assert_eq!(
                entry.explain.compatible_claim_ids,
                entry.explain.winner_claim_ids
            );
        }
    }

    #[test]
    fn resolves_compatible_liveness_with_fold() {
        let store = mixed_source_store();
        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = fixture_bucket(&store, "fdmee.actuals_load", PropertyType::Liveness);

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Resolved(_)));

        if let Decision::Resolved(decision) = decision {
            let entry = decision.entry;
            assert_eq!(entry.subject.kind, SubjectKind::Feed);
            assert_eq!(entry.canonical_value, json!("alive"));
            assert_eq!(entry.convergence.state, ConvergenceStateKind::Converging);
            assert_eq!(entry.convergence.source_count, 3);
            assert_eq!(entry.convergence.claim_count, 3);
            assert_eq!(entry.explain.resolution_kind, ResolutionKind::LivenessFold);
            assert_eq!(
                entry.explain.winner_claim_ids,
                vec![
                    "sha256:4444444444444444444444444444444444444444444444444444444444444444"
                        .to_string(),
                    "sha256:6666666666666666666666666666666666666666666666666666666666666666"
                        .to_string(),
                ]
            );
            assert_eq!(
                entry.explain.compatible_claim_ids,
                vec![
                    "sha256:4444444444444444444444444444444444444444444444444444444444444444"
                        .to_string(),
                    "sha256:5555555555555555555555555555555555555555555555555555555555555555"
                        .to_string(),
                    "sha256:6666666666666666666666666666666666666666666666666666666666666666"
                        .to_string(),
                ]
            );
        }
    }

    #[test]
    fn resolves_liveness_with_priority_break_when_source_priority_decides_winner() {
        let mut store = BucketStore::default();
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:1111111111111111111111111111111111111111111111111111111111111111","source":{"kind":"db_scan","scanner":"crucible.scan.db@0.1.0","artifact_id":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","locator":{"kind":"table_row","value":"ops.feed_registry#fdmee.actuals_load"}},"subject":{"kind":"feed","id":"fdmee.actuals_load"},"property_type":"liveness","value":{"kind":"scalar","value":"stale"},"confidence":0.91}"#).unwrap(),
        );
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:2222222222222222222222222222222222222222222222222222222222222222","source":{"kind":"repo_scan","scanner":"crucible.scan.repo@0.1.0","artifact_id":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","locator":{"kind":"file_range","value":"jobs/feed_refresh.py#L44-L91"}},"subject":{"kind":"feed","id":"fdmee.actuals_load"},"property_type":"liveness","value":{"kind":"scalar","value":"alive"},"confidence":0.79}"#).unwrap(),
        );

        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = store.buckets.values().next().unwrap();

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Resolved(_)));

        if let Decision::Resolved(decision) = decision {
            let entry = decision.entry;
            assert_eq!(entry.canonical_value, json!("stale"));
            assert_eq!(entry.convergence.state, ConvergenceStateKind::Converging);
            assert_eq!(entry.explain.resolution_kind, ResolutionKind::PriorityBreak);
            assert_eq!(
                entry.explain.winner_claim_ids,
                vec![
                    "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                        .to_string(),
                ]
            );
            assert_eq!(
                entry.explain.compatible_claim_ids,
                vec![
                    "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                        .to_string(),
                    "sha256:2222222222222222222222222222222222222222222222222222222222222222"
                        .to_string(),
                ]
            );
        }
    }

    #[test]
    fn resolves_tolerant_numeric_scalar_from_fixture() {
        let store = mixed_source_store();
        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = fixture_bucket(&store, "ares.2026_q1", PropertyType::NumericScalar);

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Resolved(_)));

        if let Decision::Resolved(decision) = decision {
            let entry = decision.entry;
            assert_eq!(entry.subject.kind, SubjectKind::Fund);
            assert_eq!(
                entry.canonical_value,
                json!({
                    "kind": "numeric_scalar",
                    "scale": "dollars",
                    "value": 29499300000.0
                })
            );
            assert_eq!(entry.convergence.state, ConvergenceStateKind::Converged);
            assert_eq!(entry.convergence.source_count, 3);
            assert_eq!(entry.convergence.claim_count, 3);
            assert_eq!(entry.explain.resolution_kind, ResolutionKind::Corroborated);
            assert_eq!(
                entry.explain.winner_claim_ids,
                vec![
                    "sha256:9999999999999999999999999999999999999999999999999999999999999999"
                        .to_string(),
                    "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                        .to_string(),
                    "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                        .to_string(),
                ]
            );
            assert_eq!(
                entry.explain.compatible_claim_ids,
                entry.explain.winner_claim_ids
            );
        }
    }

    #[test]
    fn resolves_unknown_numeric_scalar_scale_by_inference() {
        let mut store = BucketStore::default();
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:1111111111111111111111111111111111111111111111111111111111111111","source":{"kind":"sec_xbrl","scanner":"crucible.scan.sec_xbrl@0.1.0","artifact_id":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","locator":{"kind":"fact","value":"ares.2026_q1#investments_at_fair_value"}},"subject":{"kind":"fund","id":"ares.2026_q1"},"property_type":"numeric_scalar","value":{"kind":"numeric_scalar","value":29499300000.0,"scale":"dollars"},"confidence":0.99}"#).unwrap(),
        );
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:2222222222222222222222222222222222222222222222222222222222222222","source":{"kind":"parser_extraction","scanner":"cmdrvl.soi.parser@0.1.0","artifact_id":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","locator":{"kind":"table_cell","value":"ares.2026_q1#total_investments_fair_value"}},"subject":{"kind":"fund","id":"ares.2026_q1"},"property_type":"numeric_scalar","value":{"kind":"numeric_scalar","value":29499.0},"confidence":0.82}"#).unwrap(),
        );

        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = store.buckets.values().next().unwrap();

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Resolved(_)));

        if let Decision::Resolved(decision) = decision {
            let entry = decision.entry;
            assert_eq!(
                entry.canonical_value,
                json!({
                    "kind": "numeric_scalar",
                    "scale": "dollars",
                    "value": 29499300000.0
                })
            );
            assert_eq!(entry.explain.resolution_kind, ResolutionKind::ScaleInferred);
            let scale_inference = entry.explain.scale_inference.unwrap();
            assert_eq!(scale_inference.canonical_scale, "dollars");
            assert_eq!(scale_inference.inferred_factors.len(), 1);
            assert_eq!(
                scale_inference.inferred_factors[0].claim_id,
                "sha256:2222222222222222222222222222222222222222222222222222222222222222"
            );
            assert_eq!(
                scale_inference.inferred_factors[0].factor,
                1_000_000u32.into()
            );
        }
    }

    #[test]
    fn escalates_unknown_numeric_scalar_without_explicit_anchor() {
        let mut store = BucketStore::default();
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:1111111111111111111111111111111111111111111111111111111111111111","source":{"kind":"parser_extraction","scanner":"cmdrvl.soi.parser@0.1.0","artifact_id":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","locator":{"kind":"table_cell","value":"ares.2026_q1#total_investments_fair_value"}},"subject":{"kind":"fund","id":"ares.2026_q1"},"property_type":"numeric_scalar","value":{"kind":"numeric_scalar","value":29499.0,"scale":"unknown"},"confidence":0.82}"#).unwrap(),
        );
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:2222222222222222222222222222222222222222222222222222222222222222","source":{"kind":"balance_sheet","scanner":"cmdrvl.soi.balance_sheet@0.1.0","artifact_id":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","locator":{"kind":"line_item","value":"ares.2026_q1#investments_at_fair_value"}},"subject":{"kind":"fund","id":"ares.2026_q1"},"property_type":"numeric_scalar","value":{"kind":"numeric_scalar","value":29499.0},"confidence":0.76}"#).unwrap(),
        );

        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = store.buckets.values().next().unwrap();

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Escalated(_)));

        if let Decision::Escalated(decision) = decision {
            let escalation = decision.escalation;
            assert_eq!(escalation.reason, EscalationReason::NoResolutionPath);
            assert_eq!(escalation.recommended_action, RecommendedAction::ScanMore);
            assert_eq!(
                escalation.summary,
                "numeric_scalar scale is unknown and no explicit scale anchor was available"
            );
        }
    }

    #[test]
    fn escalates_conflicted_numeric_scalar_outside_tolerance() {
        let mut store = BucketStore::default();
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:1111111111111111111111111111111111111111111111111111111111111111","source":{"kind":"sec_xbrl","scanner":"crucible.scan.sec_xbrl@0.1.0","artifact_id":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","locator":{"kind":"fact","value":"carlyle.2026_q1#investments_at_fair_value"}},"subject":{"kind":"fund","id":"carlyle.2026_q1"},"property_type":"numeric_scalar","value":{"kind":"numeric_scalar","value":2280.0,"scale":"millions"},"confidence":0.98}"#).unwrap(),
        );
        store.insert(
            parse_claim(r#"{"event":"claim.v0","claim_id":"sha256:2222222222222222222222222222222222222222222222222222222222222222","source":{"kind":"parser_extraction","scanner":"cmdrvl.soi.parser@0.1.0","artifact_id":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","locator":{"kind":"table_cell","value":"carlyle.2026_q1#total_investments_fair_value"}},"subject":{"kind":"fund","id":"carlyle.2026_q1"},"property_type":"numeric_scalar","value":{"kind":"numeric_scalar","value":4190.0,"scale":"millions"},"confidence":0.82}"#).unwrap(),
        );

        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = store.buckets.values().next().unwrap();

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Escalated(_)));

        if let Decision::Escalated(decision) = decision {
            let escalation = decision.escalation;
            assert_eq!(escalation.reason, EscalationReason::Conflicted);
            assert_eq!(escalation.recommended_action, RecommendedAction::Review);
            assert_eq!(
                escalation.candidate_values,
                vec![
                    CandidateValue::Scalar(ScalarCandidateValue {
                        kind: ScalarCandidateKind::Scalar,
                        value: json!({
                            "kind": "numeric_scalar",
                            "scale": "dollars",
                            "value": 2280000000.0
                        }),
                    }),
                    CandidateValue::Scalar(ScalarCandidateValue {
                        kind: ScalarCandidateKind::Scalar,
                        value: json!({
                            "kind": "numeric_scalar",
                            "scale": "dollars",
                            "value": 4190000000.0
                        }),
                    }),
                ]
            );
            assert_eq!(escalation.summary, "2 incompatible candidate values remain");
        }
    }

    #[test]
    fn escalates_conflicted_semantic_label_bucket() {
        let store = mixed_source_store();
        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = fixture_bucket(
            &store,
            "adj.ebitda.rule.family",
            PropertyType::SemanticLabel,
        );

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Escalated(_)));

        if let Decision::Escalated(decision) = decision {
            let escalation = decision.escalation;
            assert_eq!(escalation.reason, EscalationReason::Conflicted);
            assert_eq!(escalation.recommended_action, RecommendedAction::Review);
            assert_eq!(
                escalation.claim_ids,
                vec![
                    "sha256:7777777777777777777777777777777777777777777777777777777777777777"
                        .to_string(),
                    "sha256:8888888888888888888888888888888888888888888888888888888888888888"
                        .to_string(),
                ]
            );
            assert_eq!(
                escalation.candidate_values,
                vec![
                    CandidateValue::Scalar(ScalarCandidateValue {
                        kind: ScalarCandidateKind::Scalar,
                        value: json!("Adjusted EBITDA rule family"),
                    }),
                    CandidateValue::Scalar(ScalarCandidateValue {
                        kind: ScalarCandidateKind::Scalar,
                        value: json!("EBITDA exception class"),
                    }),
                ]
            );
            assert_eq!(escalation.summary, "2 incompatible candidate values remain");
        }
    }

    #[test]
    fn escalates_missing_corroboration_for_single_source_valid_values() {
        let store = mixed_source_store();
        let policy = load_policy_fixture("legacy.decode.v0.json").unwrap();
        let bucket = fixture_bucket(&store, "adj.status_code_map", PropertyType::ValidValues);

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Escalated(_)));

        if let Decision::Escalated(decision) = decision {
            let escalation = decision.escalation;
            assert_eq!(escalation.reason, EscalationReason::MissingCorroboration);
            assert_eq!(escalation.recommended_action, RecommendedAction::ScanMore);
            assert_eq!(
                escalation.candidate_values,
                vec![CandidateValue::Scalar(ScalarCandidateValue {
                    kind: ScalarCandidateKind::Scalar,
                    value: json!(["CLOSED", "HOLD", "OPEN"]),
                })]
            );
            assert_eq!(
                escalation.summary,
                "need at least 2 corroborating sources, found 1"
            );
        }
    }

    #[test]
    fn escalates_when_policy_has_no_resolution_path() {
        let store = mixed_source_store();
        let bucket = fixture_bucket(&store, "adj.status_code_map", PropertyType::ValidValues);
        let policy = Policy {
            policy_id: "legacy.decode.v0".to_string(),
            auto_resolve: vec![],
            min_corroboration: IndexMap::new(),
            source_priority: IndexMap::new(),
            numeric_tolerance: IndexMap::new(),
            numeric_scale_inference: None,
        };

        let decision = resolve_bucket(bucket, &policy);
        assert!(matches!(&decision, Decision::Escalated(_)));

        if let Decision::Escalated(decision) = decision {
            let escalation = decision.escalation;
            assert_eq!(escalation.reason, EscalationReason::NoResolutionPath);
            assert_eq!(escalation.recommended_action, RecommendedAction::FixPolicy);
            assert_eq!(
                escalation.summary,
                "policy does not define a resolution path for valid_values"
            );
        }
    }

    fn mixed_source_store() -> BucketStore {
        let mut store = BucketStore::default();
        for claim in load_claim_fixture("mixed_source.jsonl").unwrap() {
            store.insert(claim);
        }
        store
    }

    fn fixture_bucket<'a>(
        store: &'a BucketStore,
        subject_id: &str,
        property_type: PropertyType,
    ) -> &'a crate::bucket::Bucket {
        store
            .buckets
            .values()
            .find(|bucket| {
                bucket.key.subject()
                    == &SubjectRef {
                        kind: bucket.key.subject().kind,
                        id: subject_id.to_string(),
                    }
                    && bucket.key.property_type() == property_type
            })
            .unwrap()
    }
}
