//! Executable case coverage complements the pinned declaration inventory.
use super::families::{self, Declaration, Shape};
use super::*;
use crate::{NO_PAYLOAD, RECORD_KIND_BASE, VARIANT_KIND_BASE};
use rava_core::resources::{self, Pattern};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
use std::collections::BTreeMap;

struct Fixture {
    runtime: Runtime,
    kinds: BTreeMap<String, u32>,
    forms: BTreeMap<u32, InlineType>,
    record: u32,
    variant: u32,
}
impl Fixture {
    fn new() -> Self {
        Self {
            runtime: Runtime::default(),
            kinds: BTreeMap::new(),
            forms: BTreeMap::new(),
            record: RECORD_KIND_BASE,
            variant: VARIANT_KIND_BASE,
        }
    }
    fn ensure(&mut self, pattern: &str) -> u32 {
        self.pattern(&Pattern::try_parse(pattern).unwrap())
    }
    fn pattern(&mut self, pattern: &Pattern) -> u32 {
        if let Some(kind) = match pattern.name.as_str() {
            "Int" => Some(0),
            "Bool" => Some(1),
            "Unit" => Some(2),
            "Number" => Some(3),
            "String" => Some(4),
            _ => None,
        } {
            return kind;
        }
        let arguments: Vec<u32> = pattern.arguments.iter().map(|a| self.pattern(a)).collect();
        let identity = format!("{}{:?}", pattern.name, arguments);
        if let Some(kind) = self.kinds.get(&identity) {
            return *kind;
        }
        let family = families::FAMILIES
            .iter()
            .find(|d| qualified(d.declaration) == pattern.name);
        let carrier = families::CARRIERS
            .iter()
            .find(|d| qualified(d.declaration) == pattern.name);
        let resource = resources::shape(&pattern.name);
        let (declaration, parameters, fields, variant, role) = if let Some(shape) = resource {
            (
                Declaration::Core {
                    name: shape.name,
                    kind: match shape.kind {
                        "variant" => SymbolKind::Variant,
                        "record" => SymbolKind::Record,
                        _ => SymbolKind::Builtin,
                    },
                },
                shape.generics.to_vec(),
                shape
                    .fields
                    .iter()
                    .map(|(n, t)| (*n, (!t.is_empty()).then_some(*t)))
                    .collect(),
                shape.kind == "variant",
                if shape.name == "Text" {
                    16
                } else {
                    match shape.kind {
                        "opaque" => 33,
                        "variant" => 35,
                        _ => 34,
                    }
                },
            )
        } else if let Some((declaration, parameters, shape)) = family
            .map(|d| (d.declaration, d.parameters, d.shape))
            .or_else(|| carrier.map(|d| (d.declaration, d.parameters, d.shape)))
        {
            let role = match declaration.name() {
                "RuleViolation" => 14,
                "Concern" => 15,
                "DuplicateKey" => 17,
                "SelectorError" => 23,
                "SelectionAmbiguity" => 24,
                "SchemaDiagnostic" => 28,
                "SelectorIssue" => 29,
                "SelectionIssue" => 30,
                "SchemaIssue" => 31,
                "JsonIssue" => 32,
                _ => 0,
            };
            let (is_variant, fields) = match shape {
                Shape::Variant(c) => (true, c.iter().map(|c| (c.name, c.payload)).collect()),
                Shape::Record(f) => (false, f.iter().map(|f| (f.name, Some(f.ty))).collect()),
                _ => panic!("scalar handled above"),
            };
            (declaration, parameters.to_vec(), fields, is_variant, role)
        } else {
            let (name, parameters, fields, variant, role) = match pattern.name.as_str() {
                "Nat" => ("Nat", vec![], vec![("value", Some("Int"))], false, 6),
                "Index" => ("Index", vec![], vec![("value", Some("Nat"))], false, 7),
                "Position" => ("Position", vec![], vec![("value", Some("Nat"))], false, 8),
                "RuleEvidence" => (
                    "RuleEvidence",
                    vec![],
                    vec![
                        ("part", Some("String")),
                        ("checked", Some("Nat")),
                        ("held", Some("Nat")),
                        ("needed", Some("String")),
                        ("positions", Some("List<Position>")),
                    ],
                    false,
                    57,
                ),
                "List" => (
                    "List",
                    vec!["T"],
                    vec![("Empty", None), ("Cons", Some("Pair<T,List<T>>"))],
                    true,
                    4,
                ),
                "Pair" => (
                    "Pair",
                    vec!["T", "E"],
                    vec![("left", Some("T")), ("right", Some("E"))],
                    false,
                    3,
                ),
                "Option" => (
                    "Option",
                    vec!["T"],
                    vec![("Present", Some("T")), ("Absent", None)],
                    true,
                    1,
                ),
                "Outcome" => (
                    "Outcome",
                    vec!["T", "E"],
                    vec![("Perfect", Some("T")), ("Imperfect", Some("E"))],
                    true,
                    2,
                ),
                other => panic!("fixture type {other}"),
            };
            (
                Declaration::Core {
                    name,
                    kind: SymbolKind::Builtin,
                },
                parameters,
                fields,
                variant,
                role,
            )
        };
        assert_eq!(parameters.len(), arguments.len(), "{}", pattern.name);
        let kind = if variant {
            let k = self.variant;
            self.variant += 1;
            k
        } else {
            let k = self.record;
            self.record += 1;
            k
        };
        self.kinds.insert(identity, kind);
        // Install identity before recursive layout construction. Inline nominal
        // arguments are finite even when their layouts refer back to this type.
        let key = key(declaration);
        let form = InlineType::Named {
            declaration: key.clone(),
            arguments: arguments.iter().map(|k| self.form(*k)).collect(),
            opaque: resource.is_some_and(|s| s.kind == "opaque"),
        };
        self.forms.insert(kind, form.clone());
        if variant {
            self.runtime
                .variant_schema_begin(kind, fields.len())
                .unwrap();
        } else {
            self.runtime.schema_begin(kind, fields.len()).unwrap();
        }
        let display = format!("Fixture{kind}");
        for scalar in display.chars() {
            if variant {
                self.runtime
                    .variant_schema_name(kind, None, scalar as u32)
                    .unwrap();
            } else {
                self.runtime.schema_name(kind, None, scalar as u32).unwrap();
            }
        }
        let bindings: BTreeMap<&str, Pattern> = parameters
            .iter()
            .copied()
            .zip(pattern.arguments.iter().cloned())
            .collect();
        for (index, (name, ty)) in fields.iter().enumerate() {
            let ty =
                ty.map(|ty| self.pattern(&substitute(Pattern::try_parse(ty).unwrap(), &bindings)));
            for scalar in name.chars() {
                if variant {
                    self.runtime
                        .variant_schema_name(kind, Some(index), scalar as u32)
                        .unwrap();
                } else {
                    self.runtime
                        .schema_name(kind, Some(index), scalar as u32)
                        .unwrap();
                }
            }
            if variant {
                self.runtime
                    .variant_schema_case(kind, index, ty.unwrap_or(NO_PAYLOAD))
                    .unwrap();
            } else {
                self.runtime.schema_field(kind, index, ty.unwrap()).unwrap();
            }
        }
        self.runtime.type_role(kind, role).unwrap();
        for scalar in pattern.name.chars() {
            self.runtime.type_label(kind, scalar as u32).unwrap();
        }
        self.runtime
            .type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: key,
                    arguments,
                    public: true,
                },
            )
            .unwrap();
        self.runtime.type_form(kind, form, None).unwrap();
        kind
    }
    fn form(&self, kind: u32) -> InlineType {
        if kind <= 4 {
            InlineType::Named {
                declaration: SymbolKey {
                    module: ModuleIdentity::Core {
                        catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                    },
                    kind: SymbolKind::Builtin,
                    name: vec![["Int", "Bool", "Unit", "Number", "String"][kind as usize].into()],
                },
                arguments: vec![],
                opaque: false,
            }
        } else {
            self.forms[&kind].clone()
        }
    }
    fn list(&mut self, kind: u32, values: &[u64]) -> u64 {
        let (link, _) = self.runtime.list_shape(kind).unwrap();
        let mut cursor = self.runtime.new_variant(kind, 0, 0, NO_PAYLOAD).unwrap();
        for value in values.iter().rev() {
            let pair = self.runtime.build_record(link, &[*value, cursor]).unwrap();
            cursor = self.runtime.new_variant(kind, 1, pair, link).unwrap();
        }
        cursor
    }
    fn text(&mut self, kind: u32, content: &str) -> u64 {
        let blocks = self.runtime.field_kind(kind, 0).unwrap();
        let (_, block) = self.runtime.list_shape(blocks).unwrap();
        let inlines = self.runtime.payload_kind(block, 0).unwrap();
        let (_, inline) = self.runtime.list_shape(inlines).unwrap();
        let string = self.runtime.allocate_string(content.into()).unwrap();
        let literal = self.runtime.new_variant(inline, 0, string, 4).unwrap();
        let paragraph = self.list(inlines, &[literal]);
        let paragraph = self
            .runtime
            .new_variant(block, 0, paragraph, inlines)
            .unwrap();
        let content = self.list(blocks, &[paragraph]);
        let mut fields = vec![content];
        for index in 1..4 {
            let field = self.runtime.field_kind(kind, index).unwrap();
            fields.push(self.value(field, 0));
        }
        self.runtime.build_record(kind, &fields).unwrap()
    }
    fn natural(&mut self, kind: u32, value: u64) -> u64 {
        let number = self.runtime.allocate(value.into()).unwrap();
        if self.runtime.role(kind) == 6 {
            return self.runtime.build_record(kind, &[number]).unwrap();
        }
        let natural = self.runtime.field_kind(kind, 0).unwrap();
        let natural = self.runtime.build_record(natural, &[number]).unwrap();
        self.runtime.build_record(kind, &[natural]).unwrap()
    }
    fn record_with(&mut self, kind: u32, replacements: &[(usize, u64)]) -> u64 {
        let mut fields = Vec::new();
        for index in 0..self.runtime.schema(kind).unwrap().fields.len() {
            let field_kind = self.runtime.field_kind(kind, index).unwrap();
            fields.push(match replacements.iter().find(|(i, _)| *i == index) {
                Some((_, value)) => *value,
                None => self.value(field_kind, 0),
            });
        }
        self.runtime.build_record(kind, &fields).unwrap()
    }
    fn project(&mut self, value: u64, kind: u32) -> Diagnostic {
        self.runtime
            .project_failure(
                value,
                kind,
                "E_TEST",
                &ProjectionContext {
                    snapshot: None,
                    declaration: None,
                    operation: None,
                },
            )
            .unwrap()
    }
    fn value(&mut self, kind: u32, depth: usize) -> u64 {
        assert!(depth < 64);
        if self.runtime.role(kind) == 16 {
            return self.text(kind, "private-payload-sentinel");
        }
        if self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .is_some_and(|m| m.declaration.name == ["Bytes"])
        {
            return self
                .runtime
                .wrapped_bytes(kind, b"private-payload-sentinel")
                .unwrap();
        }
        match kind {
            0 => self.runtime.allocate(0.into()).unwrap(),
            1 | 2 => 0,
            3 => self
                .runtime
                .allocate_number(num_rational::BigRational::from_integer(0.into()))
                .unwrap(),
            4 => self
                .runtime
                .allocate_string("private-payload-sentinel".into())
                .unwrap(),
            kind if kind >= VARIANT_KIND_BASE => {
                let cases = &self.runtime.variant_schema(kind).unwrap().cases;
                let case = cases
                    .iter()
                    .position(|c| c.payload_kind.is_none_or(|k| k == NO_PAYLOAD))
                    .unwrap_or(0);
                self.case(kind, case, depth + 1)
            }
            _ => {
                let kinds: Vec<u32> = self
                    .runtime
                    .schema(kind)
                    .unwrap()
                    .fields
                    .iter()
                    .map(|f| f.kind.unwrap())
                    .collect();
                let fields: Vec<u64> = kinds
                    .into_iter()
                    .map(|k| self.value(k, depth + 1))
                    .collect();
                self.runtime.build_record(kind, &fields).unwrap()
            }
        }
    }
    fn case(&mut self, kind: u32, case: usize, depth: usize) -> u64 {
        let payload = self.runtime.variant_schema(kind).unwrap().cases[case]
            .payload_kind
            .filter(|k| *k != NO_PAYLOAD);
        let value = payload.map_or(0, |k| self.value(k, depth + 1));
        self.runtime
            .new_variant(kind, case, value, payload.unwrap_or(NO_PAYLOAD))
            .unwrap()
    }
}
fn substitute(mut pattern: Pattern, bindings: &BTreeMap<&str, Pattern>) -> Pattern {
    if let Some(actual) = bindings.get(pattern.name.as_str()) {
        return actual.clone();
    }
    pattern.arguments = pattern
        .arguments
        .into_iter()
        .map(|p| substitute(p, bindings))
        .collect();
    pattern
}
fn qualified(declaration: Declaration) -> String {
    match declaration {
        Declaration::Core { name, .. } => name.into(),
        Declaration::Standard { domain, name, .. } => format!("{domain}.{name}"),
    }
}
fn key(declaration: Declaration) -> SymbolKey {
    match declaration {
        Declaration::Core { name, kind } => SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind,
            name: vec![name.into()],
        },
        Declaration::Standard { domain, name, kind } => SymbolKey {
            module: ModuleIdentity::Standard {
                domain: domain.into(),
                bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            },
            kind,
            name: vec![name.into()],
        },
    }
}

#[test]
fn every_registered_variant_case_projects_its_identity_and_excludes_sensitive_payloads() {
    let context = ProjectionContext {
        snapshot: None,
        declaration: None,
        operation: None,
    };
    let mut variants = 0;
    let mut cases = 0;
    for descriptor in families::FAMILIES {
        let Shape::Variant(members) = descriptor.shape else {
            continue;
        };
        let pattern = if descriptor.parameters.is_empty() {
            qualified(descriptor.declaration)
        } else {
            format!(
                "{}<{}>",
                qualified(descriptor.declaration),
                descriptor
                    .parameters
                    .iter()
                    .map(|p| if *p == "T" { "Int" } else { "String" })
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        let mut fixture = Fixture::new();
        let kind = fixture.ensure(&pattern);
        fixture
            .runtime
            .seal_schemas()
            .unwrap_or_else(|error| panic!("{pattern}: {error:?}"));
        fixture.runtime.enter().unwrap();
        for (index, case) in members.iter().enumerate() {
            let value = fixture.case(kind, index, 0);
            let before = (
                fixture.runtime.live_values(),
                fixture.runtime.charged_bytes(),
            );
            let diagnostic = fixture
                .runtime
                .project_failure(value, kind, "E_TEST", &context)
                .unwrap_or_else(|error| panic!("{pattern}.{}: {error:?}", case.name));
            let facts = &diagnostic.explanation.as_ref().unwrap().facts;
            assert!(
                matches!(&facts[0].value,FactValue::FailureReason{case_identity:Some(identity),..}if identity.key.name.last().unwrap()==case.name),
                "{pattern}.{}: {facts:?}",
                case.name
            );
            let json = rava_diagnostics::diagnostic_json(
                &rava_diagnostics::Sources::default(),
                &diagnostic,
            )
            .to_string();
            let human =
                rava_diagnostics::human(&diagnostic, &rava_diagnostics::Sources::default(), false);
            assert!(
                !json.contains("private-payload-sentinel"),
                "{pattern}.{}",
                case.name
            );
            assert!(
                !human.contains("private-payload-sentinel"),
                "{pattern}.{}",
                case.name
            );
            assert!(facts.iter().all(|fact| fact.origin.is_none()));
            assert_eq!(
                (
                    fixture.runtime.live_values(),
                    fixture.runtime.charged_bytes()
                ),
                before
            );
            cases += 1;
        }
        fixture.runtime.leave(0, 2).unwrap();
        fixture.runtime.finish_test(0, 2).unwrap();
        variants += 1;
    }
    assert_eq!((variants, cases), (33, 129));
}

#[test]
fn nested_failure_wrappers_stop_at_the_shared_depth_limit() {
    let mut fixture = Fixture::new();
    let mut pattern = "ArithmeticIssue".to_owned();
    for _ in 0..12 {
        pattern = format!("Rava.Failure.Failure<{pattern},Unit>");
    }
    let kind = fixture.ensure(&pattern);
    fixture.runtime.seal_schemas().unwrap();
    fixture.runtime.enter().unwrap();
    let value = fixture.value(kind, 0);
    let before = (
        fixture.runtime.live_values(),
        fixture.runtime.charged_bytes(),
    );
    let diagnostic = fixture
        .runtime
        .project_failure(
            value,
            kind,
            "E_TEST",
            &ProjectionContext {
                snapshot: None,
                declaration: None,
                operation: None,
            },
        )
        .unwrap();
    assert!(
        diagnostic
            .explanation
            .unwrap()
            .facts
            .iter()
            .any(|fact| matches!(
                fact.value,
                FactValue::EvidenceOmitted {
                    cause: OmissionCause::Limit,
                    ..
                }
            ))
    );
    assert_eq!(
        (
            fixture.runtime.live_values(),
            fixture.runtime.charged_bytes()
        ),
        before
    );
}

#[test]
fn nested_option_context_stops_before_the_discarded_suffix() {
    let mut fixture = Fixture::new();
    let mut pattern = "String".to_owned();
    for _ in 0..12 {
        pattern = format!("Option<{pattern}>");
    }
    let wrapper = fixture.ensure(&format!("Rava.Failure.Failure<ArithmeticIssue,{pattern}>"));
    fixture.runtime.seal_schemas().unwrap();
    fixture.runtime.enter().unwrap();
    let context_kind = fixture.runtime.field_kind(wrapper, 1).unwrap();
    let mut kinds = Vec::new();
    let mut current = context_kind;
    while current != 4 {
        kinds.push(current);
        current = fixture.runtime.payload_kind(current, 0).unwrap();
    }
    let mut context = fixture
        .runtime
        .allocate_string("private-payload-sentinel".into())
        .unwrap();
    let mut child = 4;
    for kind in kinds.into_iter().rev() {
        context = fixture
            .runtime
            .new_variant(kind, 0, context, child)
            .unwrap();
        child = kind;
    }
    let reason_kind = fixture.runtime.field_kind(wrapper, 0).unwrap();
    let reason = fixture.value(reason_kind, 0);
    let value = fixture
        .runtime
        .build_record(wrapper, &[reason, context])
        .unwrap();
    let diagnostic = fixture
        .runtime
        .project_failure(
            value,
            wrapper,
            "E_TEST",
            &ProjectionContext {
                snapshot: None,
                declaration: None,
                operation: None,
            },
        )
        .unwrap();
    let facts = &diagnostic.explanation.as_ref().unwrap().facts;
    assert!(facts.iter().any(|fact| matches!(
        fact.value,
        FactValue::EvidenceOmitted {
            cause: OmissionCause::Limit,
            ..
        }
    )));
    assert!(facts.len() <= rava_source::evidence::MAX_DEPTH + 3);
    assert!(
        !rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
            .to_string()
            .contains("private-payload-sentinel")
    );
}

#[test]
fn nested_core_payload_requires_the_exact_declaration_kind() {
    for forged in [SymbolKind::Alias, SymbolKind::Record] {
        let mut fixture = Fixture::new();
        let kind = fixture.ensure("Rava.Arguments.ArgumentIssue");
        fixture.runtime.seal_schemas().unwrap();
        fixture.runtime.enter().unwrap();
        let value = fixture.case(kind, 2, 0);
        let index_kind = fixture.runtime.payload_kind(kind, 2).unwrap();
        // Simulate malformed internal metadata after ordinary sealing to isolate
        // the dispatcher's independent admission check from the core verifier.
        fixture
            .runtime
            .metadata
            .get_mut(&index_kind)
            .unwrap()
            .nominal
            .as_mut()
            .unwrap()
            .declaration
            .kind = forged;
        assert!(
            fixture
                .runtime
                .project_failure(
                    value,
                    kind,
                    "E_TEST",
                    &ProjectionContext {
                        snapshot: None,
                        declaration: None,
                        operation: None
                    }
                )
                .is_err()
        );
    }
}

#[test]
fn wrapped_batch_retains_context_before_ordered_independent_results_and_shared_roots() {
    let mut fixture = Fixture::new();
    let wrapper = fixture.ensure("Rava.Failure.Failure<BatchIssues<ArithmeticIssue>,Unit>");
    fixture.runtime.seal_schemas().unwrap();
    fixture.runtime.enter().unwrap();
    let batch = fixture.runtime.field_kind(wrapper, 0).unwrap();
    let list = fixture.runtime.field_kind(batch, 0).unwrap();
    let (link, indexed) = fixture.runtime.list_shape(list).unwrap();
    let index_kind = fixture.runtime.field_kind(indexed, 0).unwrap();
    let nat_kind = fixture.runtime.field_kind(index_kind, 0).unwrap();
    let reason_kind = fixture.runtime.field_kind(indexed, 1).unwrap();
    let reason = fixture.case(reason_kind, 0, 0);
    let mut cursor = fixture.runtime.new_variant(list, 0, 0, NO_PAYLOAD).unwrap();
    for ordinal in [7, 3] {
        let number = fixture.runtime.allocate(ordinal.into()).unwrap();
        let nat = fixture.runtime.build_record(nat_kind, &[number]).unwrap();
        let index = fixture.runtime.build_record(index_kind, &[nat]).unwrap();
        let item = fixture
            .runtime
            .build_record(indexed, &[index, reason])
            .unwrap();
        let pair = fixture.runtime.build_record(link, &[item, cursor]).unwrap();
        cursor = fixture.runtime.new_variant(list, 1, pair, link).unwrap();
    }
    let batch_value = fixture.runtime.build_record(batch, &[cursor]).unwrap();
    let value = fixture
        .runtime
        .build_record(wrapper, &[batch_value, 0])
        .unwrap();
    let diagnostic = fixture
        .runtime
        .project_failure(
            value,
            wrapper,
            "E_TEST",
            &ProjectionContext {
                snapshot: None,
                declaration: None,
                operation: None,
            },
        )
        .unwrap();
    let explanation = diagnostic.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    let facts = &explanation.facts;
    assert!(matches!(
        facts[0].value,
        FactValue::FailureReason {
            case_identity: None,
            ..
        }
    ));
    assert!(matches!(facts[1].value, FactValue::FailureContext { .. }));
    let quantities: Vec<_> = facts
        .iter()
        .filter_map(|fact| match &fact.value {
            FactValue::Bounds { observed, .. } => Some(observed.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(quantities, ["3", "7"]);
    let related: Vec<_> = facts
        .iter()
        .filter_map(|fact| match fact.value {
            FactValue::RelatedFailure {
                relation: rava_source::evidence::FailureRelation::Concurrent,
                root_fact,
            } => Some(root_fact),
            _ => None,
        })
        .collect();
    assert_eq!(related.len(), 2);
    assert_eq!(related[0], related[1]);
    assert!(related[0] > 1);
    assert!(explanation.causes.is_empty());
    let roots = facts
        .iter()
        .filter(|fact| matches!(fact.value, FactValue::FailureReason { .. }))
        .count();
    assert_eq!(roots, 2);
}

#[test]
fn record_reasons_have_no_fabricated_case_and_protect_unselected_fields() {
    for pattern in [
        "RuleViolation<String>",
        "DuplicateKey<String>",
        "BatchIssues<String>",
        "Concern",
    ] {
        let mut fixture = Fixture::new();
        let kind = fixture.ensure(pattern);
        fixture.runtime.seal_schemas().unwrap();
        fixture.runtime.enter().unwrap();
        let value = fixture.value(kind, 0);
        let diagnostic = fixture.project(value, kind);
        let explanation = diagnostic.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert!(
            matches!(
                explanation.facts[0].value,
                FactValue::FailureReason {
                    case_identity: None,
                    ..
                }
            ),
            "{pattern}"
        );
        assert!(
            !rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
                .to_string()
                .contains("private-payload-sentinel"),
            "{pattern}"
        );
        assert!(
            !explanation
                .facts
                .iter()
                .any(|fact| matches!(fact.value, FactValue::PopulationObservation { .. }))
        );
    }
}

#[test]
fn rule_and_concern_preserve_checked_explanations_with_clipping_and_private_protection() {
    for pattern in ["RuleViolation<String>", "Concern"] {
        for (public, fabricated, scalars) in [
            (true, false, 4096),
            (true, false, 4097),
            (false, false, 4097),
            (true, true, 4097),
        ] {
            let mut fixture = Fixture::new();
            let kind = fixture.ensure(pattern);
            fixture
                .runtime
                .type_rule(rava_core::RuleMetadata {
                    key: SymbolKey {
                        module: ModuleIdentity::Standalone {
                            domain: Some("Checks".into()),
                        },
                        kind: SymbolKind::Rule,
                        name: vec!["has public meaning".into()],
                    },
                    fingerprint: "a".repeat(64),
                    public,
                    subject: 4,
                })
                .unwrap();
            fixture.runtime.seal_schemas().unwrap();
            fixture.runtime.enter().unwrap();
            let offset = usize::from(pattern.starts_with("RuleViolation"));
            let explanation_kind = fixture.runtime.field_kind(kind, offset + 2).unwrap();
            let explanation = fixture.text(explanation_kind, &"😀".repeat(scalars));
            let name = fixture
                .runtime
                .allocate_string(
                    if fabricated {
                        "Checks.fabricated"
                    } else {
                        "Checks.has public meaning"
                    }
                    .into(),
                )
                .unwrap();
            let fingerprint = fixture.runtime.allocate_string("a".repeat(64)).unwrap();
            let mut fields = Vec::new();
            if offset == 1 {
                fields.push(
                    fixture
                        .runtime
                        .allocate_string("private subject sentinel".into())
                        .unwrap(),
                );
            }
            let evidence_kind = fixture.runtime.field_kind(kind, offset + 3).unwrap();
            let evidence = fixture.value(evidence_kind, 0);
            fields.extend([name, fingerprint, explanation, evidence]);
            let value = fixture.runtime.build_record(kind, &fields).unwrap();
            let before = (
                fixture.runtime.live_values(),
                fixture.runtime.charged_bytes(),
            );
            let diagnostic = fixture.project(value, kind);
            let facts = &diagnostic.explanation.as_ref().unwrap().facts;
            assert_eq!(
                (
                    fixture.runtime.live_values(),
                    fixture.runtime.charged_bytes()
                ),
                before
            );
            if public && !fabricated {
                assert_eq!(diagnostic.notes, ["😀".repeat(4096)]);
                assert_eq!(diagnostic.presentation_clipping.notes, [scalars > 4096]);
                assert!(facts.iter().any(|fact| matches!(&fact.value, FactValue::RuleResult { name, fingerprint, passed: false } if name == "Checks.has public meaning" && fingerprint == &"a".repeat(64))));
            } else {
                assert!(diagnostic.notes.is_empty());
                assert!(
                    !facts
                        .iter()
                        .any(|fact| matches!(fact.value, FactValue::RuleResult { .. }))
                );
            }
            assert!(
                !facts
                    .iter()
                    .any(|fact| matches!(fact.value, FactValue::PopulationObservation { .. }))
            );
            let rendered = rava_diagnostics::diagnostic_json(
                &rava_diagnostics::Sources::default(),
                &diagnostic,
            )
            .to_string();
            assert!(!rendered.contains("private subject sentinel"));
            assert!(!rendered.contains("private-payload-sentinel"));
            assert!(!rendered.contains("fabricated"));
            if !public {
                assert!(!rendered.contains("has public meaning"));
            }
        }
    }
}

#[test]
fn retained_write_service_and_persistence_states_remain_distinct() {
    use rava_source::evidence::{PersistenceProgress, ServiceProgress, WriteProgress};
    for case in 0..3 {
        let mut fixture = Fixture::new();
        let issue = fixture.ensure("FileWriteIssue");
        fixture.runtime.seal_schemas().unwrap();
        fixture.runtime.enter().unwrap();
        let state_kind = fixture.runtime.payload_kind(issue, 5).unwrap();
        let state = fixture.case(state_kind, case, 0);
        let value = fixture
            .runtime
            .new_variant(issue, 5, state, state_kind)
            .unwrap();
        let diagnostic = fixture.project(value, issue);
        let progress: Vec<_> = diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .filter_map(|f| match &f.value {
                FactValue::WriteProgress { state } => Some(state),
                _ => None,
            })
            .collect();
        assert_eq!(progress.len(), 1);
        assert!(matches!(
            (case, progress[0]),
            (0, WriteProgress::NoWrite)
                | (1, WriteProgress::PartialWrite { .. })
                | (2, WriteProgress::CommitUnknown)
        ));
        assert!(
            !diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .facts
                .iter()
                .any(|f| matches!(
                    f.value,
                    FactValue::ServiceProgress { .. } | FactValue::PersistenceProgress { .. }
                ))
        );
        assert!(
            !rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
                .to_string()
                .contains("private-payload-sentinel")
        );
    }
    for case in 0..4 {
        let mut fixture = Fixture::new();
        let issue = fixture.ensure("MailIssue");
        fixture.runtime.seal_schemas().unwrap();
        fixture.runtime.enter().unwrap();
        let state_kind = fixture.runtime.payload_kind(issue, 6).unwrap();
        let state = fixture.case(state_kind, case, 0);
        let value = fixture
            .runtime
            .new_variant(issue, 6, state, state_kind)
            .unwrap();
        let diagnostic = fixture.project(value, issue);
        let progress: Vec<_> = diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .filter_map(|f| match f.value {
                FactValue::ServiceProgress {
                    state,
                    receipt_present,
                } => Some((state, receipt_present)),
                _ => None,
            })
            .collect();
        assert_eq!(
            progress,
            [(
                [
                    ServiceProgress::NotSubmitted,
                    ServiceProgress::Rejected,
                    ServiceProgress::Acknowledged,
                    ServiceProgress::Unknown
                ][case],
                case == 2
            )]
        );
        assert!(
            !diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .facts
                .iter()
                .any(|f| matches!(
                    f.value,
                    FactValue::WriteProgress { .. } | FactValue::PersistenceProgress { .. }
                ))
        );
        assert!(
            !rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
                .to_string()
                .contains("private-payload-sentinel")
        );
    }
    for case in 0..3 {
        let mut fixture = Fixture::new();
        let wrapper = fixture.ensure("Rava.Failure.Failure<ArithmeticIssue,WriteReceipt>");
        fixture.runtime.seal_schemas().unwrap();
        fixture.runtime.enter().unwrap();
        let reason_kind = fixture.runtime.field_kind(wrapper, 0).unwrap();
        let reason = fixture.value(reason_kind, 0);
        let receipt = fixture.runtime.field_kind(wrapper, 1).unwrap();
        let mut fields = Vec::new();
        for index in 0..5 {
            let kind = fixture.runtime.field_kind(receipt, index).unwrap();
            fields.push(if index == 3 {
                fixture.case(kind, case, 0)
            } else {
                fixture.value(kind, 0)
            });
        }
        let receipt = fixture.runtime.build_record(receipt, &fields).unwrap();
        let value = fixture
            .runtime
            .build_record(wrapper, &[reason, receipt])
            .unwrap();
        let diagnostic = fixture.project(value, wrapper);
        let progress: Vec<_> = diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .filter_map(|f| match f.value {
                FactValue::PersistenceProgress { completed } => Some(completed),
                _ => None,
            })
            .collect();
        assert_eq!(
            progress,
            [[
                PersistenceProgress::Accepted,
                PersistenceProgress::Written,
                PersistenceProgress::Durable
            ][case]]
        );
        assert!(
            !diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .facts
                .iter()
                .any(|f| matches!(
                    f.value,
                    FactValue::WriteProgress { .. } | FactValue::ServiceProgress { .. }
                ))
        );
        assert!(
            !rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
                .to_string()
                .contains("private-payload-sentinel")
        );
    }
}

#[test]
fn codec_context_retains_segment_kinds_and_exact_index_without_field_names() {
    let mut fixture = Fixture::new();
    let wrapper =
        fixture.ensure("Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>");
    fixture.runtime.seal_schemas().unwrap();
    fixture.runtime.enter().unwrap();
    let issue_kind = fixture.runtime.field_kind(wrapper, 0).unwrap();
    let reason = fixture.case(issue_kind, 0, 0);
    let context = fixture.runtime.field_kind(wrapper, 1).unwrap();
    let list = fixture.runtime.field_kind(context, 0).unwrap();
    let (_, segment) = fixture.runtime.list_shape(list).unwrap();
    let name = fixture
        .runtime
        .allocate_string("protected schema field sentinel".into())
        .unwrap();
    let field = fixture.runtime.new_variant(segment, 0, name, 4).unwrap();
    let index_kind = fixture.runtime.payload_kind(segment, 1).unwrap();
    let nat_kind = fixture.runtime.field_kind(index_kind, 0).unwrap();
    let number = fixture
        .runtime
        .allocate(num_bigint::BigInt::from(9_007_199_254_740_993u64))
        .unwrap();
    let nat = fixture.runtime.build_record(nat_kind, &[number]).unwrap();
    let index = fixture.runtime.build_record(index_kind, &[nat]).unwrap();
    let element = fixture
        .runtime
        .new_variant(segment, 1, index, index_kind)
        .unwrap();
    let path = fixture.list(list, &[field, element]);
    let context = fixture.runtime.build_record(context, &[path]).unwrap();
    let value = fixture
        .runtime
        .build_record(wrapper, &[reason, context])
        .unwrap();
    let diagnostic = fixture.project(value, wrapper);
    let rendered =
        rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
            .to_string();
    assert!(rendered.contains("9007199254740993"));
    assert!(rendered.contains("Field"));
    assert!(rendered.contains("Element"));
    assert!(!rendered.contains("protected schema field sentinel"));
    assert!(
        diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(
                f.value,
                FactValue::EvidenceOmitted {
                    cause: OmissionCause::Protected,
                    ..
                }
            ))
    );
    diagnostic.explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn incomplete_service_causes_precede_context_and_pending_receipts_do_not_infer_commitment() {
    for (family, termination_field, commitment_field) in [
        ("SpeechIssue", 2, 3),
        ("TextServiceIssue", 2, 3),
        ("MailIssue", 1, 2),
    ] {
        let mut fixture = Fixture::new();
        let wrapper = fixture.ensure(&format!("Rava.Failure.Failure<{family},Unit>"));
        fixture.runtime.seal_schemas().unwrap();
        fixture.runtime.enter().unwrap();
        let issue = fixture.runtime.field_kind(wrapper, 0).unwrap();
        let partial = fixture.runtime.payload_kind(issue, 8).unwrap();
        let termination = fixture
            .runtime
            .field_kind(partial, termination_field)
            .unwrap();
        let commitment = fixture
            .runtime
            .field_kind(partial, commitment_field)
            .unwrap();
        let cases = fixture
            .runtime
            .variant_schema(termination)
            .unwrap()
            .cases
            .len();
        for case in 0..cases {
            let cause = fixture.case(termination, case, 0);
            let state = fixture.case(commitment, 3, 0);
            let partial_value = fixture.record_with(
                partial,
                &[(termination_field, cause), (commitment_field, state)],
            );
            let issue_value = fixture
                .runtime
                .new_variant(issue, 8, partial_value, partial)
                .unwrap();
            let value = fixture
                .runtime
                .build_record(wrapper, &[issue_value, 0])
                .unwrap();
            let diagnostic = fixture.project(value, wrapper);
            let explanation = diagnostic.explanation.as_ref().unwrap();
            explanation.validate().unwrap();
            assert_eq!(explanation.causes, [(0, 1)]);
            assert!(matches!(
                explanation.facts[1].value,
                FactValue::FailureReason {
                    case_identity: Some(_),
                    ..
                }
            ));
            let context = explanation
                .facts
                .iter()
                .position(|f| matches!(f.value, FactValue::FailureContext { .. }))
                .unwrap();
            assert!(context > 1);
            assert!(explanation.facts.iter().any(|f| matches!(
                f.value,
                FactValue::ServiceProgress {
                    state: rava_source::evidence::ServiceProgress::Unknown,
                    receipt_present: false
                }
            )));
            assert!(
                !rava_diagnostics::diagnostic_json(
                    &rava_diagnostics::Sources::default(),
                    &diagnostic
                )
                .to_string()
                .contains("private-payload-sentinel")
            );
        }
    }
    let mut fixture = Fixture::new();
    let issue = fixture.ensure("SpeechIssue");
    fixture.runtime.seal_schemas().unwrap();
    fixture.runtime.enter().unwrap();
    let pending = fixture.runtime.payload_kind(issue, 11).unwrap();
    let child = fixture.runtime.field_kind(pending, 1).unwrap();
    for case in 0..fixture.runtime.variant_schema(child).unwrap().cases.len() {
        let cause = fixture.case(child, case, 0);
        let pending_value = fixture.record_with(pending, &[(1, cause)]);
        let value = fixture
            .runtime
            .new_variant(issue, 11, pending_value, pending)
            .unwrap();
        let diagnostic = fixture.project(value, issue);
        let explanation = diagnostic.explanation.as_ref().unwrap();
        assert_eq!(explanation.causes, [(0, 1)]);
        assert!(
            !explanation
                .facts
                .iter()
                .any(|f| matches!(f.value, FactValue::ServiceProgress { .. }))
        );
        assert!(
            !rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
                .to_string()
                .contains("private-payload-sentinel")
        );
    }
}

#[test]
fn task_progress_preserves_observed_indices_and_independent_failure_without_population_trace() {
    let mut fixture = Fixture::new();
    let wrapper = fixture.ensure("Rava.Failure.Failure<TaskIssue<String,ArithmeticIssue>,Unit>");
    fixture.runtime.seal_schemas().unwrap();
    fixture.runtime.enter().unwrap();
    let issue = fixture.runtime.field_kind(wrapper, 0).unwrap();
    let batch = fixture.runtime.payload_kind(issue, 2).unwrap();
    let total_kind = fixture.runtime.field_kind(batch, 0).unwrap();
    let total = fixture.natural(total_kind, 9);
    let settled_list = fixture.runtime.field_kind(batch, 1).unwrap();
    let (_, indexed) = fixture.runtime.list_shape(settled_list).unwrap();
    let index_kind = fixture.runtime.field_kind(indexed, 0).unwrap();
    let outcome = fixture.runtime.field_kind(indexed, 1).unwrap();
    let failure_kind = fixture.runtime.payload_kind(outcome, 1).unwrap();
    let failure = fixture.value(failure_kind, 0);
    let failed = fixture
        .runtime
        .new_variant(outcome, 1, failure, failure_kind)
        .unwrap();
    let index = fixture.natural(index_kind, 2);
    let failed = fixture
        .runtime
        .build_record(indexed, &[index, failed])
        .unwrap();
    let success = fixture
        .runtime
        .allocate_string("private successful task sentinel".into())
        .unwrap();
    let success = fixture.runtime.new_variant(outcome, 0, success, 4).unwrap();
    let index = fixture.natural(index_kind, 1);
    let success = fixture
        .runtime
        .build_record(indexed, &[index, success])
        .unwrap();
    let settled = fixture.list(settled_list, &[failed, success]);
    let unstarted_list = fixture.runtime.field_kind(batch, 2).unwrap();
    let unstarted = fixture.natural(index_kind, 7);
    let unstarted = fixture.list(unstarted_list, &[unstarted]);
    let interruptions_list = fixture.runtime.field_kind(batch, 3).unwrap();
    let (_, interruption) = fixture.runtime.list_shape(interruptions_list).unwrap();
    let index = fixture.natural(index_kind, 4);
    let commitment = fixture.runtime.field_kind(interruption, 2).unwrap();
    let commitment = fixture.case(commitment, 3, 0);
    let interrupted = fixture.record_with(interruption, &[(0, index), (2, commitment), (3, 1)]);
    let interrupted = fixture.list(interruptions_list, &[interrupted]);
    let batch_value = fixture.record_with(
        batch,
        &[(0, total), (1, settled), (2, unstarted), (3, interrupted)],
    );
    let issue_value = fixture
        .runtime
        .new_variant(issue, 2, batch_value, batch)
        .unwrap();
    let value = fixture
        .runtime
        .build_record(wrapper, &[issue_value, 0])
        .unwrap();
    let before = (
        fixture.runtime.live_values(),
        fixture.runtime.charged_bytes(),
    );
    let diagnostic = fixture.project(value, wrapper);
    assert_eq!(
        (
            fixture.runtime.live_values(),
            fixture.runtime.charged_bytes()
        ),
        before
    );
    let explanation = diagnostic.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    let quantities: Vec<_> = explanation
        .facts
        .iter()
        .filter_map(|f| match &f.value {
            FactValue::Bounds {
                domain, observed, ..
            } => Some((domain.as_str(), observed.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        quantities,
        [
            ("task total", "9"),
            ("unstarted task index", "7"),
            ("interrupted task index", "4"),
            ("settled task index", "2"),
            ("settled task index", "1")
        ]
    );
    let context = explanation
        .facts
        .iter()
        .position(|f| matches!(f.value, FactValue::FailureContext { .. }))
        .unwrap();
    let related = explanation
        .facts
        .iter()
        .position(|f| matches!(f.value, FactValue::RelatedFailure { .. }))
        .unwrap();
    assert!(context < related);
    assert!(explanation.causes.is_empty());
    assert_eq!(
        explanation
            .facts
            .iter()
            .filter(|f| matches!(f.value, FactValue::RelatedFailure { .. }))
            .count(),
        1
    );
    assert!(
        !explanation
            .facts
            .iter()
            .any(|f| matches!(f.value, FactValue::PopulationObservation { .. }))
    );
    let json =
        rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
            .to_string();
    assert!(json.contains("acknowledged"));
    assert!(!json.contains("private-payload-sentinel"));
    assert!(!json.contains("private successful task sentinel"));
}
