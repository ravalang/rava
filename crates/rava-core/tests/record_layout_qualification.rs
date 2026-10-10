//! Independent malformed-layout and typed-record core verification.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};

fn span() -> Span {
    SourceStore::default()
        .add("record.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
fn layout(name: &str, fields: &[(&str, Type)]) -> RecordType {
    let s = span();
    RecordType {
        name: name.into(),
        span: s,
        fields: fields
            .iter()
            .map(|(name, ty)| RecordField {
                name: (*name).into(),
                ty: *ty,
                span: s,
            })
            .collect(),
    }
}
fn graph() -> Function {
    let s = span();
    Function {
        name: "main".into(),
        span: s,
        parameters: vec![],
        result_type: Type::Int,
        effects: 0,
        registers: vec![],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Return(Register(0)),
        }],
    }
}
fn emit(f: &mut Function, operation: Operation, ty: Type) -> Register {
    let r = Register(f.registers.len());
    f.registers.push(RegisterInfo {
        ty,
        span: f.span,
        name: None,
    });
    f.blocks[0].instructions.push(Instruction {
        destination: r,
        operation,
        span: f.span,
    });
    r
}
fn simple() -> (Function, Vec<RecordType>) {
    let mut f = graph();
    let number = emit(
        &mut f,
        Operation::Integer {
            radix: 10,
            digits: "42".into(),
        },
        Type::Int,
    );
    let record = emit(
        &mut f,
        Operation::ConstructRecord {
            record: RecordId(0),
            fields: vec![number],
        },
        Type::Record(RecordId(0)),
    );
    let value = emit(
        &mut f,
        Operation::ProjectField {
            value: record,
            record: RecordId(0),
            field: 0,
        },
        Type::Int,
    );
    f.blocks[0].terminator = Terminator::Return(value);
    (f, vec![layout("Box", &[("value", Type::Int)])])
}

#[test]
fn record_table_is_retained_by_verified_program() {
    let (f, layouts) = simple();
    let p = verify_with_records(vec![f], layouts).unwrap();
    assert_eq!(p.records()[0].name, "Box");
    assert_eq!(p.records()[0].fields[0].ty, Type::Int);
}
#[test]
fn unknown_record_id_is_rejected_in_every_type_position() {
    for bad in [1, 1024, usize::MAX] {
        let (f, layouts) = simple();
        let mut versions = Vec::new();
        let mut a = f.clone();
        a.result_type = Type::Record(RecordId(bad));
        versions.push(a);
        let mut b = f.clone();
        b.registers[1].ty = Type::Record(RecordId(bad));
        versions.push(b);
        let mut c = f.clone();
        c.blocks[0].instructions[1].operation = Operation::ConstructRecord {
            record: RecordId(bad),
            fields: vec![Register(0)],
        };
        versions.push(c);
        let mut d = f.clone();
        d.blocks[0].instructions[2].operation = Operation::ProjectField {
            value: Register(1),
            record: RecordId(bad),
            field: 0,
        };
        versions.push(d);
        for f in versions {
            assert!(verify_with_records(vec![f], layouts.clone()).is_err());
        }
    }
}
#[test]
fn constructor_layout_arity_and_field_kinds_are_verified() {
    for count in [0, 2, 128] {
        let (mut f, layouts) = simple();
        f.blocks[0].instructions[1].operation = Operation::ConstructRecord {
            record: RecordId(0),
            fields: vec![Register(0); count],
        };
        assert!(verify_with_records(vec![f], layouts).is_err());
    }
    let (mut f, layouts) = simple();
    f.blocks[0].instructions[0].operation = Operation::Bool(true);
    f.registers[0].ty = Type::Bool;
    assert!(verify_with_records(vec![f], layouts).is_err());
}
#[test]
fn projection_indices_types_and_nominal_identity_are_verified() {
    for field in [1, 128, usize::MAX] {
        let (mut f, layouts) = simple();
        f.blocks[0].instructions[2].operation = Operation::ProjectField {
            value: Register(1),
            record: RecordId(0),
            field,
        };
        assert!(verify_with_records(vec![f], layouts).is_err());
    }
    let (mut f, mut layouts) = simple();
    layouts.push(layout("Other", &[("value", Type::Int)]));
    f.blocks[0].instructions[2].operation = Operation::ProjectField {
        value: Register(1),
        record: RecordId(1),
        field: 0,
    };
    assert!(verify_with_records(vec![f], layouts).is_err());
    let (mut f, layouts) = simple();
    f.registers[2].ty = Type::Bool;
    f.result_type = Type::Bool;
    assert!(verify_with_records(vec![f], layouts).is_err());
}
#[test]
fn record_scalar_separation_is_preserved() {
    let (mut f, layouts) = simple();
    f.blocks[0].instructions[2].operation = Operation::Add(Register(1), Register(1));
    f.registers[2].ty = Type::Record(RecordId(0));
    f.result_type = Type::Record(RecordId(0));
    assert!(verify_with_records(vec![f], layouts).is_err());
    let (mut f, layouts) = simple();
    f.blocks[0].instructions[2].operation =
        Operation::Compare(Comparison::Less, Register(1), Register(1));
    f.registers[2].ty = Type::Bool;
    f.result_type = Type::Bool;
    assert!(verify_with_records(vec![f], layouts).is_err());
}
#[test]
fn record_equality_is_valid_with_matching_nominal_types() {
    let (mut f, layouts) = simple();
    f.blocks[0].instructions[2].operation =
        Operation::Compare(Comparison::Equal, Register(1), Register(1));
    f.registers[2].ty = Type::Bool;
    f.result_type = Type::Bool;
    assert!(verify_with_records(vec![f], layouts).is_ok());
}
#[test]
fn layouts_support_forward_and_recursive_field_types() {
    let layouts = vec![
        layout("First", &[("next", Type::Record(RecordId(1)))]),
        layout("Second", &[("next", Type::Record(RecordId(0)))]),
    ];
    assert!(verify_with_records(vec![], layouts).is_ok());
    assert!(
        verify_with_records(
            vec![],
            vec![layout("Node", &[("next", Type::Record(RecordId(0)))])]
        )
        .is_ok()
    );
}
#[test]
fn malformed_record_layouts_are_rejected_before_function_analysis() {
    for name in [
        "",
        "box",
        "Bad..Name",
        "Box With Spaces",
        "Box\0",
        "Å",
        "Int",
        "Number",
        "Option",
        "Outcome",
    ] {
        assert!(
            verify_with_records(vec![], vec![layout(name, &[("value", Type::Int)])]).is_err(),
            "{name:?}"
        );
    }
    for name in ["", "Value", "bad.field", "bad name", "x\0"] {
        assert!(verify_with_records(vec![], vec![layout("Box", &[(name, Type::Int)])]).is_err());
    }
    assert!(verify_with_records(vec![], vec![layout("Box", &[])]).is_err());
    assert!(
        verify_with_records(
            vec![],
            vec![layout("Box", &[("value", Type::Record(RecordId(1)))])]
        )
        .is_err()
    );
    let duplicate = layout("Box", &[("same", Type::Int), ("same", Type::String)]);
    assert!(verify_with_records(vec![], vec![duplicate]).is_err());
    let two = layout("Box", &[("value", Type::Int)]);
    assert!(verify_with_records(vec![], vec![two.clone(), two]).is_err());
}
#[test]
fn borrowed_projection_survives_after_end_scope_result_copy() {
    let (mut f, layouts) = simple();
    f.blocks[0].instructions.clear();
    f.registers.clear();
    emit(&mut f, Operation::BeginScope, Type::Unit);
    let number = emit(
        &mut f,
        Operation::Integer {
            radix: 10,
            digits: "42".into(),
        },
        Type::Int,
    );
    let record = emit(
        &mut f,
        Operation::ConstructRecord {
            record: RecordId(0),
            fields: vec![number],
        },
        Type::Record(RecordId(0)),
    );
    let returned = emit(
        &mut f,
        Operation::EndScope(record),
        Type::Record(RecordId(0)),
    );
    let field = emit(
        &mut f,
        Operation::ProjectField {
            value: returned,
            record: RecordId(0),
            field: 0,
        },
        Type::Int,
    );
    f.blocks[0].terminator = Terminator::Return(field);
    assert!(verify_with_records(vec![f], layouts).is_ok());
}
#[test]
fn reclaimed_record_registers_cannot_be_projected() {
    let (mut f, layouts) = simple();
    f.blocks[0].instructions.clear();
    f.registers.clear();
    emit(&mut f, Operation::BeginScope, Type::Unit);
    let number = emit(
        &mut f,
        Operation::Integer {
            radix: 10,
            digits: "42".into(),
        },
        Type::Int,
    );
    let record = emit(
        &mut f,
        Operation::ConstructRecord {
            record: RecordId(0),
            fields: vec![number],
        },
        Type::Record(RecordId(0)),
    );
    let unit = emit(&mut f, Operation::Unit, Type::Unit);
    emit(&mut f, Operation::EndScope(unit), Type::Unit);
    let projected = emit(
        &mut f,
        Operation::ProjectField {
            value: record,
            record: RecordId(0),
            field: 0,
        },
        Type::Int,
    );
    f.blocks[0].terminator = Terminator::Return(projected);
    assert!(
        verify_with_records(vec![f], layouts)
            .unwrap_err()
            .0
            .contains("reclaimed")
    );
}
#[test]
fn mutated_record_fields_fail_without_panics() {
    for id in 0..8 {
        for index in 0..16 {
            let (mut f, layouts) = simple();
            f.blocks[0].instructions[2].operation = Operation::ProjectField {
                value: Register(1),
                record: RecordId(id),
                field: index,
            };
            let result = std::panic::catch_unwind(|| verify_with_records(vec![f], layouts));
            assert!(result.is_ok());
            assert_eq!(result.unwrap().is_ok(), id == 0 && index == 0);
        }
    }
}
