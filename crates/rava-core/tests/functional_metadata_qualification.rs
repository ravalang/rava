//! Independent validation of functional roles on normalized record/variant layouts.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};

fn span() -> Span {
    SourceStore::default()
        .add("functional-layout.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
fn record(name: &str, fields: &[(&str, Type)]) -> RecordType {
    let span = span();
    RecordType {
        name: name.into(),
        span,
        fields: fields
            .iter()
            .map(|(name, ty)| RecordField {
                name: (*name).into(),
                ty: *ty,
                span,
            })
            .collect(),
    }
}
fn variant(name: &str, cases: &[(&str, Option<Type>)]) -> VariantType {
    let span = span();
    VariantType {
        name: name.into(),
        span,
        cases: cases
            .iter()
            .map(|(name, payload)| VariantCase {
                name: (*name).into(),
                payload: *payload,
                span,
            })
            .collect(),
    }
}
fn meta(ty: Type, role: TypeRole, label: &str) -> TypeMetadata {
    TypeMetadata {
        semantics: None,
        nominal: None,
        form: None,
        rule_public: None,
        ty,
        role,
        display_name: label.into(),
    }
}
fn check(
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
) -> Result<VerifiedProgram, VerificationError> {
    verify_with_metadata(vec![], records, variants, metadata)
}
fn comparison(ty: Type) -> Function {
    let span = span();
    Function {
        name: "compare".into(),
        span,
        effects: 0,
        result_type: Type::Bool,
        parameters: vec![
            Parameter {
                label: "left".into(),
                register: Register(0),
                ty,
                span,
            },
            Parameter {
                label: "right".into(),
                register: Register(1),
                ty,
                span,
            },
        ],
        registers: vec![
            RegisterInfo {
                ty,
                span,
                name: None,
            },
            RegisterInfo {
                ty,
                span,
                name: None,
            },
            RegisterInfo {
                ty: Type::Bool,
                span,
                name: None,
            },
        ],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(2),
                operation: Operation::Compare(Comparison::Equal, Register(0), Register(1)),
                span,
            }],
            terminator: Terminator::Return(Register(2)),
        }],
    }
}
#[test]
fn option_outcome_and_pair_roles_keep_their_declared_payloads() {
    let records = vec![record(
        "PairValue",
        &[("left", Type::Int), ("right", Type::String)],
    )];
    let variants = vec![
        variant(
            "Optional",
            &[
                ("Present", Some(Type::Record(RecordId(0)))),
                ("Absent", None),
            ],
        ),
        variant(
            "ResultValue",
            &[
                ("Perfect", Some(Type::Record(RecordId(0)))),
                ("Imperfect", Some(Type::String)),
            ],
        ),
    ];
    let metadata = vec![
        meta(
            Type::Record(RecordId(0)),
            TypeRole::Pair,
            "Pair of Int and String",
        ),
        meta(
            Type::Variant(VariantId(0)),
            TypeRole::Option,
            "Option of (Pair of Int and String)",
        ),
        meta(
            Type::Variant(VariantId(1)),
            TypeRole::Outcome,
            "Outcome of (Pair of Int and String) because String",
        ),
    ];
    let program = check(records, variants, metadata).unwrap();
    assert_eq!(
        program.type_name(Type::Variant(VariantId(0))),
        "Option of (Pair of Int and String)"
    );
    assert_eq!(program.metadata().len(), 3);
}
#[test]
fn list_role_requires_its_own_recursive_pair_tail() {
    let list = Type::Variant(VariantId(0));
    let link = Type::Record(RecordId(0));
    let records = vec![record("LinkValue", &[("left", Type::Int), ("right", list)])];
    let variants = vec![variant(
        "ListValue",
        &[("Empty", None), ("Cons", Some(link))],
    )];
    let metadata = vec![
        meta(list, TypeRole::List, "List of Int"),
        meta(link, TypeRole::Pair, "Pair of Int and (List of Int)"),
    ];
    assert!(check(records.clone(), variants.clone(), metadata.clone()).is_ok());
    let mut reversed = metadata.clone();
    reversed.reverse();
    assert!(check(records.clone(), variants.clone(), reversed).is_ok());
    let mut wrong = records.clone();
    wrong[0].fields[1].ty = Type::Int;
    assert!(check(wrong, variants.clone(), metadata.clone()).is_err());
    let mut missing_role = metadata.clone();
    missing_role.pop();
    assert!(check(records.clone(), variants.clone(), missing_role).is_err());
    let mut wrong_name = records;
    wrong_name[0].fields[1].name = "tail".into();
    assert!(check(wrong_name, variants, metadata).is_err());
}
#[test]
fn cross_list_tails_cannot_share_the_wrong_element_instance() {
    let first = Type::Variant(VariantId(0));
    let second = Type::Variant(VariantId(1));
    let link = Type::Record(RecordId(0));
    let records = vec![
        record("FirstLink", &[("left", Type::Int), ("right", second)]),
        record("SecondLink", &[("left", Type::String), ("right", second)]),
    ];
    let variants = vec![
        variant("FirstList", &[("Empty", None), ("Cons", Some(link))]),
        variant(
            "SecondList",
            &[("Empty", None), ("Cons", Some(Type::Record(RecordId(1))))],
        ),
    ];
    let metadata = vec![
        meta(first, TypeRole::List, "List of Int"),
        meta(second, TypeRole::List, "List of String"),
        meta(link, TypeRole::Pair, "FirstLink"),
        meta(Type::Record(RecordId(1)), TypeRole::Pair, "SecondLink"),
    ];
    assert!(check(records, variants, metadata).is_err());
}
#[test]
fn nullary_and_payload_roles_reject_wrong_case_shapes() {
    let ty = Type::Variant(VariantId(0));
    for (role, cases) in [
        (
            TypeRole::Option,
            vec![("Absent", None), ("Present", Some(Type::Int))],
        ),
        (TypeRole::Option, vec![("Present", None), ("Absent", None)]),
        (
            TypeRole::Option,
            vec![("Present", Some(Type::Int)), ("Absent", Some(Type::Int))],
        ),
        (
            TypeRole::Outcome,
            vec![("Perfect", Some(Type::Int)), ("Imperfect", None)],
        ),
        (
            TypeRole::Outcome,
            vec![("Perfect", Some(Type::Int)), ("Wrong", Some(Type::Int))],
        ),
        (
            TypeRole::List,
            vec![("Empty", None), ("Cons", Some(Type::Int))],
        ),
        (TypeRole::Function, vec![("Invalid", Some(Type::Int))]),
        (
            TypeRole::Function,
            vec![("Invalid", None), ("Closure", Some(Type::Int))],
        ),
    ] {
        assert!(
            check(
                vec![],
                vec![variant("Wrong", &cases)],
                vec![meta(ty, role, "Wrong")]
            )
            .is_err()
        );
    }
}
#[test]
fn product_roles_require_record_layouts() {
    let record_ty = Type::Record(RecordId(0));
    let variant_ty = Type::Variant(VariantId(0));
    let records = vec![record("Value", &[("value", Type::Int)])];
    let variants = vec![variant("Choice", &[("Empty", None)])];
    for role in [
        TypeRole::Pair,
        TypeRole::Nat,
        TypeRole::Index,
        TypeRole::Position,
    ] {
        assert!(
            check(
                records.clone(),
                variants.clone(),
                vec![meta(variant_ty, role, "Wrong")]
            )
            .is_err()
        );
    }
    for role in [
        TypeRole::Option,
        TypeRole::Outcome,
        TypeRole::List,
        TypeRole::Function,
    ] {
        assert!(
            check(
                records.clone(),
                variants.clone(),
                vec![meta(record_ty, role, "Wrong")]
            )
            .is_err()
        );
    }
}
#[test]
fn natural_index_and_position_roles_form_checked_layers() {
    let nat = Type::Record(RecordId(0));
    let index = Type::Record(RecordId(1));
    let position = Type::Record(RecordId(2));
    let records = vec![
        record("Natural", &[("value", Type::Int)]),
        record("Offset", &[("value", nat)]),
        record("Ordinal", &[("value", nat)]),
    ];
    let metadata = vec![
        meta(position, TypeRole::Position, "Position"),
        meta(index, TypeRole::Index, "Index"),
        meta(nat, TypeRole::Nat, "Nat"),
    ];
    assert!(check(records.clone(), vec![], metadata.clone()).is_ok());
    let mut wrong = records.clone();
    wrong[0].fields[0].ty = Type::Bool;
    assert!(check(wrong, vec![], metadata.clone()).is_err());
    let mut wrong = records;
    wrong[1].fields[0].ty = position;
    assert!(check(wrong, vec![], metadata).is_err());
}
#[test]
fn metadata_must_identify_one_existing_aggregate() {
    let records = vec![record("Value", &[("value", Type::Int)])];
    for ty in [
        Type::Int,
        Type::Bool,
        Type::Record(RecordId(1)),
        Type::Variant(VariantId(0)),
    ] {
        assert!(
            check(
                records.clone(),
                vec![],
                vec![meta(ty, TypeRole::Nominal, "Value")]
            )
            .is_err()
        );
    }
    let m = meta(Type::Record(RecordId(0)), TypeRole::Nominal, "Value");
    assert!(check(records, vec![], vec![m.clone(), m]).is_err());
    // Roles 58 and 59 are the HTTP and database grants' carriers; 57 is not assigned on this
    // line.
    for code in (0..=56).chain([58, 59]) {
        assert_eq!(TypeRole::from_code(code).unwrap() as u8, code);
    }
    for code in (57..=57).chain(60..=255) {
        assert!(TypeRole::from_code(code).is_err());
    }
    for (code, role) in [
        (51, TypeRole::Pattern),
        (52, TypeRole::Replacement),
        (53, TypeRole::Url),
        (54, TypeRole::HeaderName),
        (55, TypeRole::HeaderValue),
        (56, TypeRole::Cookie),
    ] {
        assert_eq!(TypeRole::from_code(code).unwrap(), role);
    }
}
#[test]
fn metadata_display_labels_are_bounded_and_valid_text() {
    let records = vec![record("Value", &[("value", Type::Int)])];
    let ty = Type::Record(RecordId(0));
    for label in [
        "".to_string(),
        "hidden\nline".to_string(),
        "bad\0name".to_string(),
        "x".repeat(16385),
    ] {
        assert!(
            check(
                records.clone(),
                vec![],
                vec![meta(ty, TypeRole::Nominal, &label)]
            )
            .is_err()
        );
    }
    assert!(
        check(
            records.clone(),
            vec![],
            vec![meta(ty, TypeRole::Nominal, "Box of (String)")]
        )
        .is_ok()
    );
    assert!(
        check(
            records,
            vec![],
            vec![meta(ty, TypeRole::Nominal, "x".repeat(16384).as_str())]
        )
        .is_ok()
    );
}
#[test]
fn function_metadata_blocks_even_identity_comparison() {
    let ty = Type::Variant(VariantId(0));
    let variants = vec![variant("Callable", &[("Invalid", None), ("Closure", None)])];
    assert!(
        verify_with_metadata(
            vec![comparison(ty)],
            vec![],
            variants.clone(),
            vec![meta(
                ty,
                TypeRole::Function,
                "Function () ret (Int) requires []"
            )]
        )
        .is_err()
    );
    assert!(verify_with_data(vec![comparison(ty)], vec![], variants).is_ok());
}
#[test]
fn function_comparison_restriction_propagates_through_recursive_containers() {
    let callable = Type::Variant(VariantId(0));
    let optional = Type::Variant(VariantId(1));
    let recursive = Type::Record(RecordId(1));
    let records = vec![
        record("Holder", &[("callback", callable)]),
        record(
            "Recursive",
            &[
                ("holder", Type::Record(RecordId(0))),
                ("next", Type::Variant(VariantId(2))),
            ],
        ),
    ];
    let variants = vec![
        variant("Callable", &[("Invalid", None), ("Closure", None)]),
        variant("Optional", &[("Present", Some(callable)), ("Absent", None)]),
        variant("Next", &[("Done", None), ("More", Some(recursive))]),
    ];
    let metadata = vec![
        meta(callable, TypeRole::Function, "Function"),
        meta(optional, TypeRole::Option, "Option of Function"),
    ];
    for ty in [
        callable,
        optional,
        Type::Record(RecordId(0)),
        recursive,
        Type::Variant(VariantId(2)),
    ] {
        assert!(
            verify_with_metadata(
                vec![comparison(ty)],
                records.clone(),
                variants.clone(),
                metadata.clone()
            )
            .unwrap_err()
            .0
            .contains("function-containing")
        );
    }
}
#[test]
fn ordinary_nominal_values_keep_equality_when_labels_mention_functions() {
    let ty = Type::Record(RecordId(0));
    let records = vec![record("Marker", &[("value", Type::Int)])];
    let metadata = vec![meta(
        ty,
        TypeRole::Nominal,
        "Marker of (Function () ret (Int) requires [])",
    )];
    assert!(verify_with_metadata(vec![comparison(ty)], records, vec![], metadata).is_ok());
}
#[test]
fn comparison_restrictions_follow_all_payload_edges_not_only_current_cases() {
    let callable = Type::Variant(VariantId(0));
    let result = Type::Variant(VariantId(1));
    let variants = vec![
        variant("Callable", &[("Invalid", None)]),
        variant(
            "ResultValue",
            &[("Perfect", Some(Type::Int)), ("Imperfect", Some(callable))],
        ),
    ];
    let metadata = vec![
        meta(callable, TypeRole::Function, "Function"),
        meta(result, TypeRole::Outcome, "Outcome of Int because Function"),
    ];
    assert!(verify_with_metadata(vec![comparison(result)], vec![], variants, metadata).is_err());
}
