use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason, ValidationResult, ValidationScope},
};

fn errors(
    code: &str,
) -> (
    std::sync::Arc<rava_source::SourceSnapshot>,
    Vec<rava_source::Diagnostic>,
) {
    let source = SourceStore::default()
        .add("names.rava", code.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    for error in &errors {
        if let Some(e) = &error.explanation {
            assert_eq!(e.validate(), Ok(()), "{error:?}");
        }
    }
    (source, errors)
}
fn proposals(error: &rava_source::Diagnostic) -> Vec<&str> {
    error
        .explanation
        .as_ref()
        .unwrap()
        .proposals
        .iter()
        .flat_map(|p| &p.edits)
        .map(|e| e.replacement.as_str())
        .collect()
}

#[test]
fn function_phrases_have_exact_spans_and_checked_namespace_candidates() {
    let code = "def total price(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return call total pirce(value: 42)\n";
    let (source, errors) = errors(code);
    let d = &errors[0];
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::UnknownFunction
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "total pirce");
    assert_eq!(proposals(d), ["total price"]);
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked))
    );
    let (_, bad) = self::errors(&code.replace(
        "def total price(value of Int) ret Int =\n  return value",
        "def total price(value of Int) ret Bool =\n  return true",
    ));
    assert!(proposals(&bad[0]).is_empty(), "{bad:?}");
}

#[test]
fn labels_explain_the_signature_and_exclude_the_wrong_argument_type() {
    let code = "def multiply(value of Int, by factor of Int) ret Int =\n  return value times factor\ndef main() ret Int =\n  return call multiply(value: 6, byy: 7)\n";
    let (source, diagnostics) = errors(code);
    let d = &diagnostics[0];
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "byy");
    assert_eq!(proposals(d), ["by"]);
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Signature { name, parameters, result, .. } if name == "multiply" && parameters[1] == ("by".into(), "Int".into()) && result == "Int")));
    let (_, bad) = errors(&code.replace("byy: 7", "byy: true"));
    assert!(proposals(&bad[0]).is_empty(), "{bad:?}");
    let (_, duplicate) = errors(&code.replace("byy: 7", "by: 7, by: 8"));
    assert_eq!(
        duplicate[0].explanation.as_ref().unwrap().reason,
        Reason::DuplicateArgument
    );
    assert!(duplicate[0].labels.iter().any(|l| !l.primary));
    let (_, missing) = errors(&code.replace(", byy: 7", ""));
    assert_eq!(
        missing[0].explanation.as_ref().unwrap().reason,
        Reason::MissingArguments
    );
    assert_eq!(
        missing[0].explanation.as_ref().unwrap().proposals[0].preview,
        "by: ⟨Int⟩"
    );
}

#[test]
fn fields_stay_on_the_resolved_owner_and_use_the_actual_field_type() {
    let code = "type Sale has\n  amount of Int\ntype Account has\n  amout of Int\ndef main() ret Int =\n  let sale be Sale { amount: 42 }\n  return sale.amout\n";
    let (source, diagnostics) = errors(code);
    let d = &diagnostics[0];
    assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::UnknownField);
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "amout");
    assert_eq!(proposals(d), ["amount"]);
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Shape{owner,members} if owner == "Sale" && members == &[("amount".into(), "Int".into())])));
    let (_, bad) = errors(
        &code
            .replace("amount of Int", "amount of Bool")
            .replace("amount: 42", "amount: true"),
    );
    assert!(proposals(&bad[0]).is_empty(), "{bad:?}");
}

#[test]
fn types_and_constructors_never_use_value_bindings_as_spelling_candidates() {
    let (_, types) = errors(
        "type Sale has\n  amount of Int\ndef read(value of Slae) ret Int =\n  return value.amount\n",
    );
    assert_eq!(
        types[0].explanation.as_ref().unwrap().reason,
        Reason::UnknownType
    );
    assert_eq!(proposals(&types[0]), ["Sale"]);
    let (_, constructors) = errors(
        "type Phase is either\n  Ready\n  or Closed\ndef main() ret Phase =\n  return Rady\n",
    );
    assert_eq!(proposals(&constructors[0]), ["Ready"]);
    let (_, qualified) = errors(
        "type Phase is either\n  Ready\n  or Closed\ndef main() ret Phase =\n  return Phase.Rady\n",
    );
    assert_eq!(proposals(&qualified[0]), ["Phase.Ready"]);
    let (_, names) = errors("def main() ret Int =\n  let sale be 42\n  return call slae()\n");
    assert!(proposals(&names[0]).is_empty());
}

#[test]
fn ambiguity_qualification_is_checked_against_the_expected_nominal_type() {
    let (_, ds) = errors(
        "type First is either\n  Ready\ntype Second is either\n  Ready\ndef main() ret First =\n  return Ready\n",
    );
    assert_eq!(
        ds[0].explanation.as_ref().unwrap().reason,
        Reason::AmbiguousConstructor
    );
    assert_eq!(proposals(&ds[0]), ["First.Ready"]);
}

#[test]
fn an_independent_function_error_does_not_weaken_a_checked_proposal() {
    let (_, ds) = errors(
        "def broken() ret Int =\n  return true\ndef read(value of Int) ret Int =\n  return vlaue\n",
    );
    let name = ds
        .iter()
        .find(|d| {
            d.explanation
                .as_ref()
                .is_some_and(|e| e.reason == Reason::UnknownBinding)
        })
        .unwrap();
    assert_eq!(
        name.explanation.as_ref().unwrap().proposals[0].validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked))
    );
    assert!(
        ds.iter()
            .filter_map(|d| d.explanation.as_ref())
            .map(|e| e.assistance_work)
            .sum::<usize>()
            <= 50_000
    );
}

#[test]
fn the_reason_catalog_has_unique_ids_and_enforces_declared_evidence() {
    let mut names = std::collections::BTreeSet::new();
    let evidence_free = [
        Reason::LibraryFailure,
        Reason::TestAssertionFalse,
        Reason::TestRuleViolation,
        Reason::TestConcerns,
    ];
    for reason in Reason::ALL {
        assert!(names.insert(reason.id()));
        let required = !reason.definition().required.is_empty();
        assert_eq!(!required, evidence_free.contains(reason));
        assert_eq!(
            rava_source::diagnostic::Explanation::new(*reason)
                .validate()
                .is_err(),
            required
        );
    }
}

#[test]
fn gaps_consider_accessible_fields_one_level_deep_and_keep_the_base_identity() {
    let code = "type Rate has\n  amount of Int\ndef multiply(value of Int, rate of Rate) ret Int =\n  return value times\n";
    let (_, diagnostics) = errors(code);
    let d = &diagnostics[0];
    assert_eq!(proposals(d)[0].trim(), "rate.amount");
    assert!(d.message.contains("`rate.amount`"), "{d:?}");
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Binding{name,value_type,..} if name == "rate" && value_type == "Rate")));
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Symbol{name,value_type,..} if name == "amount" && value_type.as_deref() == Some("Int"))));
    assert_eq!(
        e.proposals[0].validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked))
    );
}

#[test]
fn the_nearest_lexical_binding_precedes_outer_parameters() {
    let (_, diagnostics) = errors(
        "def read(value of Option of Int, fallback of Int) ret Int =\n  return when value\n    is present with item then\n      yield 2 times\n    is absent then\n      yield fallback\n",
    );
    let gap = diagnostics
        .iter()
        .find(|d| {
            d.explanation
                .as_ref()
                .is_some_and(|e| e.reason == Reason::MissingExpression)
        })
        .unwrap();
    assert_eq!(proposals(gap)[0].trim(), "item");
}

#[test]
fn declaration_and_value_shapes_preserve_their_distinct_evidence() {
    for (code, reason) in [
        (
            "type Box with any T has\n  value of T\ndef read(value of Box of (Int, Bool)) ret Int =\n  return 0\n",
            Reason::TypeArity,
        ),
        (
            "type Sale has\n  amount of Int\ndef main() ret Sale =\n  return Sale {}\n",
            Reason::MissingFields,
        ),
        (
            "type Sale has\n  amount of Int\ndef main() ret Sale =\n  return Sale { amount: 1, amount: 2 }\n",
            Reason::DuplicateField,
        ),
        (
            "type Choice is either\n  Count with Int\ndef main() ret Choice =\n  return Count\n",
            Reason::PayloadArity,
        ),
        (
            "def main() ret Int =\n  return (42).amount\n",
            Reason::NoFields,
        ),
        (
            "def read(left of Int, right of Int) ret Int =\n  return it\n",
            Reason::NoSubject,
        ),
        (
            "def main() ret Int =\n  let value be 42\n  return call value()\n",
            Reason::NotCallable,
        ),
    ] {
        let (_, ds) = errors(code);
        assert_eq!(
            ds[0].explanation.as_ref().map(|e| e.reason),
            Some(reason),
            "{ds:?}"
        );
    }
}

#[test]
fn generic_differences_use_the_declared_type_parameter_name() {
    let (_, ds) = errors("def same with any T(value of T) ret T =\n  return 42\n");
    assert!(ds[0].message.contains("returns T"), "{ds:?}");
    assert!(!ds[0].message.contains("parameter 0"));
    let (_, primitive) =
        errors("def main() ret String =\n  return call concatenate(left: \"a\", rihgt: \"b\")\n");
    assert!(
        primitive[0].explanation.as_ref().unwrap().facts.iter().any(
            |f| matches!(&f.value, FactValue::Signature { name, .. } if name == "concatenate")
        )
    );
}
