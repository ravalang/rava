use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason, ValidationResult},
};
use std::sync::Arc;

fn failure(text: &str, reason: Reason) -> (Arc<SourceSnapshot>, Diagnostic) {
    let source = SourceStore::default()
        .add("narrative.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    let diagnostic = errors
        .iter()
        .find(|d| d.explanation.as_ref().is_some_and(|e| e.reason == reason))
        .unwrap_or_else(|| panic!("expected {reason:?}: {errors:?}"))
        .clone();
    diagnostic.explanation.as_ref().unwrap().validate().unwrap();
    (source, diagnostic)
}
const TEAM: &str = "type Team has\n  people of List of Int\nnoun team names Team\ndef people(value of Team) ret List of Int =\n  return value.people\nmembers people of Team use people\n";

#[test]
fn vocabulary_spelling_uses_its_own_namespace_and_exact_phrase() {
    let (source, d) = failure(
        &format!("{TEAM}A valid tem must have at least 2 people\n"),
        Reason::UnknownNoun,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "tem");
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].edits[0].replacement,
        "team"
    );
    let (source, d) = failure(
        &format!("{TEAM}A valid team must have at least 2 peopl\n"),
        Reason::UnknownMembers,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "peopl");
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].edits[0].replacement,
        "people"
    );
    let (source, d) = failure(
        &TEAM.replace("use people", "use peopl"),
        Reason::UnknownSelector,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "peopl");
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].edits[0].replacement,
        "people"
    );
    let (source, d) = failure(
        &format!(
            "{TEAM}A valid team must have at least 2 people\ndef main() ret Bool =\n  return Team {{people: [1]}} satisfies valid tem\n"
        ),
        Reason::UnknownRule,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "valid tem");
    let e = d.explanation.as_ref().unwrap();
    assert_eq!(e.proposals[0].edits[0].replacement, "valid team");
    assert_eq!(
        e.proposals[0].validation.unwrap().1,
        ValidationResult::Checked
    );
}

#[test]
fn vocabulary_contracts_explain_subject_selector_and_sentence_shape() {
    failure("noun number names Int\n", Reason::VocabularyNominal);
    let (source, d) = failure(
        &TEAM.replace(
            "ret List of Int =\n  return value.people",
            "ret Int =\n  return 1",
        ),
        Reason::VocabularySelector,
    );
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "Int");
    failure(
        &TEAM.replace("ret List of Int =", "ret List of Int requires [Network] ="),
        Reason::VocabularySelector,
    );
    failure(
        &format!("{TEAM}A team must have at least 2 people\n"),
        Reason::SentenceQualifier,
    );
    failure(
        &format!("{TEAM}A valid team must have at least count people\n"),
        Reason::SentenceThreshold,
    );
    let (source, d) = failure(
        &format!("{TEAM}noun team names Team\n"),
        Reason::DuplicateDeclaration,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "team");
    assert!(d.labels[0].span.range().start > d.labels[1].span.range().start);
}

#[test]
fn rule_subject_and_predicate_failures_retain_the_declared_rule() {
    let (source, d) = failure("rule positive for Int =\n  1\n", Reason::RulePredicate);
    assert!(d.message.contains("positive"));
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap() == "positive")
    );
    let (_, d) = failure(
        "rule positive for Int =\n  it > 0\ndef main() ret Bool =\n  return true satisfies positive\n",
        Reason::RuleSubject,
    );
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Rule { name, subject } if name == "positive" && subject == "Int")));
}

#[test]
fn quantifiers_keep_population_bounds_and_outcome_handling() {
    failure(
        "def main() ret Bool =\n  return all 4 as item satisfy true\n",
        Reason::QuantifierInput,
    );
    let (source, d) = failure(
        "def main() ret Bool =\n  return at least 101% of [true] as flag satisfy flag\n",
        Reason::QuantifierPercentage,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "101%");
    let (_, d) = failure(
        include_str!(
            "../../../docs/spec/v0.1/conformance/static-negative/counted-outcome-predicate.rava"
        ),
        Reason::QuantifierPredicate,
    );
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Population { carrier, element, .. } if carrier == "List of Bool" && element == "Bool")));
    assert!(
        d.explanation.as_ref().unwrap().proposals[0]
            .preview
            .contains("imperfect")
    );
    failure(
        "def test(count of Int) ret Bool =\n  return at least count of [true] as flag satisfy flag\ndef main() ret Int =\n  return 0\n",
        Reason::QuantifierCount,
    );
}

#[test]
fn query_errors_keep_stage_carriers_rows_and_terminal_destinations() {
    failure(
        "def main() ret List of Int =\n  return from 1 as value\n    keep those where true\n",
        Reason::QueryInput,
    );
    let (_, d) = failure(
        "def main() ret List of Int =\n  return from [1] as value\n    keep those where value\n",
        Reason::QueryType,
    );
    assert!(d.message.contains("keep those where"));
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::QueryStage { input, row: Some((name, ty)), .. } if input == "List of Int" && name == "value" && ty == "Int")));
    let (source, d) = failure(
        include_str!(
            "../../../docs/spec/v0.1/conformance/static-negative/stage-after-aggregate.rava"
        ),
        Reason::QueryTerminal,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "count");
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "1");
    failure(
        "def main() ret List of Int =\n  return from [1] as value\n    then take first false\n",
        Reason::QueryType,
    );
    let (_, d) = failure(
        "def main() ret List of Bool =\n  return from [true] as flag\n    then sort by flag ascending\n",
        Reason::TypeConstraint,
    );
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::QueryStage { operation, .. } if operation.contains("sort"))));
}

#[test]
fn pure_contexts_name_the_rule_or_callback_that_requires_purity() {
    let effect = "def observe(value of Int) ret Bool requires [Console] =\n  return value > 0\n";
    for (body, phrase) in [
        (
            "rule positive for Int =\n  call observe(value: it)\n",
            "rule `positive`",
        ),
        (
            "def main() ret Bool =\n  return all [1] as item satisfy call observe(value: item)\n",
            "quantified predicate",
        ),
        (
            "def main() ret List of Int =\n  return from [1] as item\n    keep those where call observe(value: item)\n",
            "keep those where",
        ),
    ] {
        let (_, d) = failure(&format!("{effect}{body}"), Reason::RequiredEffects);
        assert!(d.message.contains(phrase), "{}", d.message);
        assert!(!d.message.contains("this guard"));
    }
}

#[test]
fn field_paths_keep_the_failing_owner_and_checked_replacement() {
    let header = "type Sale has\n  amount of Int\ntype Envelope has\n  sale of Sale\n";
    let (source, d) = failure(
        &format!(
            "{header}def read(value of Envelope) ret Option of Int =\n  return extract path \"sale.amont\" from value\ndef main() ret Int =\n  return 0\n"
        ),
        Reason::PathField,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "\"sale.amont\"");
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Selection { owner, segment, traversed, .. } if owner == "Sale" && *segment == 1 && traversed == &["sale"])));
    assert_eq!(e.proposals[0].edits[0].replacement, "\"sale.amount\"");
    assert_eq!(
        e.proposals[0].validation.unwrap().1,
        ValidationResult::Checked
    );
    for path in ["", "sale..amount"] {
        failure(
            &format!(
                "{header}def read(value of Envelope) ret Option of Int =\n  return extract path \"{path}\" from value\n"
            ),
            Reason::PathSyntax,
        );
    }
}

#[test]
fn opaque_paths_and_unicode_percentage_sources_keep_exact_evidence() {
    failure(
        "def read(value of Json) ret Option of Int =\n  return extract path \"amount\" from value\n",
        Reason::PathOpaque,
    );
    for newline in ["\n", "\r\n", "\r"] {
        let text = "# café 😀\ndef main() ret Bool =\n  return at least 100.0001% of [true] as flag satisfy flag\n".replace('\n', newline);
        let (source, d) = failure(&text, Reason::QuantifierPercentage);
        assert_eq!(source.slice(d.labels[0].span).unwrap(), "100.0001%");
        let position = source.position(d.labels[0].span.range().start).unwrap();
        assert_eq!(position.line, 3);
        let e = d.explanation.as_ref().unwrap();
        assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Bounds { maximum: Some(maximum), observed, .. } if maximum == "100" && observed == "100.0001")));
    }
}
