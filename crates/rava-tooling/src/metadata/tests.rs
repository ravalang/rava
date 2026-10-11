use super::*;
use parser::{AttachmentTarget, ExampleMode, Section};
use rava_source::{
    SourceLimit, SourceStore,
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
};
use std::sync::Arc;

#[test]
fn retention_failures_have_complete_diagnostic_evidence() {
    let source = source("# retained metadata\n");
    let span = source.span(2..10).unwrap();
    for at in [None, Some(span)] {
        let error = match retention::Memory::new_optional(retention::MAXIMUM + 1, at) {
            Ok(_) => panic!("excessive metadata was admitted"),
            Err(error) => error,
        };
        let explanation = error.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(
            &fact.value, rava_source::diagnostic::FactValue::Source { byte_offset, byte_length, .. }
                if *byte_offset == at.map(|s| s.range().start)
                    && *byte_length == at.map(|s| s.range().len()) && fact.origin == at
        )));
    }
}

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("metadata.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn comments(source: &SourceSnapshot) -> Vec<Span> {
    rava_syntax::lex(source)
        .unwrap()
        .into_iter()
        .filter(|t| t.kind == rava_syntax::Kind::Comment)
        .map(|t| t.span)
        .collect()
}
fn target(source: &SourceSnapshot, function: bool) -> AttachmentTarget {
    let start = source.text().find("public def sample").unwrap();
    AttachmentTarget {
        key: SymbolKey {
            module: ModuleIdentity::Standalone { domain: None },
            kind: if function {
                SymbolKind::Function
            } else {
                SymbolKind::Record
            },
            name: vec!["sample".into()],
        },
        declaration: source.span(start..source.text().len()).unwrap(),
        function,
    }
}
fn parse(text: &str) -> Result<Vec<parser::Attachment>, Diagnostic> {
    let source = source(text);
    parser::parse(
        &source,
        &comments(&source),
        &[target(&source, true)],
        &mut RequestBudget::default(),
    )
}
const DECL: &str = "public def sample() ret Bool =\n  return true\n";
fn complete(mode: &str) -> String {
    let mut text = "## @rava 1\n## A sample operation.\n## @capabilities []\n## @since \"0.1\"\n## @profiles [\"rava-0.1\"]\n".to_owned();
    for section in SECTIONS {
        text.push_str(&format!("## @{section}\n## The {section} contract.\n"));
    }
    text.push_str(&format!("## @example sample {mode}\n## ```rava\n## domain SampleConsumer\n## def main() ret Bool =\n##   return true\n## ```\n{DECL}"));
    text
}

#[test]
fn complete_sections_keep_author_prose_and_annotation_is_not_execution() {
    let parsed = parse(&complete("test")).unwrap();
    assert_eq!(parsed.len(), 1);
    let operation = &parsed[0];
    assert!(operation.complete());
    assert_eq!(operation.capabilities, Some(vec![]));
    assert_eq!(operation.sections.len(), 12);
    assert_eq!(operation.examples[0].mode, ExampleMode::Test);
    assert_eq!(
        operation.examples[0].text,
        "domain SampleConsumer\ndef main() ret Bool =\n  return true\n"
    );
    assert!(!parse(&complete("illustrative")).unwrap()[0].complete());
    assert!(!parse(&complete("check").replace("[\"rava-0.1\"]", "[]")).unwrap()[0].complete());
}

#[test]
fn attachment_copy_peaks_share_the_callers_remaining_metadata() {
    use retention::{MAXIMUM, Memory};
    let text = complete("test");
    let source = source(&text);
    let comments = comments(&source);
    let target = target(&source, true);
    let at = source.span(0..0).unwrap();
    let mut measured = Memory::new(0, at).unwrap();
    let first = parser::parse_with_memory(
        &source,
        &comments,
        std::slice::from_ref(&target),
        &mut RequestBudget::default(),
        &mut measured,
    )
    .unwrap();
    assert!(measured.peak() > measured.used());
    let run = |retained| {
        let mut memory = Memory::new(retained, at).unwrap();
        parser::parse_with_memory(
            &source,
            &comments,
            std::slice::from_ref(&target),
            &mut RequestBudget::default(),
            &mut memory,
        )
    };
    let exact = run(MAXIMUM - measured.peak()).unwrap();
    assert_eq!(first[0].documentation, exact[0].documentation);
    assert_eq!(first[0].sections, exact[0].sections);
    assert_eq!(first[0].examples, exact[0].examples);
    let failure = run(MAXIMUM - measured.peak() + 1).unwrap_err();
    assert_eq!(failure.code, "E_LIMIT");
    assert_eq!(failure.labels.first().map(|label| label.span), Some(at));
}

#[test]
fn escaped_directive_arrays_retain_their_values_with_preallocated_peaks() {
    use retention::{MAXIMUM, Memory};
    let values = (0..700)
        .map(|index| format!("café 😀 {index:04}"))
        .collect::<Vec<_>>();
    let array = serde_json::to_string(&values)
        .unwrap()
        .replace('é', "\\u00e9")
        .replace('😀', "\\ud83d\\ude00");
    let text = format!("## @rava 1\n## @capabilities {array}\n{DECL}");
    let source = source(&text);
    let comments = comments(&source);
    let targets = [target(&source, true)];
    let at = source.span(0..0).unwrap();
    let mut memory = Memory::new(0, at).unwrap();
    let parsed = parser::parse_with_memory(
        &source,
        &comments,
        &targets,
        &mut RequestBudget::default(),
        &mut memory,
    )
    .unwrap();
    assert_eq!(parsed[0].capabilities.as_ref().unwrap(), &values);
    assert!(memory.peak() > memory.used());
    assert!(
        parser::parse_with_memory(
            &source,
            &comments,
            &targets,
            &mut RequestBudget::default(),
            &mut Memory::new(MAXIMUM - memory.peak() + 1, at).unwrap()
        )
        .is_err()
    );
}

#[test]
fn comment_markers_inside_multiline_literals_are_not_metadata() {
    let text = format!("{DECL}  let example be markdown\"\"\"\n## @rava 2\n## @unknown\n\"\"\"\n");
    assert!(parse(&text).unwrap().is_empty());
    assert!(
        parse(&format!("## Ordinary comment\n{DECL}"))
            .unwrap()
            .is_empty()
    );
    assert!(parse(&format!("## @ravaish 1\n{DECL}")).unwrap().is_empty());
}

#[test]
fn all_opted_in_invalid_fields_and_attachments_fail_at_original_bytes() {
    for block in [
        "## @rava 2\n",
        "## @rava 1 \n",
        "## @rava 1\n\n",
        "## @rava 1\n# interruption\n",
        "## @rava 1\nimport Other as Other\n",
        "## @rava 1\n## @unknown\n",
        "## @rava 1\n## @rava 1\n",
        "## @rava 1\n## @test extra\n",
        "## @rava 1\n## @test\n## @test\n",
        "## @rava 1\n## @meaning\n",
        "## @rava 1\n## @meaning inapplicable\n## none\n",
        "## @rava 1\n## @authority inapplicable\n##   \n",
        "## @rava 1\n## @since 1\n",
        "## @rava 1\n## @since \"\"\n",
        "## @rava 1\n## @profiles [\"x\",\"x\"]\n",
        "## @rava 1\n## @capabilities [false]\n",
        "## @rava 1\n## @capabilities []\n## stray prose\n",
        "## @rava 1\n## @example Bad test\n",
        "## @rava 1\n## @example sample unknown\n",
        "## @rava 1\n## @example sample test extra\n",
        "## @rava 1\n## @example sample test\n## ```rust\n## ```\n",
        "## @rava 1\n## @example sample test\n## ```rava\n## unfinished\n",
        "## @rava 1\n## @grant input\n",
        "## @rava 1\n## @grant Input The file.\n",
        "## @rava 1\n## @grant input The file.\n## @grant input Again.\n",
    ] {
        let source = source(&format!("{block}{DECL}"));
        let error = parser::parse(
            &source,
            &comments(&source),
            &[target(&source, true)],
            &mut RequestBudget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, "E_METADATA", "{block}");
        assert!(!error.labels.is_empty(), "{block}");
        for label in &error.labels {
            source.slice(label.span).unwrap();
        }
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn fenced_markdown_ignores_directives_and_permitted_inapplicable_sections_keep_reasons() {
    let text = format!(
        "## @rava 1\n## ```text\n## @unknown is literal prose\n## ```\n## @authority inapplicable\n## No grant is needed.\n## @cancellation inapplicable\n## No host activity occurs.\n## @interoperability inapplicable\n## This example has no native boundary.\n{DECL}"
    );
    let parsed = parse(&text).unwrap();
    assert!(
        parsed[0]
            .documentation
            .as_ref()
            .unwrap()
            .text
            .contains("@unknown")
    );
    for section in ["authority", "cancellation", "interoperability"] {
        assert!(matches!(
            parsed[0].sections[section],
            Section::Inapplicable(_)
        ));
    }
    assert!(!parsed[0].complete());
}

#[test]
fn operation_and_test_directives_require_compiler_classified_functions() {
    for block in [
        "## @test\n",
        "## @since \"0.1\"\n",
        "## @cost\n## Constant.\n",
    ] {
        let source = source(&format!("## @rava 1\n{block}{DECL}"));
        assert!(
            parser::parse(
                &source,
                &comments(&source),
                &[target(&source, false)],
                &mut RequestBudget::default()
            )
            .is_err()
        );
    }
    let source = source(&format!("## @rava 1\n## Plain type documentation.\n{DECL}"));
    assert!(
        parser::parse(
            &source,
            &comments(&source),
            &[target(&source, false)],
            &mut RequestBudget::default()
        )
        .is_ok()
    );
}

#[test]
fn examples_map_unicode_crlf_and_cross_line_ranges_without_stripped_prefixes() {
    let text = format!(
        "## @rava 1\r\n## @example unicode check\r\n## ```rava\r\n## domain UnicodeExample\r\n## def main() ret String =\r\n##   return \"é😀\"\r\n## ```\r\n{DECL}"
    );
    let source = source(&text);
    let parsed = parser::parse(
        &source,
        &comments(&source),
        &[target(&source, true)],
        &mut RequestBudget::default(),
    )
    .unwrap();
    let example = &parsed[0].examples[0];
    assert!(example.text.ends_with("\r\n"));
    let spans = source_map::original_spans(
        &source,
        &example.text,
        &example.segments,
        0..example.text.len(),
    )
    .unwrap();
    assert_eq!(spans.len(), 3);
    assert_eq!(
        spans
            .iter()
            .map(|s| source.slice(*s).unwrap())
            .collect::<String>(),
        example.text
    );
    assert!(
        spans
            .iter()
            .all(|s| !source.slice(*s).unwrap().starts_with("##"))
    );
    let emoji = example.text.find('😀').unwrap();
    assert!(
        source_map::original_spans(
            &source,
            &example.text,
            &example.segments,
            emoji + 1..emoji + 2
        )
        .is_none()
    );
    let at = example.segments[1].generated.start;
    let mapped =
        source_map::original_spans(&source, &example.text, &example.segments, at..at).unwrap();
    assert_eq!(mapped, vec![example.segments[1].original.start_anchor()]);
    let stale = self::source(&text);
    assert!(source_map::original_spans(&stale, &example.text, &example.segments, 0..1).is_none());
}

#[test]
fn exact_block_and_request_limits_reject_the_first_excess_before_example_copy() {
    let prefix = "## @rava 1\n## ";
    let mut text = format!(
        "{prefix}{}\n{DECL}",
        "x".repeat(MAX_BLOCK_BYTES - prefix.len() - 1)
    );
    assert!(parse(&text).is_ok());
    text.insert(prefix.len(), 'x');
    assert_eq!(
        parse(&text).unwrap_err().explanation.unwrap().reason,
        Reason::MetadataLimit
    );
    let text = format!("## @rava 1\n## @test\n{DECL}");
    let source = source(&text);
    let comments = comments(&source);
    let target = target(&source, true);
    let mut budget = RequestBudget {
        blocks: MAX_BLOCKS - 1,
        ..Default::default()
    };
    parser::parse(
        &source,
        &comments,
        std::slice::from_ref(&target),
        &mut budget,
    )
    .unwrap();
    assert!(parser::parse(&source, &comments, &[target], &mut budget).is_err());
    let source = self::source(&complete("check"));
    for budget in [
        RequestBudget {
            examples: MAX_EXAMPLES,
            ..Default::default()
        },
        RequestBudget {
            example_bytes: MAX_EXAMPLE_TOTAL_BYTES,
            ..Default::default()
        },
    ] {
        assert!(
            parser::parse(
                &source,
                &self::comments(&source),
                &[self::target(&source, true)],
                &mut budget.clone()
            )
            .is_err()
        );
    }
}

#[test]
fn example_ids_and_declaration_example_limits_are_closed() {
    let example = |id: &str| {
        format!(
            "## @example {id} check\n## ```rava\n## domain Sample\n## def main() ret Bool =\n##   return true\n## ```\n"
        )
    };
    let mut text = "## @rava 1\n".to_owned();
    for i in 0..MAX_EXAMPLES_PER_DECLARATION {
        text.push_str(&example(&format!("e-{i}")));
    }
    assert_eq!(
        parse(&format!("{text}{DECL}")).unwrap()[0].examples.len(),
        32
    );
    text.push_str(&example("excess"));
    assert!(parse(&format!("{text}{DECL}")).is_err());
    assert!(
        parse(&format!(
            "## @rava 1\n{}{}{DECL}",
            example("repeated"),
            example("repeated")
        ))
        .is_err()
    );
}

#[test]
fn canonical_bytes_are_ascii_ordered_and_exactly_bounded() {
    let value = serde_json::json!({"z":"é😀\n\u{0}","a":[true,null,42]});
    let expected = b"{\"a\":[true,null,42],\"z\":\"e\\u0301\\ud83d\\ude00\\n\\u0000\"}\n";
    assert_eq!(canonical_json(&value, expected.len()).unwrap(), expected);
    assert_eq!(
        canonical_json(&value, expected.len() - 1),
        Err(CanonicalError::Limit)
    );
    assert_eq!(
        canonical_json(&serde_json::json!(1.5), 128),
        Err(CanonicalError::Number)
    );
    assert_eq!(
        canonical_json(&serde_json::json!({"é": 0}), 128),
        Err(CanonicalError::Key)
    );
}

#[test]
fn grant_purposes_repeat_once_per_label_and_attach_only_to_functions() {
    let attachments =
        parse(&format!("## @rava 1\n## Copies.\n## @grant input The file to copy.\n## @grant output Where it goes.\n{DECL}"))
            .unwrap();
    let grants = &attachments[0].grants;
    assert_eq!(grants.len(), 2);
    assert_eq!(
        (grants[0].label.as_str(), grants[0].text.as_str()),
        ("input", "The file to copy.")
    );
    assert_eq!(grants[1].label, "output");
    let text = format!("## @rava 1\n## @grant input The file.\n{DECL}");
    let source = source(&text);
    let error = parser::parse(
        &source,
        &comments(&source),
        &[target(&source, false)],
        &mut RequestBudget::default(),
    )
    .unwrap_err();
    assert!(error.message.contains("only to a function"));
}
