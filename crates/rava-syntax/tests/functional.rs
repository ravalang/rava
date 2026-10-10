use rava_source::{SourceLimit, SourceStore};
use rava_syntax::{ExprKind, Statement, Type, parse};
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("functional.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
#[test]
fn canonical_functional_examples_parse() {
    for path in [
        "05-higher-order-search.rava",
        "06-recursive-tree.rava",
        "13-closure-subject.rava",
        "02-outcome-pipeline.rava",
        "03-recovery-is-data.rava",
    ] {
        let text =
            std::fs::read_to_string(format!("../../docs/spec/v0.1/examples/{path}")).unwrap();
        let parsed = parse(&source(&text));
        assert!(parsed.is_ok(), "{path}: {:?}", parsed.err());
    }
}
#[test]
fn nested_generic_function_types_have_separate_effect_sets() {
    let parsed=parse(&source("def apply with any Item(for value of Item, using operation of Function(item of Item) ret (Item) requires [Console]) ret Item requires [Console] where Item supports equality =\n  return call operation(item: value)\n")).unwrap();
    let f = &parsed.functions[0];
    assert_eq!(f.generics[0].name, "Item");
    assert_eq!(f.constraints.len(), 1);
    assert_eq!(f.effects, ["Console"]);
    let Type::Function(ty) = &f.parameters[1].ty else {
        panic!()
    };
    assert_eq!(ty.effects, ["Console"]);
}
#[test]
fn aliases_nested_pairs_and_list_patterns_parse() {
    let text = "alias Count to Int\ntype Box with any Item has\n  value of Item\ndef first(value of List of (Pair of Count and Bool)) ret Option of Count =\n  when value\n    is empty then\n      return absent\n    has first as head and rest as tail then\n      when head\n        is (amount, flag) then\n          return present with amount\n";
    let module = parse(&source(text)).unwrap();
    assert_eq!(module.aliases.len(), 1);
    assert_eq!(module.records[0].generics.len(), 1);
}
#[test]
fn foreach_keeps_index_and_position_bindings() {
    for (clause, position) in [("with index offset", false), ("at position ordinal", true)] {
        let m = parse(&source(&format!(
            "def main() ret Unit =\n  for each element {clause} in [1,2,3]\n    skip\n  return ()\n"
        )))
        .unwrap();
        let Statement::ForEach(f) = &m.functions[0].statements[0] else {
            panic!()
        };
        assert_eq!(f.index.as_ref().unwrap().2, position);
    }
}
#[test]
fn propagation_is_postfix_and_requires_explicit_repetition() {
    let m = parse(&source(
        "def main() ret Outcome of Int because String =\n  return perfect with (1 / 2)? + 1\n",
    ))
    .unwrap();
    assert!(matches!(m.functions[0].statements[0], Statement::Return(_)));
    assert!(parse(&source("def main() ret Int =\n  return result??\n")).is_err());
}
#[test]
fn closure_body_and_function_references_are_distinct() {
    let m=parse(&source("def make() ret Function(value of Int) ret (Int) requires [] =\n  let result be function(value of Int) ret Int =\n    return it\n  return function result\n")).unwrap();
    let Statement::Let { value, .. } = &m.functions[0].statements[0] else {
        panic!()
    };
    assert!(matches!(value.kind, ExprKind::Lambda(_)));
}
