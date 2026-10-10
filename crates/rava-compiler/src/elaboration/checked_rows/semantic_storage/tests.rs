use super::*;
use rava_core::{QuerySchedule, SemanticFactKind};
use rava_source::{SourceLimit, SourceStore};
use std::mem::size_of;

fn owned(text: &str, capacity: usize) -> String {
    let mut value = String::with_capacity(capacity);
    value.push_str(text);
    value
}
#[test]
fn semantic_variants_count_owned_capacity_and_reject_a_short_allowance() {
    let source = SourceStore::default()
        .add("types.rava", b"Amount", SourceLimit::default())
        .unwrap();
    let span = source.span(0..6).unwrap();
    let mut arguments = Vec::with_capacity(7);
    arguments.push(SemanticArgument {
        label: owned("from", 31),
        parameter: owned("value", 41),
        ty: owned("Amount", 47),
        span,
    });
    let mut types = Vec::with_capacity(9);
    types.push((owned("Element", 53), owned("Amount", 59)));
    let call_bytes = arguments.capacity() * size_of::<SemanticArgument>()
        + 31
        + 41
        + 47
        + types.capacity() * size_of::<(String, String)>()
        + 53
        + 59;
    let mut dependencies = Vec::with_capacity(11);
    dependencies.push(owned("private helper", 71));
    let vocabulary_bytes = 31 + 41 + 47 + 53 + dependencies.capacity() * size_of::<String>() + 71;
    let variants = [
        (
            SemanticFactDetails::Declaration {
                role: owned("type", 37),
            },
            37,
        ),
        (
            SemanticFactDetails::Reference {
                role: owned("type", 43),
            },
            43,
        ),
        (
            SemanticFactDetails::Call {
                arguments,
                type_arguments: types,
            },
            call_bytes,
        ),
        (
            SemanticFactDetails::Projection {
                owner_type: owned("Account", 31),
                field: owned("amount", 41),
            },
            72,
        ),
        (
            SemanticFactDetails::QueryStage {
                row_binding: owned("sale", 31),
                row_type: owned("Sale", 41),
                input_type: owned("List of Sale", 47),
                output_type: owned("Int", 53),
                parallel_requested: false,
                execution_schedule: QuerySchedule::Sequential,
            },
            172,
        ),
        (
            SemanticFactDetails::Vocabulary {
                selector: Some(owned("all", 31)),
                counting_policy: Some(owned("every", 41)),
                threshold: Some(owned("3", 47)),
                fingerprint: Some(owned("digest", 53)),
                dependencies,
            },
            vocabulary_bytes,
        ),
        (
            SemanticFactDetails::Exit {
                target_kind: owned("function", 31),
                target: owned("main", 41),
            },
            72,
        ),
    ];
    for (details, detail_bytes) in variants {
        let mut effects = Vec::with_capacity(13);
        effects.push(owned("Network", 61));
        let expected = detail_bytes + 79 + 83 + effects.capacity() * size_of::<String>() + 61;
        let fact = SemanticFact {
            kind: SemanticFactKind::Reference,
            span,
            definition: Some(span),
            identity: owned("Amount", 79),
            display_type: Some(owned("Int", 83)),
            effects,
            details,
        };
        let mut exact = RetainedSize::new(expected, span, &|_| false);
        add_fact(&fact, &mut exact).unwrap();
        assert_eq!(exact.bytes(), expected);
        let mut short = RetainedSize::new(expected - 1, span, &|_| false);
        assert_eq!(add_fact(&fact, &mut short).unwrap_err().code, "E_LIMIT");
    }
}
#[test]
fn original_type_reference_keys_and_facts_keep_separate_string_owners() {
    let source = SourceStore::default()
        .add("rule.rava", b"Amount", SourceLimit::default())
        .unwrap();
    let span = source.span(0..6).unwrap();
    let key_role = owned("type", 127);
    let fact = SemanticFact {
        kind: SemanticFactKind::Reference,
        span,
        definition: Some(span),
        identity: owned("Amount", 131),
        display_type: None,
        effects: Vec::new(),
        details: SemanticFactDetails::Reference {
            role: owned("type", 137),
        },
    };
    let values = Origins::from([((span.file(), span.revision(), 0, 6, key_role), fact)]);
    let mut index = RetainedSize::new(1 << 20, span, &|_| false);
    index.map(&values).unwrap();
    let expected = index.bytes() + 127 + 131 + 137;
    let mut exact = RetainedSize::new(expected, span, &|_| false);
    add_origins(&values, &mut exact).unwrap();
    assert_eq!(exact.bytes(), expected);
    let mut short = RetainedSize::new(expected - 1, span, &|_| false);
    assert!(add_origins(&values, &mut short).is_err());
}
