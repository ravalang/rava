//! Linked source-origin validation for each core boundary.
use rava_core::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore, Span};
use std::sync::Arc;

fn snapshot(store: &mut SourceStore, name: &str) -> Arc<SourceSnapshot> {
    store
        .add(name, b"identical source text\n", SourceLimit::default())
        .unwrap()
}
fn span(source: &SourceSnapshot) -> Span {
    source.span(0..source.text().len()).unwrap()
}
fn function(at: Span) -> Function {
    Function {
        name: "identity".into(),
        span: at,
        effects: 0,
        result_type: Type::Int,
        parameters: vec![Parameter {
            label: "value".into(),
            register: Register(0),
            ty: Type::Int,
            span: at,
        }],
        registers: vec![
            RegisterInfo {
                ty: Type::Int,
                span: at,
                name: Some("value".into()),
            },
            RegisterInfo {
                ty: Type::Int,
                span: at,
                name: None,
            },
        ],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(1),
                operation: Operation::Integer {
                    radix: 10,
                    digits: "42".into(),
                },
                span: at,
            }],
            terminator: Terminator::Return(Register(0)),
        }],
    }
}
fn records(at: Span) -> Vec<RecordType> {
    vec![RecordType {
        name: "Container".into(),
        span: at,
        fields: vec![RecordField {
            name: "value".into(),
            ty: Type::Int,
            span: at,
        }],
    }]
}
fn variants(at: Span) -> Vec<VariantType> {
    vec![VariantType {
        name: "Choice".into(),
        span: at,
        cases: vec![
            VariantCase {
                name: "Missing".into(),
                payload: None,
                span: at,
            },
            VariantCase {
                name: "Found".into(),
                payload: Some(Type::Int),
                span: at,
            },
        ],
    }]
}
fn explanation(at: Span) -> NarrativeExplanation {
    NarrativeExplanation {
        operation: "rule".into(),
        span: at,
        name: "accepted".into(),
        input_type: "Int".into(),
        output_type: "Bool".into(),
        selector: None,
        counting_policy: None,
        threshold: None,
        fingerprint: None,
        dependencies: vec![],
    }
}

#[test]
fn omitted_origins_fail_at_each_function_position() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "a.rava");
    let b = snapshot(&mut store, "b.rava");
    for position in 0..5 {
        let mut f = function(span(&a));
        match position {
            0 => f.span = span(&b),
            1 => f.parameters[0].span = span(&b),
            2 => f.registers[0].span = span(&b),
            3 => f.registers[1].span = span(&b),
            4 => f.blocks[0].instructions[0].span = span(&b),
            _ => unreachable!(),
        }
        assert!(
            verify_with_sources(
                vec![f.clone()],
                vec![],
                vec![],
                vec![],
                std::slice::from_ref(&a)
            )
            .is_err(),
            "position {position}"
        );
        assert!(
            verify_with_sources(vec![f], vec![], vec![], vec![], &[a.clone(), b.clone()]).is_ok(),
            "position {position}"
        );
    }
}
#[test]
fn nominal_declaration_origins_are_checked_even_when_unused() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "a.rava");
    let b = snapshot(&mut store, "b.rava");
    for which in 0..2 {
        let rs = if which == 0 {
            records(span(&b))
        } else {
            records(span(&a))
        };
        let vs = if which == 1 {
            variants(span(&b))
        } else {
            variants(span(&a))
        };
        assert!(
            verify_with_sources(
                vec![function(span(&a))],
                rs.clone(),
                vs.clone(),
                vec![],
                std::slice::from_ref(&a)
            )
            .is_err()
        );
        assert!(
            verify_with_sources(
                vec![function(span(&a))],
                rs,
                vs,
                vec![],
                &[a.clone(), b.clone()]
            )
            .is_ok()
        );
    }
}
#[test]
fn generated_record_fields_and_cases_require_all_origin_snapshots() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "a.rava");
    let b = snapshot(&mut store, "b.rava");
    let mut rs = records(span(&a));
    rs[0].fields[0].span = span(&b);
    assert!(verify_with_data(vec![function(span(&a))], rs.clone(), vec![]).is_err());
    assert!(
        verify_with_sources(
            vec![function(span(&a))],
            rs.clone(),
            vec![],
            vec![],
            std::slice::from_ref(&a)
        )
        .is_err()
    );
    assert!(
        verify_with_sources(
            vec![function(span(&a))],
            rs,
            vec![],
            vec![],
            &[a.clone(), b.clone()]
        )
        .is_ok()
    );
    for case in 0..2 {
        let mut vs = variants(span(&a));
        vs[0].cases[case].span = span(&b);
        assert!(verify_with_data(vec![function(span(&a))], vec![], vs.clone()).is_err());
        assert!(
            verify_with_sources(
                vec![function(span(&a))],
                vec![],
                vs.clone(),
                vec![],
                std::slice::from_ref(&a)
            )
            .is_err()
        );
        assert!(
            verify_with_sources(
                vec![function(span(&a))],
                vec![],
                vs,
                vec![],
                &[a.clone(), b.clone()]
            )
            .is_ok()
        );
    }
}

#[test]
fn revised_source_cannot_stand_in_for_an_older_snapshot() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "a.rava");
    for revision in 0..32 {
        let b = store
            .revise(
                a.file(),
                format!("revision {revision}\n").as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        assert!(
            verify_with_sources(
                vec![function(span(&a))],
                records(span(&a)),
                variants(span(&a)),
                vec![],
                &[b]
            )
            .is_err()
        );
    }
    assert!(
        verify_with_sources(
            vec![function(span(&a))],
            records(span(&a)),
            variants(span(&a)),
            vec![],
            &[a]
        )
        .is_ok()
    );
}
#[test]
fn equal_bytes_and_names_preserve_distinct_file_identity() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "same.rava");
    for _ in 0..32 {
        let b = snapshot(&mut store, "same.rava");
        assert_ne!(a.file(), b.file());
        assert!(
            verify_with_sources(vec![function(span(&a))], vec![], vec![], vec![], &[b]).is_err()
        );
    }
}
#[test]
fn explanation_origins_use_the_retained_snapshots() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "a.rava");
    let b = snapshot(&mut store, "b.rava");
    let p = verify_with_sources(
        vec![function(span(&a))],
        vec![],
        vec![],
        vec![],
        std::slice::from_ref(&a),
    )
    .unwrap();
    assert!(
        verify_with_sources(
            vec![function(span(&a))],
            vec![],
            vec![],
            vec![],
            std::slice::from_ref(&a)
        )
        .unwrap()
        .with_explanations(vec![explanation(span(&b))])
        .is_err()
    );
    let p = p.with_explanations(vec![explanation(span(&a))]).unwrap();
    assert_eq!(p.source(span(&a)).unwrap().name(), "a.rava");
    assert!(p.source(span(&b)).is_none());
    let revised = store
        .revise(a.file(), b"new", SourceLimit::default())
        .unwrap();
    assert!(
        p.with_explanations(vec![explanation(span(&revised))])
            .is_err()
    );
}
#[test]
fn standalone_verification_keeps_single_source_checks() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "a.rava");
    let b = snapshot(&mut store, "b.rava");
    let f = function(span(&a));
    assert!(verify(vec![f.clone()]).is_ok());
    let mut foreign = f;
    foreign.registers[1].span = span(&b);
    foreign.blocks[0].instructions[0].span = span(&b);
    assert!(verify(vec![foreign.clone()]).is_err());
    assert!(verify_with_sources(vec![foreign], vec![], vec![], vec![], &[a, b]).is_ok());
}
