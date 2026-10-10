//! Typed projection of retained Codec failures. The managed-value bridge must
//! verify the standard declaration identity before constructing these views.
//! Paths describe values; only supplied source spans describe source locations.
use rava_source::Span;
#[cfg(test)]
use rava_source::diagnostic::{Explanation, Reason};
use rava_source::diagnostic::{FactValue, Knowledge, SourcePresentation};
#[cfg(test)]
use rava_source::evidence::ObservationOrigin;
use rava_source::evidence::{EvidenceBuilder, EvidenceError, Natural, OmissionCause};
#[cfg(test)]
use rava_source::identity::{
    InlineType, ModuleIdentity, PublicCaseIdentity, PublicOperationIdentity, PublicTypeIdentity,
    SymbolKey, SymbolKind,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum NodeKind {
    Null,
    Boolean,
    Number,
    String,
    List,
    Object,
}
impl NodeKind {
    fn name(self) -> &'static str {
        match self {
            Self::Null => "Null",
            Self::Boolean => "Boolean",
            Self::Number => "Number",
            Self::String => "String",
            Self::List => "List",
            Self::Object => "Object",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum TreeLimitKind {
    Nodes,
    Depth,
    StringBytes,
    NumberBits,
}
impl TreeLimitKind {
    fn name(self) -> &'static str {
        match self {
            Self::Nodes => "Nodes",
            Self::Depth => "Depth",
            Self::StringBytes => "StringBytes",
            Self::NumberBits => "NumberBits",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum FieldIssue<'a> {
    Required,
    NullDisallowed,
    UnknownField,
    WrongKind {
        expected: NodeKind,
        actual: NodeKind,
    },
    #[cfg(test)]
    DuplicateFields {
        key: &'a str,
    },
    FractionalNumber,
    NegativeNumber,
    LimitExceeded {
        kind: TreeLimitKind,
        maximum: &'a Natural,
        observed: &'a Natural,
    },
}
#[cfg(test)]
impl FieldIssue<'_> {
    fn case(self) -> &'static str {
        match self {
            Self::Required => "Required",
            Self::NullDisallowed => "NullDisallowed",
            Self::UnknownField => "UnknownField",
            Self::WrongKind { .. } => "WrongKind",
            Self::DuplicateFields { .. } => "DuplicateFields",
            Self::FractionalNumber => "FractionalNumber",
            Self::NegativeNumber => "NegativeNumber",
            Self::LimitExceeded { .. } => "LimitExceeded",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum PathSegment<'a> {
    Field(&'a str),
    Element(&'a Natural),
}

/// An internal descriptor supplied by a registered schema producer. An ordinary
/// ValueCodec and an application-provided list cannot construct this descriptor.
/// The generic Codec projector has no registered schema and supplies None.
pub(crate) struct RegisteredSchemaFields {
    pub(crate) names: &'static [&'static str],
}
impl RegisteredSchemaFields {
    fn includes(&self, name: &str) -> bool {
        // Bound comparison before examining caller data. Registered names are
        // producer-owned constants; no dynamic allow-list is accepted here.
        self.names
            .iter()
            .any(|selected| selected.len() == name.len() && *selected == name)
    }
}

#[cfg(test)]
pub(crate) struct Origins<'a> {
    pub(crate) producer: Option<Span>,
    pub(crate) caller: Option<Span>,
    pub(crate) operation: Option<&'a PublicOperationIdentity>,
}

#[cfg(test)]
fn key(kind: SymbolKind, name: &[&str]) -> SymbolKey {
    SymbolKey {
        module: ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.Codec".into(),
        },
        kind,
        name: name.iter().map(|name| (*name).into()).collect(),
    }
}
#[cfg(test)]
fn identity(kind: SymbolKind, name: &str) -> PublicTypeIdentity {
    PublicTypeIdentity {
        snapshot: None,
        form: InlineType::Named {
            declaration: key(kind, &[name]),
            arguments: vec![],
            opaque: false,
        },
    }
}
fn copy(value: &str) -> Result<String, EvidenceError> {
    let mut out = String::new();
    out.try_reserve_exact(value.len())
        .map_err(|_| EvidenceError::Allocation)?;
    out.push_str(value);
    Ok(out)
}
fn quantity(
    builder: &mut EvidenceBuilder,
    domain: &'static str,
    maximum: Option<&Natural>,
    observed: &Natural,
    origin: Option<Span>,
) -> Result<bool, EvidenceError> {
    let cost = domain
        .len()
        .saturating_add(observed.decimal_bytes())
        .saturating_add(maximum.map_or(0, Natural::decimal_bytes));
    if cost > builder.remaining_bytes() {
        builder.omit(OmissionCause::Limit, None)?;
        return Ok(false);
    }
    Ok(builder
        .push(
            &FactValue::Bounds {
                domain: domain.into(),
                minimum: None,
                maximum: maximum.map(|n| copy(n.as_str())).transpose()?,
                observed: copy(observed.as_str())?,
            },
            origin,
            Knowledge::Established,
        )?
        .is_some())
}
fn field(
    builder: &mut EvidenceBuilder,
    name: &str,
    namespace: &'static str,
    schema: Option<&RegisteredSchemaFields>,
    origin: Option<Span>,
) -> Result<bool, EvidenceError> {
    if schema.is_some_and(|schema| schema.includes(name)) {
        return Ok(builder.public_name(name, namespace, origin)?.is_some());
    }
    builder.omit(OmissionCause::Protected, None)?;
    Ok(true)
}

/// Iteration stops when an admitted fact no longer fits. The unvisited path
/// suffix is neither copied nor inspected to calculate an omission count.
#[cfg(test)]
pub(crate) fn project<'a>(
    issue: FieldIssue<'a>,
    path: impl IntoIterator<Item = PathSegment<'a>>,
    origins: Origins<'_>,
    schema: Option<&RegisteredSchemaFields>,
) -> Result<Explanation, EvidenceError> {
    let mut builder = EvidenceBuilder::new(Reason::LibraryFailure)?;
    project_into(&mut builder, issue, path, origins, schema)?;
    builder.finish()
}

/// Project into the caller's shared bounded graph. Return the reason fact only
/// while it remains retained after any omission-marker reservation.
#[cfg(test)]
pub(crate) fn project_into<'a>(
    builder: &mut EvidenceBuilder,
    issue: FieldIssue<'a>,
    path: impl IntoIterator<Item = PathSegment<'a>>,
    origins: Origins<'_>,
    schema: Option<&RegisteredSchemaFields>,
) -> Result<Option<usize>, EvidenceError> {
    // A source excerpt can contain the same protected key or input value.
    builder.source_presentation(SourcePresentation::LocationOnly);
    if builder.stopped() {
        return Ok(None);
    }
    let case = PublicCaseIdentity {
        snapshot: None,
        key: key(SymbolKind::Case, &["FieldIssue", issue.case()]),
    };
    let root = builder.reason(
        &identity(SymbolKind::Variant, "FieldIssue"),
        Some(&case),
        origins.producer,
    )?;
    if root.is_none() {
        return Ok(None);
    }
    if !issue_details_into(builder, issue, origins.producer, schema)? {
        return Ok(root.filter(|index| *index < builder.fact_count()));
    }
    if builder
        .context(
            &identity(SymbolKind::Record, "CodecContext"),
            origins.operation,
            ObservationOrigin::Caller,
            origins.caller,
        )?
        .is_none()
    {
        return Ok(root.filter(|index| *index < builder.fact_count()));
    }
    for segment in path {
        if !path_segment_into(builder, segment, origins.caller, schema)? {
            break;
        }
    }
    Ok(root.filter(|index| *index < builder.fact_count()))
}

/// Add only the selected issue payload. The managed dispatcher owns the reason
/// and the actual Failure context, which need not be CodecContext.
pub(crate) fn issue_details_into(
    builder: &mut EvidenceBuilder,
    issue: FieldIssue<'_>,
    producer: Option<Span>,
    _schema: Option<&RegisteredSchemaFields>,
) -> Result<bool, EvidenceError> {
    builder.source_presentation(SourcePresentation::LocationOnly);
    if builder.stopped() {
        return Ok(false);
    }
    let retained = match issue {
        FieldIssue::Required
        | FieldIssue::NullDisallowed
        | FieldIssue::UnknownField
        | FieldIssue::FractionalNumber
        | FieldIssue::NegativeNumber => true,
        FieldIssue::WrongKind { expected, actual } => {
            builder
                .public_name(expected.name(), "codec.expected_node_kind", producer)?
                .is_some()
                && builder
                    .public_name(actual.name(), "codec.actual_node_kind", producer)?
                    .is_some()
        }
        #[cfg(test)]
        FieldIssue::DuplicateFields { key } => {
            field(builder, key, "codec.duplicate_field", _schema, producer)?
        }
        FieldIssue::LimitExceeded {
            kind,
            maximum,
            observed,
        } => quantity(builder, kind.name(), Some(maximum), observed, producer)?,
    };
    Ok(retained && !builder.stopped())
}

/// Admit one already selected borrowed path segment. A runtime caller can walk
/// the retained list lazily and meter each visited node before constructing it.
pub(crate) fn path_segment_into(
    builder: &mut EvidenceBuilder,
    segment: PathSegment<'_>,
    caller: Option<Span>,
    schema: Option<&RegisteredSchemaFields>,
) -> Result<bool, EvidenceError> {
    builder.source_presentation(SourcePresentation::LocationOnly);
    if builder.stopped() {
        return Ok(false);
    }
    let retained = match segment {
        PathSegment::Field(name) => {
            builder
                .public_name("Field", "codec.path_segment", caller)?
                .is_some()
                && field(builder, name, "codec.schema_field", schema, caller)?
        }
        PathSegment::Element(index) => {
            builder
                .public_name("Element", "codec.path_segment", caller)?
                .is_some()
                && quantity(builder, "codec.element_index", None, index, caller)?
        }
    };
    Ok(retained && !builder.stopped())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_diagnostics::{Sources, diagnostic_json, human};
    use rava_source::Diagnostic;
    fn origins() -> Origins<'static> {
        Origins {
            producer: None,
            caller: None,
            operation: None,
        }
    }
    #[test]
    fn selected_payload_and_path_helpers_leave_reason_and_context_to_the_caller() {
        let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        assert!(
            issue_details_into(
                &mut builder,
                FieldIssue::WrongKind {
                    expected: NodeKind::Number,
                    actual: NodeKind::Null,
                },
                None,
                None,
            )
            .unwrap()
        );
        assert!(path_segment_into(&mut builder, PathSegment::Field("secret"), None, None).unwrap());
        let index = Natural::from_u64(12);
        assert!(path_segment_into(&mut builder, PathSegment::Element(&index), None, None).unwrap());
        let report = builder.finish().unwrap();
        assert!(report.facts.iter().all(|fact| !matches!(
            fact.value,
            FactValue::FailureReason { .. } | FactValue::FailureContext { .. }
        )));
        let (json, _) = render(report);
        assert!(json.contains("codec.expected_node_kind"));
        assert!(json.contains("codec.element_index"));
        assert!(!json.contains("secret"));

        let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        builder.omit(OmissionCause::Limit, None).unwrap();
        let retained = builder.fact_count();
        assert!(
            !issue_details_into(
                &mut builder,
                FieldIssue::DuplicateFields { key: "secret" },
                None,
                None,
            )
            .unwrap()
        );
        assert!(
            !path_segment_into(&mut builder, PathSegment::Element(&index), None, None).unwrap()
        );
        assert_eq!(builder.fact_count(), retained);
    }
    #[test]
    fn shared_projection_returns_only_retained_roots_and_stops_before_path() {
        let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        for _ in 0..61 {
            builder
                .push(
                    &FactValue::Operation("prefix".into()),
                    None,
                    Knowledge::Established,
                )
                .unwrap();
        }
        let root = project_into(
            &mut builder,
            FieldIssue::DuplicateFields { key: "protected" },
            std::iter::from_fn(|| -> Option<PathSegment<'static>> {
                panic!("discarded path visited")
            }),
            origins(),
            None,
        )
        .unwrap();
        assert_eq!(root, None);
        assert!(builder.stopped());
        assert_eq!(
            project_into(
                &mut builder,
                FieldIssue::Required,
                std::iter::from_fn(|| -> Option<PathSegment<'static>> {
                    panic!("stopped path visited")
                }),
                origins(),
                None
            )
            .unwrap(),
            None
        );
        let report = builder.finish().unwrap();
        assert!(
            report
                .facts
                .iter()
                .all(|fact| !matches!(fact.value, FactValue::FailureReason { .. }))
        );
        let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        builder
            .push(
                &FactValue::Operation("prefix".into()),
                None,
                Knowledge::Established,
            )
            .unwrap();
        assert_eq!(
            project_into(&mut builder, FieldIssue::Required, [], origins(), None).unwrap(),
            Some(1)
        );
        assert!(matches!(
            builder.finish().unwrap().facts[1].value,
            FactValue::FailureReason { .. }
        ));
    }
    fn render(explanation: Explanation) -> (String, String) {
        let diagnostic =
            Diagnostic::error("E_TEST", "The field failed validation.").explained(explanation);
        (
            diagnostic_json(&Sources::default(), &diagnostic).to_string(),
            human(&diagnostic, &Sources::default(), false),
        )
    }
    #[test]
    fn every_field_case_retains_its_registered_reason_and_caller_context() {
        let maximum = Natural::from_u64(7);
        let observed = Natural::from_decimal("9007199254740993", 64).unwrap();
        let issues = [
            FieldIssue::Required,
            FieldIssue::NullDisallowed,
            FieldIssue::UnknownField,
            FieldIssue::WrongKind {
                expected: NodeKind::Number,
                actual: NodeKind::Null,
            },
            FieldIssue::DuplicateFields { key: "private" },
            FieldIssue::FractionalNumber,
            FieldIssue::NegativeNumber,
            FieldIssue::LimitExceeded {
                kind: TreeLimitKind::NumberBits,
                maximum: &maximum,
                observed: &observed,
            },
        ];
        for issue in issues {
            let explanation = project(issue, [], origins(), None).unwrap();
            assert!(
                matches!(&explanation.facts[0].value, FactValue::FailureReason { case_identity: Some(case), .. } if case.key.name == ["FieldIssue", issue.case()])
            );
            assert!(explanation.facts.iter().any(|fact| matches!(
                fact.value,
                FactValue::FailureContext {
                    origin: ObservationOrigin::Caller,
                    ..
                }
            )));
            assert!(explanation.facts.iter().all(|fact| fact.origin.is_none()));
            assert!(explanation.causes.is_empty());
            let (json, _) = render(explanation);
            assert!(json.contains("Rava.Codec"));
            if matches!(issue, FieldIssue::LimitExceeded { .. }) {
                assert!(json.contains("9007199254740993"));
            }
        }
    }
    #[test]
    fn secret_keys_stay_protected_while_typed_path_kinds_and_indexes_survive() {
        let secret = "secret-token\u{1b}[31m\n";
        let index = Natural::from_u64(12);
        let explanation = project(
            FieldIssue::DuplicateFields { key: secret },
            [PathSegment::Field(secret), PathSegment::Element(&index)],
            origins(),
            None,
        )
        .unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(
            fact.value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Protected,
                amount: None
            }
        )));
        let diagnostic = Diagnostic::error("E_TEST", "The field failed validation.")
            .explained(explanation.clone());
        let table = rava_diagnostics::native::Table {
            version: 1,
            sources: vec![],
            sites: vec![],
        };
        let native_json = table.json(&diagnostic, 0).to_string();
        let native_human = table.human(&diagnostic, 0, false);
        let (json, human) = render(explanation);
        for text in [&json, &human, &native_json, &native_human] {
            assert!(!text.contains("secret-token"));
            assert!(!text.contains('\u{1b}'));
        }
        assert!(json.contains("codec.path_segment"));
        assert!(json.contains("codec.element_index"));
        assert!(json.contains("12"));
        let explanation = project(
            FieldIssue::Required,
            [PathSegment::Field("number")],
            origins(),
            Some(&RegisteredSchemaFields { names: &["number"] }),
        )
        .unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(&fact.value, FactValue::Name { spelling, namespace } if spelling == "number" && namespace == "codec.schema_field")));
    }
    #[test]
    fn every_safe_node_kind_and_limit_kind_projects_exact_declared_names() {
        let maximum = Natural::from_u64(0);
        let observed = Natural::from_u64(1);
        for kind in [
            NodeKind::Null,
            NodeKind::Boolean,
            NodeKind::Number,
            NodeKind::String,
            NodeKind::List,
            NodeKind::Object,
        ] {
            let explanation = project(
                FieldIssue::WrongKind {
                    expected: kind,
                    actual: kind,
                },
                [],
                origins(),
                None,
            )
            .unwrap();
            for namespace in ["codec.expected_node_kind", "codec.actual_node_kind"] {
                assert!(explanation.facts.iter().any(|fact| matches!(&fact.value, FactValue::Name { spelling, namespace: actual } if spelling == kind.name() && actual == namespace)));
            }
        }
        for kind in [
            TreeLimitKind::Nodes,
            TreeLimitKind::Depth,
            TreeLimitKind::StringBytes,
            TreeLimitKind::NumberBits,
        ] {
            let explanation = project(
                FieldIssue::LimitExceeded {
                    kind,
                    maximum: &maximum,
                    observed: &observed,
                },
                [],
                origins(),
                None,
            )
            .unwrap();
            assert!(explanation.facts.iter().any(|fact| matches!(&fact.value, FactValue::Bounds { domain, maximum: Some(maximum), observed, .. } if domain == kind.name() && maximum == "0" && observed == "1")));
        }
    }
    #[test]
    fn bounded_path_projection_stops_without_visiting_discarded_suffix() {
        let visited = std::cell::Cell::new(0);
        let path = (0..100_000).map(|_| {
            visited.set(visited.get() + 1);
            PathSegment::Field("protected")
        });
        let explanation = project(FieldIssue::Required, path, origins(), None).unwrap();
        assert!(visited.get() <= 64);
        assert!(explanation.facts.len() <= 64);
        assert!(matches!(
            explanation.facts[0].value,
            FactValue::FailureReason { .. }
        ));
        assert!(explanation.facts.iter().any(|fact| matches!(
            fact.value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                amount: None
            }
        )));
    }
    #[test]
    fn oversized_atomic_quantity_is_omitted_without_clipping_root_identity() {
        let maximum = Natural::from_decimal(&"9".repeat(32_000), 32_768).unwrap();
        let observed = Natural::from_decimal(&"8".repeat(32_000), 32_768).unwrap();
        let explanation = project(
            FieldIssue::LimitExceeded {
                kind: TreeLimitKind::Nodes,
                maximum: &maximum,
                observed: &observed,
            },
            [],
            origins(),
            None,
        )
        .unwrap();
        assert!(matches!(
            explanation.facts[0].value,
            FactValue::FailureReason { .. }
        ));
        assert!(
            explanation
                .facts
                .iter()
                .all(|fact| fact.clipped_fields.is_empty())
        );
        assert!(explanation.facts.iter().any(|fact| matches!(
            fact.value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                amount: None
            }
        )));
        assert!(
            !explanation
                .facts
                .iter()
                .any(|fact| matches!(fact.value, FactValue::Bounds { .. }))
        );
    }
}
