use rava_source::{SourceLimit, SourceStore};

fn compile(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("members.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}

#[test]
fn fields_select_list_occurrences_set_values_and_generic_aliases() {
    let p = compile(include_str!("fixtures/concepts/members-fields.rava")).unwrap();
    assert_eq!(
        rava_reference::execute(&p, Default::default())
            .unwrap()
            .output,
        format!("[{}]\n", ["true"; 10].join(", "))
    );
    let rule = p
        .explanations()
        .iter()
        .find(|r| r.name == "Members.small team")
        .unwrap();
    assert_eq!(rule.selector.as_deref(), Some("field people"));
    assert_eq!(rule.counting_policy.as_deref(), Some("occurrences"));
}

#[test]
fn unused_field_declarations_are_checked_at_the_field_token() {
    for (subject, owner, field) in [
        (
            "type Team has\n  people of List of Int\n",
            "Team",
            "missing",
        ),
        ("type Team has\n  people of Int\n", "Team", "people"),
        (
            "closed type Team has\n  people of List of Int\n",
            "Team",
            "people",
        ),
        (
            "type Team is either\n  People with List of Int\n",
            "Team",
            "people",
        ),
        ("", "Int", "people"),
    ] {
        let text = format!(
            "{subject}members people of {owner} use its {field}\ndef main() ret Int =\n  return 0\n"
        );
        let source = SourceStore::default()
            .add("bad-members.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&source).unwrap_err();
        for diagnostic in &errors {
            diagnostic.explanation.as_ref().unwrap().validate().unwrap();
            let json = rava_diagnostics::machine::diagnostic_json(
                &rava_diagnostics::Sources::new([source.as_ref()]),
                diagnostic,
            );
            assert_eq!(json["severity"], "error");
        }
        assert!(
            errors.iter().any(|d| d.code == "E_TYPE"
                && d.labels
                    .iter()
                    .any(|label| label.primary && source.slice(label.span).unwrap() == field)),
            "{text}\n{errors:#?}"
        );
    }
}

#[test]
fn field_chains_and_missing_fields_are_syntax_errors() {
    for selector in ["its", "its people.items", "its people's items"] {
        let text = format!(
            "type Team has\n  people of List of Int\nmembers people of Team use {selector}\n"
        );
        let errors = compile(&text).unwrap_err();
        assert!(
            errors.iter().any(|d| d.code == "E_PARSE"),
            "{selector}: {errors:#?}"
        );
    }
}

#[test]
fn field_selection_and_layout_are_in_rule_identity() {
    let text = "domain Members\ntype Team has\n  people of List of Int\n  and backup of List of Int\nnoun team names Team\nmembers people of Team use its people\nA small team must have at most 3 people\n";
    let fingerprint = |text: &str| {
        compile(text)
            .unwrap()
            .explanations()
            .iter()
            .find(|e| e.name == "Members.small team")
            .unwrap()
            .fingerprint
            .clone()
            .unwrap()
    };
    let first = fingerprint(text);
    assert_ne!(
        first,
        fingerprint(&text.replace("use its people", "use its backup"))
    );
    assert_ne!(
        first,
        fingerprint(&text.replace("people of List of Int", "people of Set of Int"))
    );
    assert_eq!(first, fingerprint(&format!("# extra commentary\n{text}")));
}

#[test]
fn qualified_field_selection_is_in_rule_identity() {
    let text = "domain Members\ntype Team has\n  people of List of Int\n  and backup of List of Int\nnoun team names Team\nmembers people of Team use its people\nrule positive for Int =\n  it > 0\nA small team must have at most 3 positive people\n";
    let fingerprint = |text: &str| {
        compile(text)
            .unwrap()
            .explanations()
            .iter()
            .find(|e| e.name == "Members.small team")
            .unwrap()
            .fingerprint
            .clone()
            .unwrap()
    };
    assert_ne!(
        fingerprint(text),
        fingerprint(&text.replace("use its people", "use its backup"))
    );
}
