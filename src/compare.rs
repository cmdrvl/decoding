//! Property-aware comparator registry and liveness fold logic.

use crate::contracts::policy::{NumericScaleInference, NumericTolerance};
use crate::contracts::vocabulary::{NumericScalarValue, NumericScale, PropertyType, ValueRef};
use crate::normalize::{canonical_json, normalize_string, sorted_set};
use crate::numeric::ExactDecimal;
use bigdecimal::BigDecimal;
use serde::Deserialize;

/// Result of comparing two claim values for compatibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compatibility {
    Compatible,
    Incompatible,
}

/// Compare two claim values for compatibility under the given property type.
pub fn compare(
    property_type: PropertyType,
    a: &serde_json::Value,
    b: &serde_json::Value,
) -> Compatibility {
    compare_with_numeric_tolerance(property_type, a, b, None)
}

/// Compare two claim values, using a numeric tolerance when the property needs one.
pub fn compare_with_numeric_tolerance(
    property_type: PropertyType,
    a: &serde_json::Value,
    b: &serde_json::Value,
    numeric_tolerance: Option<&NumericTolerance>,
) -> Compatibility {
    compare_with_numeric_policy(property_type, a, b, numeric_tolerance, None)
}

/// Compare two claim values, using numeric tolerance and optional scale inference.
pub fn compare_with_numeric_policy(
    property_type: PropertyType,
    a: &serde_json::Value,
    b: &serde_json::Value,
    numeric_tolerance: Option<&NumericTolerance>,
    numeric_scale_inference: Option<&NumericScaleInference>,
) -> Compatibility {
    match property_type {
        PropertyType::Exists => compare_exists(a, b),
        PropertyType::Schema | PropertyType::Constraint | PropertyType::Schedule => {
            compare_canonical_json(a, b)
        }
        PropertyType::Reads
        | PropertyType::Writes
        | PropertyType::DependsOn
        | PropertyType::UsedBy
        | PropertyType::AuthoritativeFor => compare_value_refs(a, b),
        PropertyType::ValidValues => compare_valid_values(a, b),
        PropertyType::NumericScalar => {
            compare_numeric_scalars(a, b, numeric_tolerance, numeric_scale_inference)
        }
        PropertyType::SemanticLabel => compare_semantic_labels(a, b),
        PropertyType::Liveness => liveness_fold(a, b),
    }
}

/// Liveness fold: resolve compatible liveness states.
/// `alive` + `stale` -> compatible. `alive` + `dead` -> incompatible.
pub fn liveness_fold(a: &serde_json::Value, b: &serde_json::Value) -> Compatibility {
    let Some(left) = parse_liveness_state(a) else {
        return Compatibility::Incompatible;
    };
    let Some(right) = parse_liveness_state(b) else {
        return Compatibility::Incompatible;
    };

    if left == right {
        return Compatibility::Compatible;
    }

    match (left, right) {
        (LivenessState::Alive, LivenessState::Stale)
        | (LivenessState::Stale, LivenessState::Alive)
        | (LivenessState::Stale, LivenessState::Unknown)
        | (LivenessState::Unknown, LivenessState::Stale) => Compatibility::Compatible,
        _ => Compatibility::Incompatible,
    }
}

fn compare_exists(a: &serde_json::Value, b: &serde_json::Value) -> Compatibility {
    if a.as_bool() == Some(true) && b.as_bool() == Some(true) {
        Compatibility::Compatible
    } else {
        Compatibility::Incompatible
    }
}

fn compare_canonical_json(a: &serde_json::Value, b: &serde_json::Value) -> Compatibility {
    if canonical_json(a) == canonical_json(b) {
        Compatibility::Compatible
    } else {
        Compatibility::Incompatible
    }
}

fn compare_value_refs(a: &serde_json::Value, b: &serde_json::Value) -> Compatibility {
    match (parse_value_ref(a), parse_value_ref(b)) {
        (Some(left), Some(right)) if left == right => Compatibility::Compatible,
        _ => Compatibility::Incompatible,
    }
}

fn compare_valid_values(a: &serde_json::Value, b: &serde_json::Value) -> Compatibility {
    match (parse_string_set(a), parse_string_set(b)) {
        (Some(left), Some(right)) if left == right => Compatibility::Compatible,
        _ => Compatibility::Incompatible,
    }
}

fn compare_numeric_scalars(
    a: &serde_json::Value,
    b: &serde_json::Value,
    tolerance: Option<&NumericTolerance>,
    scale_inference: Option<&NumericScaleInference>,
) -> Compatibility {
    let Some(left) = parse_numeric_value(a) else {
        return Compatibility::Incompatible;
    };
    let Some(right) = parse_numeric_value(b) else {
        return Compatibility::Incompatible;
    };

    if numeric_values_compatible(left, right, tolerance, scale_inference) {
        Compatibility::Compatible
    } else {
        Compatibility::Incompatible
    }
}

fn compare_semantic_labels(a: &serde_json::Value, b: &serde_json::Value) -> Compatibility {
    match (parse_scalar_string(a), parse_scalar_string(b)) {
        (Some(left), Some(right)) if normalize_string(&left) == normalize_string(&right) => {
            Compatibility::Compatible
        }
        _ => Compatibility::Incompatible,
    }
}

fn parse_value_ref(value: &serde_json::Value) -> Option<ValueRef> {
    serde_json::from_value(value.clone()).ok()
}

fn parse_string_set(value: &serde_json::Value) -> Option<Vec<String>> {
    let string_set: StringSetValue = serde_json::from_value(value.clone()).ok()?;
    if string_set.kind != "string_set" {
        return None;
    }

    Some(sorted_set(&string_set.values))
}

fn parse_numeric_value(value: &serde_json::Value) -> Option<ParsedNumericValue> {
    let numeric: NumericScalarValue = serde_json::from_value(value.clone()).ok()?;
    if !numeric.is_valid_kind() {
        return None;
    }

    Some(ParsedNumericValue {
        normalized_amount: numeric.normalized_amount(),
        is_count: numeric.scale == Some(NumericScale::Count),
        raw_value: numeric.value.0,
    })
}

fn numeric_values_compatible(
    left: ParsedNumericValue,
    right: ParsedNumericValue,
    tolerance: Option<&NumericTolerance>,
    scale_inference: Option<&NumericScaleInference>,
) -> bool {
    if left.is_count || right.is_count {
        return left.is_count
            && right.is_count
            && numeric_amounts_compatible(&left.raw_value, &right.raw_value, tolerance);
    }

    match (left.normalized_amount, right.normalized_amount) {
        (Some(left), Some(right)) => numeric_amounts_compatible(&left, &right, tolerance),
        (Some(left), None) => {
            numeric_amounts_compatible(&left, &right.raw_value, tolerance)
                || infer_unknown_scale_factor(&right.raw_value, &left, tolerance, scale_inference)
                    .is_some()
        }
        (None, Some(right)) => {
            numeric_amounts_compatible(&left.raw_value, &right, tolerance)
                || infer_unknown_scale_factor(&left.raw_value, &right, tolerance, scale_inference)
                    .is_some()
        }
        (None, None) => numeric_amounts_compatible(&left.raw_value, &right.raw_value, tolerance),
    }
}

/// Infer the unique configured factor that makes an unknown-scale value match
/// an explicitly normalized target amount.
pub fn infer_unknown_scale_factor(
    unknown_value: &BigDecimal,
    target_amount: &BigDecimal,
    tolerance: Option<&NumericTolerance>,
    scale_inference: Option<&NumericScaleInference>,
) -> Option<ExactDecimal> {
    let scale_inference = scale_inference?;
    let mut matches = scale_inference
        .factors
        .iter()
        .filter(|factor| {
            let scaled = unknown_value * &factor.0;
            numeric_amounts_compatible(&scaled, target_amount, tolerance)
                || within_relative_after(
                    &scaled,
                    target_amount,
                    &scale_inference.max_relative_after.0,
                )
        })
        .cloned()
        .collect::<Vec<_>>();
    matches.sort();
    matches.dedup();

    match matches.as_slice() {
        [factor] => Some(factor.clone()),
        _ => None,
    }
}

fn numeric_amounts_compatible(
    left: &BigDecimal,
    right: &BigDecimal,
    tolerance: Option<&NumericTolerance>,
) -> bool {
    amounts_equal(left, right)
        || tolerance.is_some_and(|tolerance| within_tolerance(left, right, tolerance))
}

fn amounts_equal(left: &BigDecimal, right: &BigDecimal) -> bool {
    left == right
}

fn within_tolerance(left: &BigDecimal, right: &BigDecimal, tolerance: &NumericTolerance) -> bool {
    let diff = (left - right).abs();

    if tolerance
        .absolute
        .as_ref()
        .is_some_and(|absolute| diff <= absolute.0)
    {
        return true;
    }

    let Some(relative_percent) = &tolerance.relative_percent else {
        return false;
    };

    let denominator = left.abs().max(right.abs());
    if denominator == 0u32 {
        amounts_equal(left, right)
    } else {
        diff * 100u32 <= denominator * &relative_percent.0
    }
}

fn within_relative_after(
    left: &BigDecimal,
    right: &BigDecimal,
    max_relative_after: &BigDecimal,
) -> bool {
    let diff = (left - right).abs();
    let denominator = left.abs().max(right.abs());
    if denominator == 0u32 {
        amounts_equal(left, right)
    } else {
        diff <= denominator * max_relative_after
    }
}

fn parse_liveness_state(value: &serde_json::Value) -> Option<LivenessState> {
    match normalize_string(&parse_scalar_string(value)?).as_str() {
        "alive" => Some(LivenessState::Alive),
        "dead" => Some(LivenessState::Dead),
        "stale" => Some(LivenessState::Stale),
        "unknown" => Some(LivenessState::Unknown),
        _ => None,
    }
}

fn parse_scalar_string(value: &serde_json::Value) -> Option<String> {
    let scalar: ScalarStringValue = serde_json::from_value(value.clone()).ok()?;
    if scalar.kind != "scalar" {
        return None;
    }

    Some(scalar.value)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LivenessState {
    Alive,
    Dead,
    Stale,
    Unknown,
}

#[derive(Debug, Clone)]
struct ParsedNumericValue {
    raw_value: BigDecimal,
    normalized_amount: Option<BigDecimal>,
    is_count: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        Compatibility, compare, compare_with_numeric_policy, compare_with_numeric_tolerance,
        liveness_fold,
    };
    use crate::contracts::policy::{NumericScaleInference, NumericTolerance};
    use crate::contracts::vocabulary::PropertyType;

    #[test]
    fn exists_only_matches_true_claims() {
        assert_eq!(
            compare(PropertyType::Exists, &json!(true), &json!(true)),
            Compatibility::Compatible
        );
        assert_eq!(
            compare(PropertyType::Exists, &json!(false), &json!(true)),
            Compatibility::Incompatible
        );
        assert_eq!(
            compare(PropertyType::Exists, &json!(false), &json!(false)),
            Compatibility::Incompatible
        );
    }

    #[test]
    fn canonical_json_properties_ignore_object_key_order() {
        for property_type in [
            PropertyType::Schema,
            PropertyType::Constraint,
            PropertyType::Schedule,
        ] {
            assert_eq!(
                compare(
                    property_type,
                    &json!({"kind":"cron","spec":{"minute":0,"hour":1}}),
                    &json!({"spec":{"hour":1,"minute":0},"kind":"cron"}),
                ),
                Compatibility::Compatible
            );

            assert_eq!(
                compare(
                    property_type,
                    &json!({"kind":"cron","spec":{"minute":0,"hour":1}}),
                    &json!({"kind":"cron","spec":{"minute":15,"hour":1}}),
                ),
                Compatibility::Incompatible
            );
        }
    }

    #[test]
    fn edge_properties_require_the_same_subject_ref() {
        for property_type in [
            PropertyType::Reads,
            PropertyType::Writes,
            PropertyType::DependsOn,
            PropertyType::UsedBy,
            PropertyType::AuthoritativeFor,
        ] {
            assert_eq!(
                compare(
                    property_type,
                    &json!({"kind":"feed","id":"fdmee.actuals_load"}),
                    &json!({"kind":"feed","id":"fdmee.actuals_load"}),
                ),
                Compatibility::Compatible
            );

            assert_eq!(
                compare(
                    property_type,
                    &json!({"kind":"feed","id":"fdmee.actuals_load"}),
                    &json!({"kind":"feed","id":"fdmee.budget_load"}),
                ),
                Compatibility::Incompatible
            );
        }
    }

    #[test]
    fn valid_values_compare_as_sorted_sets() {
        assert_eq!(
            compare(
                PropertyType::ValidValues,
                &json!({"kind":"string_set","values":["beta", "alpha", "beta"]}),
                &json!({"kind":"string_set","values":["alpha", "beta"]}),
            ),
            Compatibility::Compatible
        );

        assert_eq!(
            compare(
                PropertyType::ValidValues,
                &json!({"kind":"string_set","values":["alpha", "gamma"]}),
                &json!({"kind":"string_set","values":["alpha", "beta"]}),
            ),
            Compatibility::Incompatible
        );
    }

    #[test]
    fn numeric_scalars_normalize_scale_and_apply_tolerance() {
        let tolerance = NumericTolerance {
            relative_percent: Some("0.01".parse().unwrap()),
            absolute: Some(1_000_000u32.into()),
        };

        assert_eq!(
            compare(
                PropertyType::NumericScalar,
                &json!({"kind":"numeric_scalar","value":29499.3,"scale":"millions"}),
                &json!({"kind":"numeric_scalar","value":29499300000.0,"scale":"dollars"}),
            ),
            Compatibility::Compatible
        );
        assert_eq!(
            compare_with_numeric_tolerance(
                PropertyType::NumericScalar,
                &json!({"kind":"numeric_scalar","value":29499.3,"scale":"millions"}),
                &json!({"kind":"numeric_scalar","value":29499.0,"scale":"millions"}),
                Some(&tolerance),
            ),
            Compatibility::Compatible
        );
        assert_eq!(
            compare_with_numeric_tolerance(
                PropertyType::NumericScalar,
                &json!({"kind":"numeric_scalar","value":2280.0,"scale":"millions"}),
                &json!({"kind":"numeric_scalar","value":4190.0,"scale":"millions"}),
                Some(&tolerance),
            ),
            Compatibility::Incompatible
        );
    }

    #[test]
    fn numeric_scalars_infer_unknown_power_of_1000_scale_when_enabled() {
        let tolerance = NumericTolerance {
            relative_percent: Some("0.01".parse().unwrap()),
            absolute: Some(1_000_000u32.into()),
        };
        let scale_inference = NumericScaleInference {
            factors: vec![
                1_000u32.into(),
                1_000_000u32.into(),
                1_000_000_000u32.into(),
            ],
            max_relative_after: "0.01".parse().unwrap(),
        };

        assert_eq!(
            compare_with_numeric_policy(
                PropertyType::NumericScalar,
                &json!({"kind":"numeric_scalar","value":29499.0,"scale":"unknown"}),
                &json!({"kind":"numeric_scalar","value":29499300000.0,"scale":"dollars"}),
                Some(&tolerance),
                Some(&scale_inference),
            ),
            Compatibility::Compatible
        );
        assert_eq!(
            compare_with_numeric_policy(
                PropertyType::NumericScalar,
                &json!({"kind":"numeric_scalar","value":29499.0}),
                &json!({"kind":"numeric_scalar","value":29499300000.0,"scale":"dollars"}),
                Some(&tolerance),
                None,
            ),
            Compatibility::Incompatible
        );
        assert_eq!(
            compare_with_numeric_policy(
                PropertyType::NumericScalar,
                &json!({"kind":"numeric_scalar","value":4190.0}),
                &json!({"kind":"numeric_scalar","value":2280000000.0,"scale":"dollars"}),
                Some(&tolerance),
                Some(&scale_inference),
            ),
            Compatibility::Incompatible
        );
    }

    #[test]
    fn count_compatibility_uses_exact_tolerance_without_monetary_inference() {
        let tolerance = NumericTolerance {
            absolute: Some(1u32.into()),
            relative_percent: None,
        };
        let inference = NumericScaleInference {
            factors: vec![1_000u32.into()],
            max_relative_after: "0.01".parse().unwrap(),
        };
        let count = json!({"kind":"numeric_scalar","value":1000,"scale":"count"});
        for (other, expected) in [
            (
                json!({"kind":"numeric_scalar","value":1001,"scale":"count"}),
                Compatibility::Compatible,
            ),
            (
                json!({"kind":"numeric_scalar","value":1002,"scale":"count"}),
                Compatibility::Incompatible,
            ),
            (
                json!({"kind":"numeric_scalar","value":1000,"scale":"dollars"}),
                Compatibility::Incompatible,
            ),
            (
                json!({"kind":"numeric_scalar","value":1,"scale":"thousands"}),
                Compatibility::Incompatible,
            ),
            (
                json!({"kind":"numeric_scalar","value":1,"scale":"unknown"}),
                Compatibility::Incompatible,
            ),
            (
                json!({"kind":"numeric_scalar","value":1000}),
                Compatibility::Incompatible,
            ),
        ] {
            for (left, right) in [(&count, &other), (&other, &count)] {
                assert_eq!(
                    compare_with_numeric_policy(
                        PropertyType::NumericScalar,
                        left,
                        right,
                        Some(&tolerance),
                        Some(&inference),
                    ),
                    expected,
                );
            }
        }
    }

    #[test]
    fn semantic_labels_compare_after_normalization() {
        assert_eq!(
            compare(
                PropertyType::SemanticLabel,
                &json!({"kind":"scalar","value":" Adjusted EBITDA "}),
                &json!({"kind":"scalar","value":"adjusted ebitda"}),
            ),
            Compatibility::Compatible
        );

        assert_eq!(
            compare(
                PropertyType::SemanticLabel,
                &json!({"kind":"scalar","value":"Adjusted EBITDA"}),
                &json!({"kind":"scalar","value":"Revenue"}),
            ),
            Compatibility::Incompatible
        );
    }

    #[test]
    fn liveness_fold_matches_phase_one_rules() {
        assert_eq!(
            liveness_fold(
                &json!({"kind":"scalar","value":"alive"}),
                &json!({"kind":"scalar","value":"alive"}),
            ),
            Compatibility::Compatible
        );
        assert_eq!(
            liveness_fold(
                &json!({"kind":"scalar","value":"alive"}),
                &json!({"kind":"scalar","value":"stale"}),
            ),
            Compatibility::Compatible
        );
        assert_eq!(
            liveness_fold(
                &json!({"kind":"scalar","value":"stale"}),
                &json!({"kind":"scalar","value":"unknown"}),
            ),
            Compatibility::Compatible
        );
        assert_eq!(
            liveness_fold(
                &json!({"kind":"scalar","value":"alive"}),
                &json!({"kind":"scalar","value":"dead"}),
            ),
            Compatibility::Incompatible
        );
        assert_eq!(
            liveness_fold(
                &json!({"kind":"scalar","value":"alive"}),
                &json!({"kind":"scalar","value":"unknown"}),
            ),
            Compatibility::Incompatible
        );
    }
}
