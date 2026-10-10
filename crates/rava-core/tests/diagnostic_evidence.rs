//! Diagnostics cross the verified-core boundary without losing the failing source or relation.
use rava_core::*;
use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};

fn function(source: &rava_source::SourceSnapshot) -> Function {
    let span = source.span(0..source.text().len()).unwrap();
    let start = source.text().find("true").unwrap();
    let value = source.span(start..start + 4).unwrap();
    Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::Bool,
        effects: 0,
        registers: vec![RegisterInfo {
            ty: Type::Bool,
            span: value,
            name: None,
        }],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(0),
                operation: Operation::Bool(true),
                span: value,
            }],
            terminator: Terminator::Return(Register(0)),
        }],
    }
}
#[test]
fn invalid_instruction_retains_original_bytes_operation_and_types() {
    let source = SourceStore::default()
        .add(
            "unicode.rava",
            "// café\r\ndef main() ret Bool =\r\n  return true\r\n".as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let mut f = function(&source);
    f.registers[0].ty = Type::Int;
    let span = f.blocks[0].instructions[0].span;
    let error = verify_with_sources(
        vec![f],
        vec![],
        vec![],
        vec![],
        std::slice::from_ref(&source),
    )
    .unwrap_err();
    assert_eq!(
        error.1.check,
        verification::Check::InstructionResultTypeMismatch
    );
    assert_eq!(error.1.span, Some(span));
    assert_eq!(source.slice(span).unwrap(), "true");
    assert_eq!(error.1.expected.as_deref(), Some("Bool"));
    assert_eq!(error.1.observed.as_deref(), Some("Int"));
    let d = error.diagnostic();
    assert_eq!(d.labels[0].span, span);
    let e = d.explanation.unwrap();
    assert_eq!(e.reason, Reason::CoreVerification);
    e.validate().unwrap();
    assert!(e.facts.iter().any(
        |f| matches!(&f.value, FactValue::Invariant { subject: Some(s), .. } if !s.is_empty())
    ));
}
#[test]
fn return_relation_points_to_the_returned_value() {
    let source = SourceStore::default()
        .add("return.rava", b"true", SourceLimit::default())
        .unwrap();
    let mut f = function(&source);
    f.result_type = Type::Int;
    let error = verify(vec![f]).unwrap_err();
    assert_eq!(error.1.check, verification::Check::ReturnTypeMismatch);
    assert_eq!(error.1.expected.as_deref(), Some("Int"));
    assert_eq!(error.1.observed.as_deref(), Some("Bool"));
    assert_eq!(source.slice(error.1.span.unwrap()).unwrap(), "true");
}
#[test]
fn core_budget_reports_actual_demand() {
    let error = resources::Pattern::try_parse(&"A".repeat(16385)).unwrap_err();
    let e = error.diagnostic().explanation.unwrap();
    assert_eq!(e.reason, Reason::BackendLimit);
    e.validate().unwrap();
    assert!(e.facts.iter().any(|f| matches!(
        &f.value,
        FactValue::Budget {
            maximum: Some(16384),
            observed: Some(16385),
            ..
        }
    )));
}
#[test]
fn every_registered_core_check_has_a_distinct_identity_and_complete_evidence() {
    let mut identities = std::collections::BTreeSet::new();
    for check in verification::Check::ALL {
        assert!(identities.insert(check.id()));
        VerificationError::new(*check)
            .diagnostic()
            .explanation
            .unwrap()
            .validate()
            .unwrap();
    }
}
