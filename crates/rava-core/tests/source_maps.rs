use rava_core::*;
use rava_source::{SourceLimit, SourceStore};
#[test]
fn linked_verification_validates_every_original_snapshot() {
    let mut store = SourceStore::default();
    let a = store.add("a", b"42", SourceLimit::default()).unwrap();
    let b = store.add("b", b"42", SourceLimit::default()).unwrap();
    let sa = a.span(0..2).unwrap();
    let sb = b.span(0..2).unwrap();
    let f = Function {
        name: "main".into(),
        span: sa,
        parameters: vec![],
        result_type: Type::Int,
        effects: 0,
        registers: vec![RegisterInfo {
            ty: Type::Int,
            span: sb,
            name: None,
        }],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(0),
                operation: Operation::Integer {
                    radix: 10,
                    digits: "42".into(),
                },
                span: sb,
            }],
            terminator: Terminator::Return(Register(0)),
        }],
    };
    assert!(verify(vec![f.clone()]).is_err());
    assert!(
        verify_with_sources(
            vec![f.clone()],
            vec![],
            vec![],
            vec![],
            std::slice::from_ref(&a)
        )
        .is_err()
    );
    assert!(verify_with_sources(vec![f.clone()], vec![], vec![], vec![], &[]).is_err());
    assert!(
        verify_with_sources(
            vec![f.clone()],
            vec![],
            vec![],
            vec![],
            &[a.clone(), b.clone()]
        )
        .is_ok()
    );
    let changed = store
        .revise(b.file(), b"43", SourceLimit::default())
        .unwrap();
    assert!(verify_with_sources(vec![f], vec![], vec![], vec![], &[a, changed]).is_err());
}

#[test]
fn same_path_and_bytes_from_another_store_do_not_replace_origin_identity() {
    let a = SourceStore::default()
        .add("same.rava", b"42", SourceLimit::default())
        .unwrap();
    let b = SourceStore::default()
        .add("same.rava", b"42", SourceLimit::default())
        .unwrap();
    assert_ne!(a.file(), b.file());
    let record = RecordType {
        name: "Module.Item".into(),
        span: a.span(0..2).unwrap(),
        fields: vec![],
    };
    assert!(verify_data_types_with_sources(&[record], &[], &[b]).is_err());
}

#[test]
fn linked_layouts_and_explanations_require_their_original_revisions() {
    let mut store = SourceStore::default();
    let a = store.add("a", b"type", SourceLimit::default()).unwrap();
    let b = store.add("b", b"field", SourceLimit::default()).unwrap();
    let sa = a.span(0..4).unwrap();
    let sb = b.span(0..5).unwrap();
    let records = vec![RecordType {
        name: "Module.Item".into(),
        span: sa,
        fields: vec![RecordField {
            name: "value".into(),
            ty: Type::Int,
            span: sb,
        }],
    }];
    let variants = vec![VariantType {
        name: "Module.Choice".into(),
        span: sa,
        cases: vec![VariantCase {
            name: "Ready".into(),
            payload: None,
            span: sb,
        }],
    }];
    for (r, v) in [(records.clone(), vec![]), (vec![], variants.clone())] {
        assert!(verify_data_types_with_sources(&r, &v, std::slice::from_ref(&a)).is_err());
        assert!(verify_data_types_with_sources(&r, &v, &[a.clone(), b.clone()]).is_ok());
    }
    let explanation = NarrativeExplanation {
        operation: "check".into(),
        span: sb,
        name: "rule".into(),
        input_type: "Int".into(),
        output_type: "Bool".into(),
        selector: None,
        counting_policy: None,
        threshold: None,
        fingerprint: None,
        dependencies: vec![],
    };
    let verify = |sources: &[std::sync::Arc<rava_source::SourceSnapshot>]| {
        verify_with_sources(vec![], vec![], vec![], vec![], sources)
            .unwrap()
            .with_explanations(vec![explanation.clone()])
    };
    assert!(verify(std::slice::from_ref(&a)).is_err());
    assert!(verify(&[a.clone(), b.clone()]).is_ok());
    let changed = store
        .revise(b.file(), b"other", SourceLimit::default())
        .unwrap();
    assert!(verify(&[a, changed]).is_err());
}

#[test]
fn semantic_facts_require_original_sources_and_safe_text() {
    let mut store = SourceStore::default();
    let a = store
        .add("semantic-a.rava", b"definition", SourceLimit::default())
        .unwrap();
    let b = store
        .add("semantic-b.rava", b"argument", SourceLimit::default())
        .unwrap();
    let sa = a.span(0..a.text().len()).unwrap();
    let sb = b.span(0..b.text().len()).unwrap();

    let fact = SemanticFact {
        kind: SemanticFactKind::Call,
        span: sa,
        definition: Some(sa),
        identity: "work".into(),
        display_type: Some("Int".into()),
        effects: vec!["State".into()],
        details: SemanticFactDetails::Call {
            type_arguments: Vec::new(),
            arguments: vec![SemanticArgument {
                label: "value".into(),
                parameter: "value".into(),
                ty: "Int".into(),
                span: sb,
            }],
        },
    };

    let attach = |sources: &[std::sync::Arc<rava_source::SourceSnapshot>], fact: SemanticFact| {
        verify_with_sources(vec![], vec![], vec![], vec![], sources)
            .unwrap()
            .with_semantic_facts(vec![fact])
    };
    assert!(
        attach(std::slice::from_ref(&a), fact.clone())
            .unwrap_err()
            .0
            .contains("semantic argument origin")
    );
    assert!(attach(&[a.clone(), b.clone()], fact.clone()).is_ok());

    let mut unsafe_fact = fact;
    unsafe_fact.identity = "work
hidden"
        .into();
    assert!(
        attach(&[a, b], unsafe_fact)
            .unwrap_err()
            .0
            .contains("text budget or content")
    );
}
