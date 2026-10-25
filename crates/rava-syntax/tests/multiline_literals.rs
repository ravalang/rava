//! Multi-line String and Text literals: the closing `"""` sets the margin, lines join with LF,
//! and the line break before the closing delimiter is not part of the value.
use rava_source::{SourceLimit, SourceStore};
use rava_syntax::{ExprKind, Statement};

#[test]
fn literal_strings_keep_dollars_and_decode_ordinary_escapes() {
    assert_eq!(
        returned("  return literal\"${missing} $$ \\n \\u{e9} \\\"\"\n").unwrap(),
        "${missing} $$ \n é \""
    );
    assert_eq!(
        returned("  return literal\"\"\"\n    Olá 🌱 ${missing}\n    $$ \\t\n    \"\"\"\n")
            .unwrap(),
        "Olá 🌱 ${missing}\n$$ \t"
    );
    assert!(returned("  return literal\"\\q\"\n").is_err());
    assert!(returned("  return literal \"no\"\n").is_err());
}

#[test]
fn multiline_unicode_is_decoded_at_character_boundaries() {
    assert_eq!(
        returned("  return \"\"\"\n    Olá 🌱\n    \"\"\"\n").unwrap(),
        "Olá 🌱"
    );
}

fn returned(body: &str) -> Result<String, String> {
    let text = format!("domain Literals\n\ndef main() ret String =\n{body}");
    let source = SourceStore::default()
        .add("literals.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let module = rava_syntax::parse(&source).map_err(|d| d[0].message.to_string())?;
    let statements = &module.functions[0].statements;
    for statement in statements {
        if let Statement::Let { value, .. } | Statement::Return(value) = statement
            && let ExprKind::String(value) = &value.kind
        {
            return Ok(value.clone());
        }
    }
    Err("no string".into())
}

#[test]
fn the_closing_delimiter_sets_the_margin() {
    let value = returned(
        "  let body be \"\"\"\n    Dear team,\n\n    the release tests pass.\n      Indented.\n    \"\"\"\n  return body\n",
    );
    assert_eq!(
        value.unwrap(),
        "Dear team,\n\nthe release tests pass.\n  Indented."
    );
}

#[test]
fn a_final_empty_line_gives_a_final_line_break() {
    let value = returned("  return \"\"\"\n    one\n\n    \"\"\"\n");
    assert_eq!(value.unwrap(), "one\n");
}

#[test]
fn escapes_quotes_and_three_quotes() {
    let value = returned("  return \"\"\"\n    say \"hi\"\\t\\\"\"\" end\n    \"\"\"\n");
    assert_eq!(value.unwrap(), "say \"hi\"\t\"\"\" end");
}

#[test]
fn refusals_name_the_line() {
    for (body, expected) in [
        (
            "  return \"\"\"text\n    \"\"\"\n",
            "starts on the line after",
        ),
        (
            "  return \"\"\"\n  less\n    \"\"\"\n",
            "indented less than its closing",
        ),
        ("  return \"\"\"\n\ttab\n    \"\"\"\n", "made of spaces"),
        (
            "  return \"\"\"\n    text \"\"\"\n",
            "stands alone on its own line",
        ),
        ("  return \"\"\"\n    never closed\n", "needs its closing"),
    ] {
        let message = returned(body).unwrap_err();
        assert!(message.contains(expected), "{body:?}: {message}");
    }
}
