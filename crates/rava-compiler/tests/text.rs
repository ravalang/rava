mod support;
use rava_source::{SourceLimit, SourceStore};
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("text.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn run(text: &str) -> String {
    let p = rava_compiler::compile(&source(text)).unwrap_or_else(|e| panic!("{text}\n{e:?}"));
    rava_reference::execute(&p, Default::default())
        .unwrap_or_else(|e| panic!("{text}\n{e:?}"))
        .output
}
fn document(language: &str, annotations: &str, provenance: &str, content: &str) -> String {
    format!(
        "call make text(content: {content}, language: \"{language}\", annotations: {annotations}, provenance: {provenance})"
    )
}
#[test]
fn plain_literals_dynamic_structure_and_projections() {
    assert_eq!(
        run(
            "def main() ret Bool =\n  return text\"Olá\\n\" == call make plain text(from: \"Olá\\n\")\n"
        ),
        "true\n"
    );
    assert_eq!(
        run("def main() ret Text =\n  return text\"Olá\\n\"\n"),
        "\"Olá\\n\"\n"
    );
    for (field, result, expected) in [
        ("language", "String", "und\n"),
        ("annotations", "List of TextAnnotation", "[]\n"),
        ("provenance", "List of TextProvenance", "[]\n"),
    ] {
        assert_eq!(
            run(&format!(
                "def main() ret {result} =\n  let text be text\"x\"\n  return text's {field}\n"
            )),
            expected
        );
    }
    assert_eq!(
        run(
            "def main() ret List of TextBlock =\n  let text be text\"x\"\n  return text's content\n"
        ),
        "[TextBlock.Paragraph([TextInline.Literal(\"x\")])]\n"
    );
}
#[test]
fn language_and_metadata_validation_precedence() {
    for (lang, annotations, provenance, expected) in [
        (
            "",
            "[TextAnnotation {name: \"\", value: \"x\"}]",
            "[]",
            "InvalidLanguage",
        ),
        (
            "en",
            "[TextAnnotation {name: \"\", value: \"x\"}]",
            "[TextProvenance {source: \"\", operation: \"\", reference: absent}]",
            "InvalidAnnotation",
        ),
        (
            "und",
            "[]",
            "[TextProvenance {source: \"source\", operation: \"op\", reference: present with \"\"}]",
            "InvalidProvenance",
        ),
        ("en-a-ab-a-cd", "[]", "[]", "InvalidLanguage"),
        ("sl-rozaj-ROZAJ", "[]", "[]", "InvalidLanguage"),
    ] {
        assert_eq!(
            run(&format!(
                "def main() ret Outcome of Text because TextIssue =\n  return {}\n",
                document(lang, annotations, provenance, "[]")
            )),
            format!("imperfect(TextIssue.{expected})\n")
        );
    }
    let badspan = "[TextBlock.Paragraph with [TextInline.Span with TextSpan {children: [], annotations: [TextAnnotation {name: \"\", value: \"x\"}]}]]";
    assert_eq!(
        run(&format!(
            "def main() ret Outcome of Text because TextIssue =\n  return {}\n",
            document("und", "[]", "[]", badspan)
        )),
        "imperfect(TextIssue.InvalidAnnotation)\n"
    );
    for lang in [
        "EN-US",
        "i-KLINGON",
        "x-Made-Up",
        "zh-cmn-Hans-CN",
        "en-a-AbC-x-Q",
    ] {
        assert_eq!(
            run(&format!(
                "def main() ret Outcome of String because TextIssue =\n  let t be {}?\n  return perfect with t's language\n",
                document(lang, "[]", "[]", "[]")
            )),
            format!("perfect(\"{}\")\n", lang.to_ascii_lowercase())
        );
    }
}
#[test]
fn structure_empty_paragraphs_spans_and_sections() {
    let body = r#"def main() ret Outcome of String because TextIssue =
  let empty be call make text(content: [], language: "und", annotations: [], provenance: [])?
  let t be call make text(content: [TextBlock.Section with empty, TextBlock.Paragraph with [], TextBlock.Paragraph with [TextInline.Span with TextSpan {children: [TextInline.Literal with "a", TextInline.LineBreak, TextInline.Literal with "b"], annotations: []}], TextBlock.Section with empty, TextBlock.Section with text"c", TextBlock.Paragraph with []], language: "und", annotations: [], provenance: [])?
  return perfect with call plain text(from: t)
"#;
    assert_eq!(run(body), "perfect(\"\\n\\na\\nb\\n\\nc\\n\\n\")\n");
    assert_eq!(
        run(
            "def main() ret Outcome of Bool because TextIssue =\n  let t be call make text(content: [], language: \"und\", annotations: [], provenance: [])?\n  return perfect with (t != text\"\" and call plain text(from: t) == \"\")\n"
        ),
        "perfect(true)\n"
    );
}
#[test]
fn composition_retains_metadata_and_explicit_policy() {
    let prefix = r#"def main() ret Outcome of Text because TextIssue =
  let a be call make text(content: [TextBlock.Paragraph with [TextInline.Literal with "a"]], language: "PT-ao", annotations: [TextAnnotation {name: "x", value: "1"}, TextAnnotation {name: "x", value: "2"}], provenance: [TextProvenance {source: "source", operation: "op", reference: absent}])?
  let b be call make text(content: [], language: "EN", annotations: [], provenance: [])?
"#;
    assert_eq!(
        run(&format!(
            "{prefix}  return call compose text(first: a, second: b, policy: TextLanguagePolicy.RequireSame)\n"
        )),
        "imperfect(TextIssue.LanguageConflict((\"pt-ao\", \"en\")))\n"
    );
    let prefix = prefix.replace("Outcome of Text", "Outcome of Bool");
    assert_eq!(
        run(&format!(
            "{prefix}  let c be call compose text(first: a, second: b, policy: TextLanguagePolicy.PreserveEach)?\n  let expected be call make text(content: [TextBlock.Section with a, TextBlock.Section with b], language: \"und\", annotations: [], provenance: [])?\n  return perfect with (c == expected and c's language == \"und\")\n"
        )),
        "perfect(true)\n"
    );
}

#[test]
fn joined_text_preserves_metadata_and_exact_content() {
    assert_eq!(
        run(include_str!("fixtures/concepts/text-joining.rava")),
        "perfect(true)\n"
    );
}

#[test]
fn exhaustive_text_block_matches_require_joined() {
    let old = "def describe(block of TextBlock) ret String =\n  return when block\n    is TextBlock.Paragraph with _ then\n      yield \"paragraph\"\n    is TextBlock.Section with _ then\n      yield \"section\"\ndef main() ret String =\n  return call describe(block: TextBlock.Joined with [text\"a\", text\"b\"])\n";
    let errors = rava_compiler::compile(&source(old)).unwrap_err();
    assert!(
        errors.iter().any(|e| e.code == "E_EXHAUSTIVE"),
        "{errors:?}"
    );
    assert!(format!("{errors:?}").contains("Joined"));
    let complete = old.replace(
        "def main()",
        "    is TextBlock.Joined with _ then\n      yield \"joined\"\ndef main()",
    );
    assert_eq!(run(&complete), "joined\n");
}
#[test]
fn metadata_equality_and_generic_captures() {
    assert_eq!(
        run(r#"type Box with any T has
  value of T
def identity with any T(value of T) ret T =
  return value
def main() ret Bool =
  let doc be text"captured"
  let f be function () ret Text =
    return doc
  let box be Box {value: call identity(value: call f())}
  return box's value == doc
"#),
        "true\n"
    );
    for (a, b) in [
        (
            "[TextAnnotation {name: \"x\", value: \"1\"}]",
            "[TextAnnotation {name: \"x\", value: \"2\"}]",
        ),
        (
            "[TextAnnotation {name: \"x\", value: \"1\"}, TextAnnotation {name: \"x\", value: \"2\"}]",
            "[TextAnnotation {name: \"x\", value: \"2\"}, TextAnnotation {name: \"x\", value: \"1\"}]",
        ),
    ] {
        assert_eq!(
            run(&format!(
                "def main() ret Outcome of Bool because TextIssue =\n  let a be {}?\n  let b be {}?\n  return perfect with (a != b)\n",
                document("und", a, "[]", "[]"),
                document("und", b, "[]", "[]")
            )),
            "perfect(true)\n"
        );
    }
}
#[test]
fn root_is_private_and_text_has_no_order() {
    for src in [
        "def main() ret Text =\n  return Text {content: [], language: \"und\", annotations: [], provenance: []}\n",
        "def main() ret Bool =\n  return text\"a\" < text\"b\"\n",
        "def main() ret String =\n  let t be text\"a\"\n  return t's content\n",
    ] {
        let e = rava_compiler::compile(&source(src)).unwrap_err();
        assert_eq!(e[0].code, "E_TYPE", "{e:?}");
    }
}
#[test]
fn core_rejects_role_fields_operation_and_private_root_mutations() {
    use rava_core::*;
    let p=rava_compiler::compile(&source("def main() ret Outcome of Text because TextIssue =\n  return call make text(content: [], language: \"und\", annotations: [], provenance: [])\n")).unwrap();
    let text = p
        .metadata()
        .iter()
        .find(|m| m.role == TypeRole::Text)
        .unwrap()
        .ty;
    let Type::Record(id) = text else { panic!() };
    for field in 0..4 {
        let mut records = p.records().to_vec();
        records[id.0].fields[field].ty = Type::Int;
        assert!(
            support::reverify(
                &p,
                p.functions().to_vec(),
                records,
                p.variants().to_vec(),
                p.metadata().to_vec()
            )
            .is_err()
        );
    }
    let mut metadata = p.metadata().to_vec();
    metadata.iter_mut().find(|m| m.ty == text).unwrap().role = TypeRole::Nominal;
    assert!(
        support::reverify(
            &p,
            p.functions().to_vec(),
            p.records().to_vec(),
            p.variants().to_vec(),
            metadata
        )
        .is_err()
    );
    let mut functions = p.functions().to_vec();
    for f in &mut functions {
        for b in &mut f.blocks {
            if let Some(i) = b
                .instructions
                .iter()
                .find(|i| {
                    matches!(
                        i.operation,
                        Operation::Collection {
                            operation: CollectionOp::MakeText,
                            ..
                        }
                    )
                })
                .cloned()
            {
                let Operation::Collection { arguments, .. } = i.operation else {
                    unreachable!()
                };
                let destination = Register(f.registers.len());
                f.registers.push(RegisterInfo {
                    ty: text,
                    span: i.span,
                    name: None,
                });
                b.instructions.push(Instruction {
                    destination,
                    span: i.span,
                    operation: Operation::ConstructRecord {
                        record: id,
                        fields: arguments,
                    },
                });
            }
        }
    }
    let error = support::reverify(
        &p,
        functions,
        p.records().to_vec(),
        p.variants().to_vec(),
        p.metadata().to_vec(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("private"), "{error}");
}
