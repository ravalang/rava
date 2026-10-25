use rava_core::{Operation, RecordId, Type};
use rava_source::{SourceLimit, SourceStore};
fn compile(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("records.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
fn error(text: &str) -> &'static str {
    compile(text).unwrap_err()[0].code
}
const ITEM: &str = "type Item has\n  value of Int\n  and name of String\n";
fn body(value: &str) -> String {
    format!("{ITEM}def main() ret Item =\n  return {value}\n")
}
#[test]
fn constructor_keeps_written_evaluation_order_and_declared_layout() {
    let p = compile(&body("Item { name: \"second\", value: 42 }")).unwrap();
    let f = &p.functions()[0];
    let i = &f.blocks[0].instructions;
    assert!(matches!(i[0].operation, Operation::String(_)));
    assert!(matches!(i[1].operation, Operation::Integer { .. }));
    let Operation::ConstructRecord { record, fields } = &i[2].operation else {
        panic!("record expected")
    };
    assert_eq!(*record, RecordId(0));
    assert_eq!(fields, &[i[1].destination, i[0].destination]);
    assert_eq!(p.type_name(f.result_type), "Item");
}
#[test]
fn missing_duplicate_unknown_and_mistyped_fields_are_errors() {
    for value in [
        "Item {}",
        "Item { value: 42 }",
        "Item { value: 42, name: \"x\", value: 0 }",
        "Item { value: 42, name: \"x\", extra: true }",
        "Item { value: true, name: \"x\" }",
    ] {
        assert_eq!(error(&body(value)), "E_TYPE", "{value}");
    }
}
#[test]
fn nominal_types_remain_distinct() {
    let s = "type First has\n  value of Int\ntype Second has\n  value of Int\ndef main() ret First =\n  return Second { value: 42 }\n";
    let errors = compile(s).unwrap_err();
    assert_eq!(errors[0].code, "E_TYPE");
    assert_eq!(
        errors[0].message.as_ref(),
        "`main` returns First. This expression is Second."
    );
    let facts = &errors[0].explanation.as_ref().unwrap().facts;
    assert!(facts.iter().any(|f| matches!(&f.value, rava_source::diagnostic::FactValue::ExpectedType { value, .. } if value == "First")));
    assert!(
        facts
            .iter()
            .any(|f| f.value == rava_source::diagnostic::FactValue::ActualType("Second".into()))
    );
}
#[test]
fn forward_and_recursive_signatures_resolve() {
    let source = "type Parent has\n  child of Child\ntype Child has\n  value of Int\ndef main() ret Parent =\n  return Parent { child: Child { value: 42 } }\n";
    let p = compile(source).unwrap();
    let parent = p
        .records()
        .iter()
        .find(|record| record.name == "Parent")
        .unwrap();
    let child = parent
        .fields
        .iter()
        .find(|field| field.name == "child")
        .unwrap();
    let Type::Record(child_id) = child.ty else {
        panic!("Parent.child must resolve to a record");
    };
    assert_eq!(p.records()[child_id.0].name, "Child");
    assert!(compile("type Node has\n  child of Node\ndef identity(value of Node) ret Node =\n  return value\n").is_ok());
    assert!(compile("type Left has\n  right of Right\ntype Right has\n  left of Left\n").is_ok());
}
#[test]
fn declaration_errors_are_source_diagnostics() {
    for (source, code) in [
        ("type Item has\n  value of Missing\n", "E_TYPE"),
        (
            "type Item has\n  value of Int\n  and value of Int\n",
            "E_TYPE",
        ),
        ("type Int has\n  value of Int\n", "E_SCOPE"),
        (
            "type Item has\n  value of Int\ntype Item has\n  other of Int\n",
            "E_SCOPE",
        ),
    ] {
        assert_eq!(error(source), code);
    }
    assert_eq!(
        error("def bad(value of Missing) ret Int =\n  return 1\n"),
        "E_TYPE"
    );
}
#[test]
fn projection_spellings_resolve_to_the_same_field() {
    for expr in [
        "item.value",
        "item's value",
        "its value",
        "their value",
        "(item).value",
    ] {
        let p = compile(&format!(
            "{ITEM}def read(item of Item) ret Int =\n  return {expr}\n"
        ))
        .unwrap();
        assert!(
            p.functions()[0].blocks[0]
                .instructions
                .iter()
                .any(|i| matches!(
                    i.operation,
                    Operation::ProjectField {
                        record: RecordId(0),
                        field: 0,
                        ..
                    }
                )),
            "{expr}"
        );
    }
    assert!(
        compile(&format!(
            "{ITEM}def read(item of Item) ret Int =\n  return item.value * 2 + 1\n"
        ))
        .is_ok()
    );
}
#[test]
fn projection_errors_use_the_field_source_span() {
    let text = format!("{ITEM}def read(item of Item) ret Int =\n  return item's missing\n");
    let source = SourceStore::default()
        .add("é.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    assert_eq!(errors[0].code, "E_TYPE");
    assert_eq!(errors[0].rule, Some("R044"));
    assert_eq!(source.slice(errors[0].labels[0].span).unwrap(), "missing");
    assert_eq!(
        error("def bad() ret Int =\n  return true.value\n"),
        "E_TYPE"
    );
}
#[test]
fn record_equality_and_ordering_have_distinct_contracts() {
    assert!(
        compile(&format!(
            "{ITEM}def same(left of Item, right of Item) ret Bool =\n  return left == right\n"
        ))
        .is_ok()
    );
    assert_eq!(
        error(&format!(
            "{ITEM}def before(left of Item, right of Item) ret Bool =\n  return left < right\n"
        )),
        "E_TYPE"
    );
}
#[test]
fn field_pattern_covers_record_and_binds_guard_values() {
    let source = format!(
        "{ITEM}def read(item of Item) ret Int =\n  return when item\n    has fields (value as n) where n > 0 then\n      yield n\n    has fields (value as n, name as label) then\n      yield n\n"
    );
    assert!(compile(&source).is_ok());
    let missing = source.replace(
        "    has fields (value as n, name as label) then\n      yield n\n",
        "",
    );
    assert_eq!(error(&missing), "E_EXHAUSTIVE");
}
#[test]
fn field_pattern_scope_duplicates_and_coverage() {
    let template = |pat: &str, statement: &str| {
        format!(
            "{ITEM}def read(item of Item) ret Int =\n  return when item\n    {pat} then\n      {statement}\n"
        )
    };
    for (pat, statement, code) in [
        ("has fields (value as n, value as m)", "yield n", "E_TYPE"),
        ("has fields (value as n, name as n)", "yield 1", "E_SCOPE"),
        ("has fields (missing as n)", "yield 1", "E_TYPE"),
        (
            "has fields (value as n)",
            "let n be 2\n      yield n",
            "E_SCOPE",
        ),
    ] {
        assert_eq!(error(&template(pat, statement)), code);
    }
    let good = template("has fields (value as n)", "yield n");
    assert_eq!(
        error(&(good + "    otherwise\n      yield 0\n")),
        "E_UNREACHABLE"
    );
    assert_eq!(
        error(
            "def bad() ret Int =\n  return when 42\n    has fields (value as n) then\n      yield n\n"
        ),
        "E_TYPE"
    );
}
#[test]
fn record_state_and_nested_returns_verify_allocation_lifetimes() {
    assert!(compile(include_str!("../../../examples/native/record-counter.rava")).is_ok());
    let source = format!(
        "{ITEM}def use(item of Item) ret Item =\n  return repeat with state be item\n    when state.value <= 0\n      is true then\n        finish with state\n      is false then\n        next with Item {{ value: state.value - 1, name: state.name }}\n"
    );
    assert!(compile(&source).is_ok());
}
#[test]
fn unknown_record_field_conformance_case_is_checked() {
    let source = include_str!(
        "../../../docs/spec/v0.1/conformance/static-negative/unknown-record-field.rava"
    );
    assert_eq!(error(source), "E_TYPE");
}

#[test]
fn annotations_resolve_even_when_initialization_returns_early() {
    let text = "def main() ret Int =\n  let value as Missing be when true\n    is anything then\n      return 42\n";
    assert_eq!(error(text), "E_TYPE");
}

#[test]
fn nested_record_fields_preserve_written_order_with_binary_values() {
    let text = "type Inner has\n  left of Int\n  and right of Int\ntype Outer has\n  first of Inner\n  and last of Int\ndef main() ret Outer =\n  return Outer {last: 90, first: Inner {right: 20 plus 2, left: 10 plus 1}}\n";
    let program = compile(text).unwrap();
    let main = program
        .functions()
        .iter()
        .find(|f| f.name == "main")
        .unwrap();
    let instructions = &main.blocks[0].instructions;
    let literals: Vec<_> = instructions
        .iter()
        .filter_map(|i| match &i.operation {
            Operation::Integer { digits, .. } => Some(digits.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(literals, ["90", "20", "2", "10", "1"]);
    let constructions: Vec<_> = instructions
        .iter()
        .filter_map(|i| match &i.operation {
            Operation::ConstructRecord { record, fields } => Some((record, fields, i.destination)),
            _ => None,
        })
        .collect();
    assert_eq!(constructions.len(), 2);
    assert_eq!(program.records()[constructions[0].0.0].name, "Inner");
    assert_eq!(program.records()[constructions[1].0.0].name, "Outer");
    assert_eq!(
        constructions[1].1,
        &[constructions[0].2, instructions[0].destination]
    );
}

#[test]
fn record_diagnostics_keep_written_precedence_and_original_spans() {
    use rava_source::diagnostic::Reason;
    let cases = [
        (
            "Item {extra: missing, value: 1}",
            "E_TYPE",
            "extra",
            Reason::UnknownField,
        ),
        (
            "Item {value: 1, value: missing}",
            "E_TYPE",
            "value: missing",
            Reason::DuplicateField,
        ),
        (
            "Item {value: missing}",
            "E_SCOPE",
            "missing",
            Reason::UnknownBinding,
        ),
        (
            "Item {value: true, extra: missing}",
            "E_TYPE",
            "true",
            Reason::TypeMismatch,
        ),
    ];
    for (expression, code, marker, reason) in cases {
        // A multibyte prefix makes byte positions distinguishable from columns.
        let text = format!("# café 🌱\n{}", body(expression));
        let diagnostics = compile(&text).unwrap_err();
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.code, code, "{expression}: {diagnostic:?}");
        assert_eq!(
            diagnostic.explanation.as_ref().unwrap().reason,
            reason,
            "{expression}: {diagnostic:?}"
        );
        let label = diagnostic.labels.iter().find(|l| l.primary).unwrap();
        let start = text.find(marker).unwrap();
        let length = if marker == "value: missing" {
            "value".len()
        } else {
            marker.len()
        };
        assert_eq!(
            label.span.range(),
            start..start + length,
            "{expression}: {diagnostic:?}"
        );
    }
}

#[test]
fn nested_generic_records_and_alias_constructors_keep_inference() {
    let text = "type Box with any T has\n  value of T\nalias IntBox to Box of (Int)\ntype Envelope with any T has\n  item of Box of (T)\ndef main() ret Envelope of (Int) =\n  return Envelope {item: IntBox {value: 40 plus 2}}\n";
    assert!(compile(text).is_ok(), "{:?}", compile(text).err());
    let bad = text.replace("40 plus 2", "true");
    let diagnostics = compile(&bad).unwrap_err();
    assert_eq!(diagnostics[0].code, "E_TYPE");
    let at = bad.find("true").unwrap();
    assert_eq!(
        diagnostics[0]
            .labels
            .iter()
            .find(|l| l.primary)
            .unwrap()
            .span
            .range(),
        at..at + 4
    );
}

#[test]
fn retained_nested_record_construction_reaches_verified_core() {
    // Retained 64-constructor input, with its original bytes and ordinary test
    // worker stack. CLI caller qualification is recorded separately.
    let source = SourceStore::default()
        .add(
            "record-depth-64.rava",
            include_bytes!("fixtures/record-depth-64.rava"),
            SourceLimit::default(),
        )
        .unwrap();
    let parsed = rava_syntax::parse_recovering(&source);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let complete = parsed.complete().unwrap().clone();
    assert_eq!(complete.module().records.len(), 64);
    rava_compiler::compile_parsed(&source, complete).unwrap();
    rava_compiler::compile(&source).unwrap();
}
