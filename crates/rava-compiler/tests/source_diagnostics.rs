use rava_diagnostics::Sources;
use rava_source::{
    SourceError, SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};

#[test]
fn record_join_repair_is_rendered_once_and_keeps_its_edit() {
    for (text, advice) in [
        (
            "type Contact has\r\n  name of String\r\n  age of Int\r\n",
            "Add `and` here",
        ),
        (
            "type Contact has\n  and name of String\n",
            "Remove `and` before the first field",
        ),
    ] {
        let source = SourceStore::default()
            .add("record.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let d = rava_compiler::analyze(&source).diagnostics.remove(0);
        let sources = Sources::new([source.as_ref()]);
        assert_eq!(
            rava_diagnostics::human(&d, &sources, false)
                .matches(advice)
                .count(),
            1
        );
        let json = rava_diagnostics::machine::diagnostic_json(&sources, &d);
        assert_eq!(
            json["explanation"]["proposals"][0]["edits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}

#[test]
fn separated_literal_prefix_points_to_the_space_before_decoding_holes() {
    for ending in ["\n", "\r\n"] {
        for literal in ["\"${user.name}\"", "\"\"\"\n    ${user.name}\n    \"\"\""] {
            let text = format!("# Olá 🌱\ndef main() ret String =\n  return literal   {literal}\n")
                .replace('\n', ending);
            let source = SourceStore::default()
                .add("literal.rava", text.as_bytes(), SourceLimit::default())
                .unwrap();
            let errors = rava_compiler::compile(&source).unwrap_err();
            assert_eq!(errors.len(), 1, "{errors:?}");
            let d = &errors[0];
            assert!(d.message.contains("`literal` prefix"), "{d:?}");
            assert_eq!(source.slice(d.labels[0].span).unwrap(), "   ");
            assert!(d.notes.iter().any(|n| n.contains("Remove the space")));
            let fixed = text.replace("literal   ", "literal");
            let source = SourceStore::default()
                .add("fixed.rava", fixed.as_bytes(), SourceLimit::default())
                .unwrap();
            rava_compiler::compile(&source).unwrap();
        }
    }
}

#[test]
fn invalid_default_keeps_the_function_and_independent_errors_visible() {
    let text = "def count(value of Int default 1 + 2) ret Int =\n  return value\ndef main() ret Int =\n  return call count()\n";
    for body in [
        text.to_owned(),
        format!("{text}def other() ret Int =\n  return missing\n"),
    ] {
        let source = SourceStore::default()
            .add("default.rava", body.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(rava_syntax::parse_recovering(&source).complete().is_none());
        assert!(rava_compiler::compile(&source).is_err());
        let errors = rava_compiler::analyze(&source).diagnostics;
        assert!(
            errors
                .iter()
                .any(|d| d.message.starts_with("A default must")),
            "{errors:?}"
        );
        assert!(
            !errors
                .iter()
                .any(|d| d.message.contains("function named `count`")),
            "{errors:?}"
        );
        assert_eq!(errors.len(), if body == text { 1 } else { 2 }, "{errors:?}");
        if body != text {
            assert!(
                errors.iter().any(|d| d.message.contains("missing")),
                "{errors:?}"
            );
        }
    }
}

#[test]
fn invalid_defaults_are_opaque_even_when_recursive_or_unbound() {
    for default in [
        "call count()",
        "missing",
        "[1]",
        "present with 1",
        "\"${missing}\"",
    ] {
        let text = format!(
            "def count(value of Int default {default}) ret Int =\n  return value\ndef main() ret Int =\n  return call count()\n"
        );
        let source = SourceStore::default()
            .add("default.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::analyze(&source).diagnostics;
        assert_eq!(errors.len(), 1, "{default}: {errors:?}");
        assert!(
            errors[0].message.starts_with("A default must"),
            "{errors:?}"
        );
        assert!(rava_compiler::compile(&source).is_err());
    }
}

#[test]
fn missing_default_and_function_type_defaults_explain_the_local_contract() {
    for (text, message) in [
        (
            "def count(value of Int default) ret Int =\n  return value\ndef main() ret Int =\n  return call count()\n",
            "A default must",
        ),
        (
            "alias Counter to Function(value of Int default 1) ret (Int) requires []\n",
            "Defaults belong to named function declarations",
        ),
        (
            "def main() ret Int =\n  let counter be function(value of Int default 1) ret Int =\n    return value\n  return 0\n",
            "Defaults belong to named function declarations",
        ),
    ] {
        let source = SourceStore::default()
            .add("default.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::analyze(&source).diagnostics;
        assert!(
            errors.iter().any(|d| d.message.contains(message)),
            "{errors:?}"
        );
        assert!(
            !errors
                .iter()
                .any(|d| d.message.contains("function named `count`")),
            "{errors:?}"
        );
        assert!(rava_compiler::compile(&source).is_err());
    }
}

#[test]
fn record_join_recovery_keeps_types_and_independent_body_errors() {
    let text = "type Contact has\n  and name of String\n  age of Int\ndef contact() ret Contact =\n  return Contact { name: \"Ana\", age: 30 }\ndef main() ret Int =\n  return missing\n";
    let source = SourceStore::default()
        .add("record.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let parsed = rava_syntax::parse_recovering(&source);
    assert!(parsed.complete().is_none());
    assert_eq!(parsed.module.records.len(), 1);
    assert!(rava_compiler::compile(&source).is_err());
    let errors = rava_compiler::analyze(&source).diagnostics;
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors.iter().any(|d| d.message.contains("missing")));
    assert!(
        !errors
            .iter()
            .any(|d| d.message.contains("unknown type") || d.message.contains("no type"))
    );
}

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
        "This expression closes with `)`, but found `]`.\n\n 2    return (1]\n               ^\n\nLine 2:\n 2    return (1]\n             ^ This is the opening delimiter.\n\nReplace this closing delimiter with `)`.\n\nsyntax.rava · line 2\n"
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
