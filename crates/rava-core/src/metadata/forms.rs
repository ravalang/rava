//! Concrete identities are checked against runtime kinds and catalog layouts.
use crate::{
    TypeRole, VerificationError, err,
    resources::{self, Pattern, Schema},
    verification::Check as V,
};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKind};

fn invalid() -> VerificationError {
    err(V::TypeMetadataRequiresADeclaredNominalIdentity)
}
fn primitive(form: &InlineType) -> Option<u32> {
    let InlineType::Named {
        declaration,
        arguments,
        opaque: false,
    } = form
    else {
        return None;
    };
    if declaration.module
        != (ModuleIdentity::Core {
            catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
        })
        || declaration.kind != SymbolKind::Builtin
        || !arguments.is_empty()
        || declaration.name.len() != 1
    {
        return None;
    }
    match declaration.name[0].as_str() {
        "Int" => Some(0),
        "Bool" => Some(1),
        "Unit" => Some(2),
        "Number" => Some(3),
        "String" => Some(4),
        _ => None,
    }
}
fn same_kind<S: Schema>(schema: &S, form: &InlineType, kind: u32) -> bool {
    if kind <= 4 {
        primitive(form) == Some(kind)
    } else {
        schema.type_form(kind) == Some(form)
    }
}
fn registered<S: Schema>(schema: &S, form: &InlineType) -> bool {
    primitive(form).is_some() || schema.form_kind(form).is_some()
}

fn core_contract(name: &str) -> Option<(u8, SymbolKind, usize, bool)> {
    if let Some(shape) = resources::shape(name) {
        let role = if name == "Text" {
            16
        } else {
            match shape.kind {
                "opaque" => 33,
                "record" => 34,
                "variant" => 35,
                _ => return None,
            }
        };
        let kind = match shape.kind {
            "record" => SymbolKind::Record,
            "variant" => SymbolKind::Variant,
            _ => SymbolKind::Builtin,
        };
        return Some((role, kind, shape.generics.len(), shape.kind == "opaque"));
    }
    let (role, arity) = match name {
        "Option" => (1, 1),
        "Outcome" => (2, 2),
        "Pair" => (3, 2),
        "List" => (4, 1),
        "Nat" => (6, 0),
        "Index" => (7, 0),
        "Position" => (8, 0),
        "Set" => (9, 1),
        "Dictionary" => (10, 2),
        "Group" => (11, 2),
        "Assessment" => (13, 1),
        "RuleViolation" => (14, 1),
        "Concern" => (15, 0),
        "RuleEvidence" => (57, 0),
        "DuplicateKey" => (17, 1),
        "DataNode" => (18, 0),
        "DataTree" => (19, 0),
        "FiniteDecimal" => (20, 0),
        "Selector" => (21, 0),
        "SelectorStep" => (22, 0),
        "SelectorError" => (23, 0),
        "SelectionAmbiguity" => (24, 0),
        "Codec" => (25, 1),
        "TreeSchema" => (26, 0),
        "ValidatedTree" => (27, 0),
        "SchemaDiagnostic" => (28, 0),
        "SelectorIssue" => (29, 0),
        "SelectionIssue" => (30, 0),
        "SchemaIssue" => (31, 0),
        "JsonIssue" => (32, 0),
        "Json" => (36, 0),
        "ArithmeticIssue" | "RangeIssue" | "AssessmentIssue" => (0, 0),
        _ => return None,
    };
    Some((
        role,
        SymbolKind::Builtin,
        arity,
        matches!(name, "Set" | "Dictionary" | "Selector" | "Json"),
    ))
}

fn pattern<S: Schema>(schema: &S, kind: u32, expected: &Pattern, bindings: &[(&str, u32)]) -> bool {
    if let Some((_, actual)) = bindings.iter().find(|(name, _)| *name == expected.name) {
        return expected.arguments.is_empty() && *actual == kind;
    }
    if let Some(expected_kind) = match expected.name.as_str() {
        "Int" => Some(0),
        "Bool" => Some(1),
        "Unit" => Some(2),
        "Number" => Some(3),
        "String" => Some(4),
        _ => None,
    } {
        return expected.arguments.is_empty() && expected_kind == kind;
    }
    let Some(nominal) = schema.nominal_ref(kind) else {
        return false;
    };
    matches!(&nominal.declaration.module, ModuleIdentity::Core { catalog_digest } if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST)
        && nominal.declaration.name == [expected.name.as_str()]
        && nominal.arguments.len() == expected.arguments.len()
        && nominal
            .arguments
            .iter()
            .zip(&expected.arguments)
            .all(|(kind, expected)| pattern(schema, *kind, expected, bindings))
}
fn record<S: Schema>(
    schema: &S,
    kind: u32,
    expected: &[(&str, &str)],
    bindings: &[(&str, u32)],
) -> bool {
    let Some(fields) = schema.fields(kind) else {
        return false;
    };
    schema.cases(kind).is_none()
        && fields.len() == expected.len()
        && fields
            .iter()
            .zip(expected)
            .all(|((name, kind), (expected_name, ty))| {
                name == expected_name
                    && pattern(
                        schema,
                        *kind,
                        &Pattern::try_parse(ty).expect("catalog type"),
                        bindings,
                    )
            })
}
fn variant<S: Schema>(
    schema: &S,
    kind: u32,
    expected: &[(&str, &str)],
    bindings: &[(&str, u32)],
) -> bool {
    let Some(cases) = schema.cases(kind) else {
        return false;
    };
    schema.fields(kind).is_none()
        && cases.len() == expected.len()
        && cases
            .iter()
            .zip(expected)
            .all(|((name, kind), (expected_name, ty))| {
                name == expected_name
                    && match kind {
                        None => ty.is_empty(),
                        Some(kind) => {
                            !ty.is_empty()
                                && pattern(
                                    schema,
                                    *kind,
                                    &Pattern::try_parse(ty).expect("catalog type"),
                                    bindings,
                                )
                        }
                    }
            })
}
fn core_layout<S: Schema>(schema: &S, kind: u32, name: &str, arguments: &[u32]) -> bool {
    if let Some(shape) = resources::shape(name) {
        let bindings = shape
            .generics
            .iter()
            .copied()
            .zip(arguments.iter().copied())
            .collect::<Vec<_>>();
        return if shape.kind == "variant" {
            variant(schema, kind, shape.fields, &bindings)
        } else {
            record(schema, kind, shape.fields, &bindings)
        };
    }
    let bindings = ["T", "E"]
        .into_iter()
        .zip(arguments.iter().copied())
        .collect::<Vec<_>>();
    match name {
        "Option" => variant(schema, kind, &[("Present", "T"), ("Absent", "")], &bindings),
        "Outcome" => variant(
            schema,
            kind,
            &[("Perfect", "T"), ("Imperfect", "E")],
            &bindings,
        ),
        "Pair" => record(schema, kind, &[("left", "T"), ("right", "E")], &bindings),
        "List" => {
            let Some(cases) = schema.cases(kind) else {
                return false;
            };
            if cases.len() != 2 || cases[0] != ("Empty".into(), None) || cases[1].0 != "Cons" {
                return false;
            }
            let Some(link) = cases[1].1 else { return false };
            let Some(fields) = schema.fields(link) else {
                return false;
            };
            schema.role(link) == 3
                && fields == [("left".into(), arguments[0]), ("right".into(), kind)]
        }
        "Set" => record(schema, kind, &[("values", "List<T>")], &bindings),
        "Dictionary" => record(schema, kind, &[("entries", "List<Pair<T,E>>")], &bindings),
        "Group" => record(
            schema,
            kind,
            &[("key", "T"), ("items", "List<E>")],
            &bindings,
        ),
        "Assessment" => record(
            schema,
            kind,
            &[("value", "T"), ("concerns", "List<Concern>")],
            &bindings,
        ),
        "RuleViolation" => record(
            schema,
            kind,
            &[
                ("subject", "T"),
                ("rule_name", "String"),
                ("rule_fingerprint", "String"),
                ("explanation", "Text"),
                ("evidence", "RuleEvidence"),
            ],
            &bindings,
        ),
        "RuleEvidence" => record(
            schema,
            kind,
            &[
                ("part", "String"),
                ("checked", "Nat"),
                ("held", "Nat"),
                ("needed", "String"),
                ("positions", "List<Position>"),
            ],
            &bindings,
        ),
        "DuplicateKey" => record(schema, kind, &[("key", "T")], &bindings),
        "ArithmeticIssue" => variant(schema, kind, &[("DivisionByZero", "")], &bindings),
        "RangeIssue" => variant(
            schema,
            kind,
            &[("Negative", ""), ("ZeroPosition", ""), ("OutOfRange", "")],
            &bindings,
        ),
        "AssessmentIssue" => variant(schema, kind, &[("DifferentSubjects", "")], &bindings),
        // These unique roles have no type arguments; their layouts are checked
        // by the existing core/runtime role validators in the same seal pass.
        _ => arguments.is_empty() || name == "Codec",
    }
}

/// Verify the form against the declared kind, its materialized arguments and
/// canonical catalog identity. This runs in both core verification and sealing.
pub fn validate_runtime_type_form<S: Schema>(
    schema: &S,
    kind: u32,
) -> Result<(), VerificationError> {
    let form = schema.type_form(kind).ok_or_else(invalid)?;
    form.encoded_len(65_536).map_err(|_| invalid())?;
    if schema.rule_public(kind).is_some() != matches!(form, InlineType::Validated { .. }) {
        return Err(invalid());
    }
    let role = schema.role(kind);
    let nominal = schema.nominal_ref(kind);
    let valid = match form {
        InlineType::Function {
            parameters, result, ..
        } => {
            role == TypeRole::Function as u8
                && nominal.is_none()
                && parameters.iter().all(|p| registered(schema, &p.ty))
                && registered(schema, result)
        }
        InlineType::Validated { value, .. } => {
            role == TypeRole::Validated as u8
                && nominal.is_none()
                && schema.fields(kind).is_some_and(|fields| {
                    fields.len() == 1 && same_kind(schema, value, fields[0].1)
                })
        }
        InlineType::Named {
            declaration,
            arguments,
            opaque,
        } => {
            let nominal = nominal.ok_or_else(invalid)?;
            if let Some(carrier) = crate::standard::carrier_role(role) {
                declaration.module == nominal.declaration.module
                    && matches!(&declaration.module, ModuleIdentity::Standard { domain, bundle_digest } if domain == carrier.domain && bundle_digest == rava_stdlib::BUNDLE_DIGEST)
                    && declaration.kind == SymbolKind::Alias
                    && declaration.name == [carrier.alias]
                    && nominal.declaration.kind == SymbolKind::Builtin
                    && nominal.declaration.name == [carrier.kernel]
                    && arguments.is_empty()
                    && nominal.arguments.is_empty()
                    && *opaque
            } else {
                let same = declaration == &nominal.declaration
                    && arguments.len() == nominal.arguments.len()
                    && arguments
                        .iter()
                        .zip(&nominal.arguments)
                        .all(|(form, kind)| same_kind(schema, form, *kind));
                same && match &declaration.module {
                    ModuleIdentity::Core { catalog_digest } => {
                        catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST
                            && declaration.name.len() == 1
                            && core_contract(&declaration.name[0]).is_some_and(
                                |(expected_role, expected_kind, arity, expected_opaque)| {
                                    role == expected_role
                                        && declaration.kind == expected_kind
                                        && arguments.len() == arity
                                        && *opaque == expected_opaque
                                },
                            )
                            && core_layout(schema, kind, &declaration.name[0], &nominal.arguments)
                    }
                    ModuleIdentity::Project { .. }
                    | ModuleIdentity::Standalone { .. }
                    | ModuleIdentity::Local { .. }
                    | ModuleIdentity::Published { .. }
                    | ModuleIdentity::Standard { .. } => {
                        role == TypeRole::Nominal as u8
                            && !opaque
                            && match declaration.kind {
                                SymbolKind::Record => {
                                    schema.fields(kind).is_some() && schema.cases(kind).is_none()
                                }
                                SymbolKind::Variant => {
                                    schema.cases(kind).is_some() && schema.fields(kind).is_none()
                                }
                                _ => false,
                            }
                    }
                }
            }
        }
        InlineType::Parameter { .. } | InlineType::Opaque { .. } => false,
    };
    valid.then_some(()).ok_or_else(invalid)
}
