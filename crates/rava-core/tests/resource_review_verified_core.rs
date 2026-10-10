//! Resource-effect and opacity invariants at the verified-core boundary.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};

fn at() -> Span {
    SourceStore::default()
        .add("resource-core.rava", b"source", SourceLimit::default())
        .unwrap()
        .span(0..6)
        .unwrap()
}
fn records(span: Span) -> Vec<RecordType> {
    vec![
        RecordType {
            name: "RuntimeState".into(),
            span,
            fields: vec![RecordField {
                name: "_storage".into(),
                ty: Type::Int,
                span,
            }],
        },
        RecordType {
            name: "RuntimeCell".into(),
            span,
            fields: vec![
                RecordField {
                    name: "_task".into(),
                    ty: Type::Int,
                    span,
                },
                RecordField {
                    name: "_grant".into(),
                    ty: Type::Int,
                    span,
                },
                RecordField {
                    name: "_value".into(),
                    ty: Type::Int,
                    span,
                },
            ],
        },
    ]
}
fn metadata() -> Vec<TypeMetadata> {
    vec![
        TypeMetadata {
            semantics: None,
            nominal: None,
            form: None,
            rule_public: None,
            ty: Type::Record(RecordId(0)),
            role: TypeRole::RuntimeOpaque,
            display_name: "State".into(),
        },
        TypeMetadata {
            semantics: None,
            nominal: None,
            form: None,
            rule_public: None,
            ty: Type::Record(RecordId(1)),
            role: TypeRole::RuntimeOpaque,
            display_name: "Cell of (Int)".into(),
        },
    ]
}
fn function(span: Span, effects: u16) -> Function {
    Function {
        name: "allocate cell".into(),
        span,
        effects,
        result_type: Type::Record(RecordId(1)),
        parameters: vec![
            Parameter {
                label: "value".into(),
                register: Register(0),
                ty: Type::Int,
                span,
            },
            Parameter {
                label: "using".into(),
                register: Register(1),
                ty: Type::Record(RecordId(0)),
                span,
            },
        ],
        registers: vec![
            RegisterInfo {
                ty: Type::Int,
                span,
                name: None,
            },
            RegisterInfo {
                ty: Type::Record(RecordId(0)),
                span,
                name: None,
            },
            RegisterInfo {
                ty: Type::Record(RecordId(1)),
                span,
                name: None,
            },
        ],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(2),
                operation: Operation::Collection {
                    operation: CollectionOp::from_code(52).unwrap(),
                    arguments: vec![Register(0), Register(1)],
                },
                span,
            }],
            terminator: Terminator::Return(Register(2)),
        }],
    }
}

#[test]
fn resource_calls_require_their_declared_effects_in_verified_core() {
    let span = at();
    for effects in 0..256 {
        let result = verify_with_metadata(
            vec![function(span, effects)],
            records(span),
            vec![],
            metadata(),
        );
        assert_eq!(
            result.is_ok(),
            effects & 64 != 0,
            "effects {effects}: {result:?}"
        );
    }
}

#[test]
fn ordinary_integer_cannot_supply_a_state_capability() {
    let span = at();
    let mut f = function(span, 64);
    f.parameters[1].ty = Type::Int;
    f.registers[1].ty = Type::Int;
    assert!(verify_with_metadata(vec![f], records(span), vec![], metadata()).is_err());
}

#[test]
fn forged_runtime_role_is_rejected_by_resource_call_validation() {
    let span = at();
    for role in [
        TypeRole::Nominal,
        TypeRole::RuntimeRecord,
        TypeRole::Function,
        TypeRole::Nat,
    ] {
        let mut metadata = metadata();
        metadata[0].role = role;
        assert!(
            verify_with_metadata(vec![function(span, 64)], records(span), vec![], metadata)
                .is_err(),
            "{role:?}"
        );
    }
}

#[test]
fn ordinary_core_construction_cannot_mint_a_runtime_handle() {
    let span = at();
    let mut f = function(span, 64);
    f.registers[2].ty = Type::Record(RecordId(0));
    f.result_type = Type::Record(RecordId(0));
    f.blocks[0].instructions[0].operation = Operation::ConstructRecord {
        record: RecordId(0),
        fields: vec![Register(0)],
    };
    assert!(verify_with_metadata(vec![f], records(span), vec![], metadata()).is_err());
}

#[test]
fn ordinary_core_projection_cannot_expose_a_runtime_handle() {
    let span = at();
    let mut f = function(span, 64);
    f.registers[2].ty = Type::Int;
    f.result_type = Type::Int;
    f.blocks[0].instructions[0].operation = Operation::ProjectField {
        value: Register(1),
        record: RecordId(0),
        field: 0,
    };
    assert!(verify_with_metadata(vec![f], records(span), vec![], metadata()).is_err());
}

#[test]
fn core_resource_operands_and_result_keep_the_checked_signature() {
    let span = at();
    for kind in [
        Type::Int,
        Type::String,
        Type::Bool,
        Type::Unit,
        Type::Record(RecordId(0)),
    ] {
        let mut f = function(span, 64);
        f.registers[2].ty = kind;
        f.result_type = kind;
        assert!(verify_with_metadata(vec![f], records(span), vec![], metadata()).is_err());
    }
    let mut f = function(span, 64);
    let Operation::Collection { arguments, .. } = &mut f.blocks[0].instructions[0].operation else {
        unreachable!()
    };
    arguments.swap(0, 1);
    assert!(verify_with_metadata(vec![f], records(span), vec![], metadata()).is_err());
}
