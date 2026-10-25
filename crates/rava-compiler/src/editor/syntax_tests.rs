use super::*;
use rava_source::{SourceLimit, SourceStore};

#[test]
fn default_arguments_display_round_trippable_literal_values() {
    for (ty, value) in [
        ("String", r#""$${name}\u{0}\n\"\\""#),
        ("Text", r#"text"$${name}""#),
        ("Int", "-3"),
        ("Number", "+1.5"),
    ] {
        let source = SourceStore::default()
            .add(
                "defaults.rava",
                format!("def given(value of {ty} default {value}) ret {ty} =\n  return value\n")
                    .as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let module = ast::parse(&source).unwrap();
        let parameters = &symbols(&module, source.text().len())[0].parameters;
        assert_eq!(
            parameters,
            &[("value".into(), format!("{ty} default {value}"))]
        );
    }
}

#[test]
fn retained_editor_syntax_requires_exact_borrowed_fragment_owner_and_version() {
    let original = SourceStore::default()
        .add(
            "/original/app.rava",
            "domain App\ndef read() ret Json =\n  return json\"\"\"{\"value\":\"hé🌱\"}\"\"\"\n"
                .as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = rava_syntax::parse(&original).unwrap();
    let ast::Statement::Return(expression) = &module.functions[0].statements[0] else {
        panic!("parsed literal return");
    };
    let ast::ExprKind::Deferred(literal) = &expression.kind else {
        panic!("native JSON retains a source fragment");
    };
    let fragment = &literal.origin;
    assert_eq!(fragment.span().file(), original.file());
    assert_eq!(fragment.span().revision(), original.revision());
    assert!(std::ptr::eq(
        original.slice(fragment.span()).unwrap(),
        fragment.text()
    ));
    assert!(module.tokens.iter().any(|token| {
        matches!(&token.kind, ast::Kind::Deferred(value) if value.origin == *fragment)
    }));
    assert!(syntax_metadata_bytes(&module, &original, 32 * 1024 * 1024).is_ok());
    let revised = original
        .revised(original.text().as_bytes(), SourceLimit::default())
        .unwrap();
    let foreign = SourceStore::default()
        .add(
            original.name(),
            original.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    for other in [revised, foreign] {
        assert!(syntax_metadata_bytes(&module, &other, 32 * 1024 * 1024).is_err());
        assert_eq!(original.text(), other.text());
    }
}

#[test]
fn retained_syntax_exact_and_short_peak_preserve_the_original_source() {
    let source = SourceStore::default()
        .add(
            "/original/receipt.rava",
            b"domain App\ndef read() ret String =\n  return \"complete borrowed bytes\"\n",
            SourceLimit::default(),
        )
        .unwrap();
    let module = rava_syntax::parse(&source).unwrap();
    let receipt = syntax_metadata_bytes(&module, &source, 32 * 1024 * 1024).unwrap();
    let mut low = 0;
    let mut high = 32 * 1024 * 1024;
    while low < high {
        let middle = low + (high - low) / 2;
        if syntax_metadata_bytes(&module, &source, middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert_eq!(
        syntax_metadata_bytes(&module, &source, low).unwrap(),
        receipt
    );
    assert!(syntax_metadata_bytes(&module, &source, low - 1).is_err());
    assert_eq!(
        source.text(),
        "domain App\ndef read() ret String =\n  return \"complete borrowed bytes\"\n"
    );
}
