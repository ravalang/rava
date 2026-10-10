use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};
fn span() -> Span {
    SourceStore::default()
        .add("record-core.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
fn layouts() -> Vec<RecordType> {
    let span = span();
    vec![RecordType {
        name: "Boxed".into(),
        span,
        fields: vec![RecordField {
            name: "value".into(),
            ty: Type::Int,
            span,
        }],
    }]
}
fn simple() -> Function {
    let span = span();
    Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::Record(RecordId(0)),
        effects: 0,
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
        ],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![
                Instruction {
                    destination: Register(0),
                    operation: Operation::Integer {
                        radix: 10,
                        digits: "42".into(),
                    },
                    span,
                },
                Instruction {
                    destination: Register(1),
                    operation: Operation::ConstructRecord {
                        record: RecordId(0),
                        fields: vec![Register(0)],
                    },
                    span,
                },
            ],
            terminator: Terminator::Return(Register(1)),
        }],
    }
}
fn rejected(function: Function, layouts: Vec<RecordType>, fragment: &str) {
    let error = verify_with_records(vec![function], layouts).unwrap_err();
    assert!(error.0.contains(fragment), "{error}");
}
#[test]
fn valid_record_graph_keeps_layout_in_verified_program() {
    let p = verify_with_records(vec![simple()], layouts()).unwrap();
    assert_eq!(p.type_name(Type::Record(RecordId(0))), "Boxed");
    assert_eq!(p.records()[0].fields[0].ty, Type::Int);
}
#[test]
fn scalar_verification_requires_no_record_table() {
    assert!(verify(vec![simple()]).is_err());
}
#[test]
fn layout_references_and_names_are_checked() {
    let mut defs = layouts();
    defs[0].fields[0].ty = Type::Record(RecordId(1));
    assert!(verify_record_types(&defs).is_err());
    defs[0].fields[0].ty = Type::Record(RecordId(0));
    assert!(verify_record_types(&defs).is_ok());
    defs[0].name = "Int".into();
    assert!(verify_record_types(&defs).is_err());
    defs = layouts();
    defs.push(defs[0].clone());
    assert!(verify_record_types(&defs).is_err());
    defs = layouts();
    let duplicate = defs[0].fields[0].clone();
    defs[0].fields.push(duplicate);
    assert!(verify_record_types(&defs).is_err());
}
#[test]
fn construction_arity_and_field_type_are_verified() {
    let mut f = simple();
    f.blocks[0].instructions[1].operation = Operation::ConstructRecord {
        record: RecordId(0),
        fields: vec![],
    };
    rejected(f, layouts(), "arity");
    let mut f = simple();
    f.registers[0].ty = Type::Bool;
    f.blocks[0].instructions[0].operation = Operation::Bool(true);
    rejected(f, layouts(), "field type");
    let mut f = simple();
    f.blocks[0].instructions[1].operation = Operation::ConstructRecord {
        record: RecordId(9),
        fields: vec![Register(0)],
    };
    rejected(f, layouts(), "unknown record construction");
}
#[test]
fn field_projections_verify_type_and_index() {
    let mut f = simple();
    let span = f.span;
    f.registers.push(RegisterInfo {
        ty: Type::Int,
        span,
        name: None,
    });
    f.blocks[0].instructions.push(Instruction {
        destination: Register(2),
        operation: Operation::ProjectField {
            value: Register(1),
            record: RecordId(0),
            field: 0,
        },
        span,
    });
    f.result_type = Type::Int;
    f.blocks[0].terminator = Terminator::Return(Register(2));
    assert!(verify_with_records(vec![f.clone()], layouts()).is_ok());
    let mut bad = f.clone();
    bad.blocks[0].instructions[2].operation = Operation::ProjectField {
        value: Register(0),
        record: RecordId(0),
        field: 0,
    };
    rejected(bad, layouts(), "projection type");
    f.blocks[0].instructions[2].operation = Operation::ProjectField {
        value: Register(1),
        record: RecordId(0),
        field: 1,
    };
    rejected(f, layouts(), "field index");
}
#[test]
fn returned_record_must_have_the_declared_nominal_identity() {
    let mut defs = layouts();
    let mut other = defs[0].clone();
    other.name = "Other".into();
    defs.push(other);
    let mut f = simple();
    f.result_type = Type::Record(RecordId(1));
    rejected(f, defs, "return type");
}
#[test]
fn unknown_record_ids_never_reach_native_generation() {
    for id in [1, 1024, usize::MAX] {
        let mut f = simple();
        f.result_type = Type::Record(RecordId(id));
        rejected(f, layouts(), "unknown nominal");
    }
}
#[test]
fn record_schema_limits_precede_function_verification() {
    let mut defs = layouts();
    defs[0].fields.clear();
    assert!(verify_record_types(&defs).is_err());
    defs = layouts();
    defs[0].name = "A".repeat(257);
    assert!(verify_record_types(&defs).is_err());
    defs = layouts();
    let template = defs[0].fields[0].clone();
    defs[0].fields = (0..129)
        .map(|i| RecordField {
            name: format!("field{i}"),
            ..template.clone()
        })
        .collect();
    assert!(verify_record_types(&defs).is_err());
}
#[test]
fn generated_bad_record_operands_are_bounded_errors() {
    for index in 0..256 {
        let mut f = simple();
        f.blocks[0].instructions[1].operation = Operation::ConstructRecord {
            record: RecordId(0),
            fields: vec![Register(index)],
        };
        let outcome = std::panic::catch_unwind(|| verify_with_records(vec![f], layouts()));
        assert!(outcome.is_ok());
        assert_eq!(outcome.unwrap().is_ok(), index == 0);
    }
}
