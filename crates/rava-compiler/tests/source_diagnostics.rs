use rava_diagnostics::Sources;
use rava_source::{
    SourceError, SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};

#[test]
fn delimiter_human_and_machine_share_original_source() {
    let source = SourceStore::default()
        .add(
            "syntax.rava",
            b"def main() ret Int =\n  return (1]",
            SourceLimit::default(),
        )
        .unwrap();
    let diagnostic = rava_syntax::parse(&source).unwrap_err().remove(0);
    let sources = Sources::new([source.as_ref()]);
    let human = rava_diagnostics::human(&diagnostic, &sources, false);
    assert_eq!(
        human,
        "This expression closes with `)`, but found `]`.\n\n 2    return (1]\n               ^\n\n 2    return (1]\n             ^ This is the opening delimiter.\nsyntax.rava · line 2\n\nReplace this closing delimiter with `)`.\n\nsyntax.rava · line 2\n"
    );
    let json = rava_diagnostics::machine::diagnostic_json(&sources, &diagnostic);
    assert_eq!(json["explanation"]["reason"], "source.delimiter");
    assert_eq!(json["explanation"]["facts"][0]["value"]["expected"][0], ")");
}

#[test]
fn invalid_encoding_and_loading_retain_byte_domain_evidence() {
    let d = SourceError::InvalidUtf8 {
        offset: 11,
        length: Some(1),
    }
    .diagnostic("é.rava");
    let e = d.explanation.as_ref().unwrap();
    e.validate().unwrap();
    assert_eq!(e.reason, Reason::SourceEncoding);
    assert!(
        matches!(&e.facts[0].value, FactValue::Source { name, byte_offset: Some(11), byte_length: Some(1) } if name == "é.rava")
    );
    let human = rava_diagnostics::human(&d, &Sources::new([]), false);
    assert_eq!(
        human,
        "`é.rava` contains invalid UTF-8 at byte 11.\n\nSave the source as UTF-8. The byte offset identifies the first invalid sequence.\n"
    );
    let d = SourceError::TooLarge {
        limit: 16,
        observed: 17,
    }
    .diagnostic("large.rava");
    d.explanation.as_ref().unwrap().validate().unwrap();
    assert_eq!(d.code, "E_LIMIT");
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(
                f.value,
                FactValue::Budget {
                    maximum: Some(16),
                    observed: Some(17),
                    ..
                }
            ))
    );
    let d =
        SourceError::Io(std::io::Error::from(std::io::ErrorKind::NotFound)).diagnostic("gone.rava");
    d.explanation.as_ref().unwrap().validate().unwrap();
    assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::SourceRead);
    assert_eq!(d.code, "E_IO");
}
