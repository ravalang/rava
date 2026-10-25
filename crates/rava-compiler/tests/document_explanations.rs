use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};

fn failures(
    text: &str,
) -> (
    std::sync::Arc<rava_source::SourceSnapshot>,
    Vec<rava_source::Diagnostic>,
) {
    let source = SourceStore::default()
        .add("documents.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    for error in &errors {
        error
            .explanation
            .as_ref()
            .expect("structured explanation")
            .validate()
            .unwrap();
    }
    (source, errors)
}

#[test]
fn json_colon_uses_an_insertion_anchor_and_retains_the_actual_grammar() {
    let text = "def main() ret Json =\n  return json\"\"\"{\"name\" 1}\"\"\"\n";
    let (source, errors) = failures(text);
    let d = &errors[0];
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::DocumentSyntax
    );
    let insertion = text.find("1}").unwrap();
    assert_eq!(d.labels[0].span.range(), insertion..insertion);
    assert!(d.message.contains(':'), "{}", d.message);
    let rendered =
        rava_diagnostics::human(d, &rava_diagnostics::Sources::new([source.as_ref()]), false);
    assert!(rendered.contains("⟨:⟩1"), "{rendered}");
}

#[test]
fn json_duplicate_keys_show_both_original_spellings_across_line_endings() {
    for newline in ["\n", "\r\n", "\r"] {
        let text =
            "# café 😀\ndef main() ret Json =\n  return json\"\"\"{\"é\":1,\"\\u00e9\":2}\"\"\"\n"
                .replace('\n', newline);
        let (source, errors) = failures(&text);
        let d = &errors[0];
        assert_eq!(
            d.explanation.as_ref().unwrap().reason,
            Reason::DocumentDuplicateKey
        );
        assert_eq!(source.slice(d.labels[0].span).unwrap(), "\"\\u00e9\"");
        assert_eq!(source.slice(d.labels[1].span).unwrap(), "\"é\"");
        assert!(d.message.contains('é'));
    }
}

#[test]
fn json_limits_retain_the_limit_and_measured_demand() {
    let (source, errors) = failures("def main() ret Json =\n  return json\"\"\"1e4097\"\"\"\n");
    let d = &errors[0];
    assert_eq!(d.code, "E_LIMIT");
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::DocumentLimit
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "1e4097");
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Budget { name, maximum: Some(4096), observed: Some(4097) } if name == "exponent magnitude")));
}

#[test]
fn json_insertions_explain_the_format_context_and_accepted_types() {
    let (source, errors) = failures(
        "def main() ret Json =\n  let amount be 1.25\n  return json\"\"\"{\"amount\":${amount}}\"\"\"\n",
    );
    let d = &errors[0];
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::InterpolationType
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "amount");
    assert!(d.message.contains("Number"));
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Alternatives { names, .. } if names.contains(&"FiniteDecimal".into()))));
    let (_, errors) = failures(
        "def main() ret Json =\n  let name be \"Ada\"\n  return json\"\"\"{\"name\":\"${name}\"}\"\"\"\n",
    );
    assert_eq!(
        errors[0].explanation.as_ref().unwrap().reason,
        Reason::DocumentSyntax
    );
    assert!(
        errors[0]
            .notes
            .iter()
            .any(|n| n.contains("complete value position"))
    );
}

#[test]
fn markup_ranges_preserve_original_entities_tags_and_missing_closers() {
    for newline in ["\n", "\r\n", "\r"] {
        let text =
            "def main() ret Html =\n  return html\"\"\"<p>é$${literal}\n&unknown;</p>\"\"\"\n"
                .replace('\n', newline);
        let (source, errors) = failures(&text);
        assert_eq!(source.slice(errors[0].labels[0].span).unwrap(), "&unknown;");
    }
    let (source, errors) =
        failures("def main() ret Html =\n  return html\"\"\"<section><p>x</section>\"\"\"\n");
    let d = &errors[0];
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "</section>");
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "<p");
    assert!(d.message.contains("</p>"));
    let (source, errors) = failures("def main() ret Html =\n  return html\"\"\"<p>x\"\"\"\n");
    let rendered = rava_diagnostics::human(
        &errors[0],
        &rava_diagnostics::Sources::new([source.as_ref()]),
        false,
    );
    assert!(rendered.contains("⟨</p>⟩\"\"\""), "{rendered}");
}

#[test]
fn markup_explains_profile_url_and_duplicate_attribute_rules() {
    for (body, reason, needle) in [
        ("<p onclick=\"x\"/>", Reason::MarkupProfile, "onclick"),
        (
            "<a href=\"http://example.test/\">x</a>",
            Reason::MarkupUrl,
            "HTTPS",
        ),
        (
            "<p CLASS=\"x\" class=\"y\"/>",
            Reason::DocumentDuplicateAttribute,
            "twice",
        ),
        (
            "<ul><p>x</p></ul>",
            Reason::MarkupProfile,
            "children of <ul>",
        ),
    ] {
        let (_, errors) = failures(&format!(
            "def main() ret Html =\n  return html\"\"\"{body}\"\"\"\n"
        ));
        let d = &errors[0];
        assert_eq!(d.explanation.as_ref().unwrap().reason, reason);
        assert!(d.message.contains(needle), "{d:?}");
    }
}

#[test]
fn insertions_explain_types_and_markdown_block_placement() {
    for (kind, body, accepted) in [
        ("html", "<p>${value}</p>", "Html"),
        ("jsx", "<p>${value}</p>", "Ui"),
        ("html", "<a href=\"${value}\">x</a>", "SafeUrl"),
        ("markdown", "${value}", "Markdown"),
    ] {
        let (_, errors) = failures(&format!(
            "def main() ret Unit =\n  let value be 42\n  let document be {kind}\"\"\"{body}\"\"\"\n  return unit\n"
        ));
        let e = errors[0].explanation.as_ref().unwrap();
        assert_eq!(e.reason, Reason::InterpolationType);
        assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Alternatives { names, .. } if names.iter().any(|n| n == accepted))));
    }
    let (_, errors) = failures(
        "def main() ret Markdown =\n  let value be markdown\"\"\"# title\"\"\"\n  return markdown\"\"\"inline ${value} text\"\"\"\n",
    );
    assert_eq!(
        errors[0].explanation.as_ref().unwrap().reason,
        Reason::InterpolationPlacement
    );
    assert!(errors[0].notes.iter().any(|n| n.contains("own paragraph")));
}

const COMPONENT: &str = "type Properties has\n  title of String\n  and count of Int\n\npublic def panel(properties of Properties, children of List of Ui) ret Ui =\n  return jsx\"\"\"<div/>\"\"\"\n\ndef main() ret Ui =\n  let count be 7\n";

#[test]
fn component_names_and_properties_use_checked_spelling_proposals() {
    let (source, errors) = failures(&format!(
        "{COMPONENT}  return jsx\"\"\"<Panle title=\"Hi\" count=\"${{count}}\"/>\"\"\"\n"
    ));
    let d = &errors[0];
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "Panle");
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::UnknownComponent
    );
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .proposals
            .iter()
            .any(|p| p.edits.iter().any(|e| e.replacement == "Panel")),
        "{d:?}"
    );
    let (source, errors) = failures(&format!(
        "{COMPONENT}  return jsx\"\"\"<Panel titel=\"Hi\" count=\"${{count}}\"/>\"\"\"\n"
    ));
    let d = &errors[0];
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "titel");
    assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::UnknownField);
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .proposals
            .iter()
            .any(|p| p.edits.iter().any(|e| e.replacement == "title")),
        "{d:?}"
    );
}

#[test]
fn components_explain_contracts_and_all_missing_properties() {
    let text = format!("{COMPONENT}  return jsx\"\"\"<Panel/>\"\"\"\n");
    let (_, errors) = failures(&text);
    let d = &errors[0];
    assert!(d.message.contains("title") && d.message.contains("count"));
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .proposals
            .iter()
            .any(|p| p.preview.contains("⟨String⟩") && p.preview.contains("⟨Int⟩"))
    );
    let (source, errors) = failures(&text.replace("public def", "def"));
    let d = &errors[0];
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::ComponentVisibility
    );
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "panel");
    let text = text.replace(
        "ret Ui =\n  return jsx",
        "ret Ui requires [Console] =\n  return jsx",
    );
    let (_, errors) = failures(&text);
    assert_eq!(
        errors[0].explanation.as_ref().unwrap().reason,
        Reason::ComponentContract
    );
    assert!(errors[0].message.contains("pure"));
}

#[test]
fn component_property_types_keep_the_field_requirement_origin() {
    let (source, errors) = failures(&format!(
        "{COMPONENT}  return jsx\"\"\"<Panel title=\"Hi\" count=\"seven\"/>\"\"\"\n"
    ));
    let d = &errors[0];
    assert!(
        d.message.contains("Int") && d.message.contains("String"),
        "{d:?}"
    );
    assert!(
        d.labels
            .iter()
            .skip(1)
            .any(|l| source.slice(l.span).unwrap().contains("count")),
        "{d:?}"
    );
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Document { format, context } if format == "JSX" && context.contains("Panel"))));
}

#[test]
fn paired_component_hint_changes_both_names_and_passes_recheck() {
    use rava_source::diagnostic::{ValidationResult, ValidationScope};
    let (source, errors) = failures(&format!(
        "{COMPONENT}  return jsx\"\"\"<Panle title=\"Hi\" count=\"${{count}}\"><p>x</p></Panle>\"\"\"\n"
    ));
    let e = errors[0].explanation.as_ref().unwrap();
    assert_eq!(e.reason, Reason::UnknownComponent);
    let p = e
        .proposals
        .iter()
        .find(|p| p.edits.iter().any(|e| e.replacement == "Panel"))
        .expect("paired component hint");
    assert_eq!(p.edits.len(), 2);
    for edit in &p.edits {
        assert_eq!(source.slice(edit.span).unwrap(), "Panle");
    }
    assert_eq!(
        p.validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked))
    );
}
