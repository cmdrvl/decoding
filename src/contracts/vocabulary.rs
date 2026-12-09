//! Frozen Phase 1 vocabulary enums: source kinds, subject kinds, and property types.

use serde::{Deserialize, Serialize};

/// Known source kinds for Phase 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    RepoScan,
    DbScan,
    FileScan,
    SecXbrl,
    Dera,
    ParserExtraction,
    BalanceSheet,
}

/// Known subject kinds for Phase 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubjectKind {
    Table,
    Column,
    View,
    Job,
    Procedure,
    Report,
    Feed,
    Mapping,
    Consumer,
    Artifact,
    Extract,
    ReportLine,
    Fund,
    HoldingLine,
}

/// Frozen Phase 1 property types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Exists,
    Schema,
    Constraint,
    Reads,
    Writes,
    DependsOn,
    UsedBy,
    Schedule,
    ValidValues,
    NumericScalar,
    SemanticLabel,
    Liveness,
    AuthoritativeFor,
}

impl PropertyType {
    /// Whether this property type uses edge bucket keys (includes value ref in key).
    pub fn is_edge(&self) -> bool {
        matches!(
            self,
            PropertyType::Reads
                | PropertyType::Writes
                | PropertyType::DependsOn
                | PropertyType::UsedBy
                | PropertyType::AuthoritativeFor
        )
    }
}

/// A reference to an archaeology subject.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubjectRef {
    pub kind: SubjectKind,
    pub id: String,
}

/// A reference to an edge-property target value.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueRef {
    pub kind: SubjectKind,
    pub id: String,
}

/// A numeric scalar value with an optional monetary or dimensionless scale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumericScalarValue {
    pub kind: String,
    pub value: crate::numeric::ExactDecimal,
    pub scale: Option<NumericScale>,
}

impl NumericScalarValue {
    pub fn is_valid_kind(&self) -> bool {
        self.kind == "numeric_scalar"
    }

    pub fn scale_factor(&self) -> Option<bigdecimal::BigDecimal> {
        self.scale.and_then(NumericScale::factor)
    }

    pub fn normalized_amount(&self) -> Option<bigdecimal::BigDecimal> {
        Some(&self.value.0 * self.scale_factor()?)
    }

    pub fn amount_with_factor(&self, factor: &bigdecimal::BigDecimal) -> bigdecimal::BigDecimal {
        &self.value.0 * factor
    }
}

/// Scale for numeric scalar values. `unknown` is accepted but cannot resolve
/// without policy-gated scale inference against explicitly scaled evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumericScale {
    Count,
    Dollars,
    Thousands,
    Millions,
    Billions,
    Unknown,
}

impl NumericScale {
    /// The factor for conversion to dollars.
    pub fn factor(self) -> Option<bigdecimal::BigDecimal> {
        match self {
            Self::Dollars => Some(1u32.into()),
            Self::Thousands => Some(1_000u32.into()),
            Self::Millions => Some(1_000_000u32.into()),
            Self::Billions => Some(1_000_000_000u32.into()),
            Self::Count | Self::Unknown => None,
        }
    }
}

impl From<SubjectRef> for ValueRef {
    fn from(subject: SubjectRef) -> Self {
        Self {
            kind: subject.kind,
            id: subject.id,
        }
    }
}

impl From<ValueRef> for SubjectRef {
    fn from(value: ValueRef) -> Self {
        Self {
            kind: value.kind,
            id: value.id,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        NumericScalarValue, NumericScale, PropertyType, SourceKind, SubjectKind, SubjectRef,
        ValueRef,
    };

    #[test]
    fn source_kind_accepts_frozen_values() {
        let parsed: SourceKind = serde_json::from_str("\"sec_xbrl\"").unwrap();
        assert_eq!(parsed, SourceKind::SecXbrl);
    }

    #[test]
    fn source_kind_rejects_unknown_values() {
        let error = serde_json::from_str::<SourceKind>("\"api_scan\"").unwrap_err();
        assert!(error.to_string().contains("unknown variant"));
    }

    #[test]
    fn subject_kind_accepts_frozen_values() {
        let parsed: SubjectKind = serde_json::from_str("\"holding_line\"").unwrap();
        assert_eq!(parsed, SubjectKind::HoldingLine);
    }

    #[test]
    fn subject_kind_rejects_unknown_values() {
        let error = serde_json::from_str::<SubjectKind>("\"dashboard\"").unwrap_err();
        assert!(error.to_string().contains("unknown variant"));
    }

    #[test]
    fn property_type_accepts_frozen_values() {
        let parsed: PropertyType = serde_json::from_str("\"numeric_scalar\"").unwrap();
        assert_eq!(parsed, PropertyType::NumericScalar);
    }

    #[test]
    fn property_type_rejects_unknown_values() {
        let error = serde_json::from_str::<PropertyType>("\"refreshes\"").unwrap_err();
        assert!(error.to_string().contains("unknown variant"));
    }

    #[test]
    fn subject_ref_round_trips() {
        let parsed: SubjectRef =
            serde_json::from_str(r#"{"kind":"report","id":"hyperion.close_pack"}"#).unwrap();
        assert_eq!(parsed.kind, SubjectKind::Report);
        assert_eq!(parsed.id, "hyperion.close_pack");
    }

    #[test]
    fn value_ref_round_trips() {
        let parsed: ValueRef =
            serde_json::from_str(r#"{"kind":"feed","id":"fdmee.actuals_load"}"#).unwrap();
        assert_eq!(parsed.kind, SubjectKind::Feed);
        assert_eq!(parsed.id, "fdmee.actuals_load");
    }

    #[test]
    fn property_type_deserializes_as_policy_map_key() {
        let parsed: HashMap<PropertyType, usize> =
            serde_json::from_str(r#"{"reads":2,"schedule":3}"#).unwrap();

        assert_eq!(parsed.get(&PropertyType::Reads), Some(&2));
        assert_eq!(parsed.get(&PropertyType::Schedule), Some(&3));
    }

    #[test]
    fn source_kind_deserializes_in_priority_lists() {
        let parsed: HashMap<PropertyType, Vec<SourceKind>> = serde_json::from_str(
            r#"{"numeric_scalar":["sec_xbrl","dera","balance_sheet","parser_extraction"]}"#,
        )
        .unwrap();

        assert_eq!(
            parsed.get(&PropertyType::NumericScalar),
            Some(&vec![
                SourceKind::SecXbrl,
                SourceKind::Dera,
                SourceKind::BalanceSheet,
                SourceKind::ParserExtraction,
            ])
        );
    }

    #[test]
    fn edge_property_detection_matches_phase_one_plan() {
        assert!(PropertyType::DependsOn.is_edge());
        assert!(PropertyType::AuthoritativeFor.is_edge());
        assert!(!PropertyType::Schema.is_edge());
        assert!(!PropertyType::Liveness.is_edge());
    }

    #[test]
    fn numeric_scalar_value_normalizes_scale_to_dollars() {
        let parsed: NumericScalarValue =
            serde_json::from_str(r#"{"kind":"numeric_scalar","value":29499.3,"scale":"millions"}"#)
                .unwrap();

        assert!(parsed.is_valid_kind());
        assert_eq!(parsed.scale, Some(NumericScale::Millions));
        assert_eq!(parsed.normalized_amount(), Some(29_499_300_000u64.into()));
    }

    #[test]
    fn numeric_scalar_value_accepts_unknown_or_omitted_scale() {
        let unknown: NumericScalarValue =
            serde_json::from_str(r#"{"kind":"numeric_scalar","value":29499.3,"scale":"unknown"}"#)
                .unwrap();
        assert_eq!(unknown.scale, Some(NumericScale::Unknown));
        assert_eq!(unknown.normalized_amount(), None);

        let omitted: NumericScalarValue =
            serde_json::from_str(r#"{"kind":"numeric_scalar","value":29499.3}"#).unwrap();
        assert_eq!(omitted.scale, None);
        assert_eq!(omitted.normalized_amount(), None);
    }

    #[test]
    fn count_scale_has_no_monetary_factor() {
        let parsed: NumericScalarValue =
            serde_json::from_str(r#"{"kind":"numeric_scalar","value":42,"scale":"count"}"#)
                .unwrap();
        assert_eq!(parsed.scale, Some(NumericScale::Count));
        assert_eq!(parsed.normalized_amount(), None);
    }
}
