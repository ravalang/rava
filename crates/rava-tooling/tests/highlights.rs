use rava_tooling::{
    editor::document_highlights,
    workspace::{Analysis, Position, ToolingWorkspace, uri_from_path},
};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-highlights-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        uri_from_path(&path).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn pos(text: &str, byte: usize) -> Position {
    let prefix = &text[..byte];
    Position {
        line: prefix.bytes().filter(|b| *b == b'\n').count(),
        character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    }
}
fn analyze(text: &str) -> (Fixture, String, Arc<Analysis>) {
    let f = Fixture::new();
    let uri = f.file("main.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&uri, 1, text).unwrap();
    let a = w.analyze(&uri).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    (f, uri, a)
}
fn ranges(a: &Analysis, uri: &str, text: &str, byte: usize) -> Vec<std::ops::Range<usize>> {
    document_highlights(a, uri, pos(text, byte))
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let source = &a.sources[uri];
            let at = |p: &Value| {
                rava_tooling::workspace::byte_offset(source, Position::from_json(p).unwrap())
                    .unwrap()
            };
            at(&v["range"]["start"])..at(&v["range"]["end"])
        })
        .collect()
}
fn assert_group(a: &Analysis, uri: &str, text: &str, names: &[(&str, usize)]) {
    let mut expected = names
        .iter()
        .map(|(needle, length)| {
            let b = text.find(needle).unwrap();
            b..b + length
        })
        .collect::<Vec<_>>();
    expected.sort_by_key(|r| r.start);
    expected.dedup();
    for at in &expected {
        assert_eq!(
            ranges(a, uri, text, at.start),
            expected,
            "select {:?}",
            &text[at.clone()]
        );
        assert_eq!(
            ranges(a, uri, text, at.end),
            expected,
            "end of {:?}",
            &text[at.clone()]
        );
    }
}
#[test]
fn bindings_possessives_labels_and_shadowing_use_declaration_identity() {
    let text = "type Rate has\n  amount of Int\ndef charge(at rate of Rate) ret Int =\n  return rate's amount + rate.amount\ndef separate(at rate of Rate) ret Int =\n  return rate.amount\ndef shadow(rate of Int) ret Int =\n  return when true\n    is true then\n      let rate be 3\n      yield rate\n    is false then\n      yield rate\ndef main() ret Int =\n  return call charge(at: Rate {amount: 2})\n";
    let (_f, u, a) = analyze(text);
    assert_group(
        &a,
        &u,
        text,
        &[
            ("at rate of Rate) ret Int =\n  return rate's", 2),
            ("rate of Rate) ret Int =\n  return rate's", 4),
            ("rate's", 4),
            ("rate.amount\ndef separate", 4),
            ("at: Rate", 2),
        ],
    );
    assert_group(&a, &u, text, &[("rate of Int", 4), ("rate\ndef main", 4)]);
    assert_group(&a, &u, text, &[("rate be 3", 4), ("rate\n    is false", 4)]);
    assert_group(&a, &u, text, &[("charge(at rate", 6), ("charge(at:", 6)]);
}
#[test]
fn written_types_include_nested_annotations_construction_aliases_and_builtins() {
    let text = "type Sale has\n  amount of Int\nalias Invoice to Sale\ndef keep(in sale of Sale) ret Sale =\n  return sale\ndef many(in sales of List of Sale) ret List of Sale =\n  return sales\ndef billed(in sale of Invoice) ret Invoice =\n  return sale\ndef main() ret Int =\n  let sale as Sale be Sale {amount: 40}\n  let invoice as Invoice be Invoice {amount: 2}\n  let ignored be \"Sale sale Int\"\n  # Sale is a type; sale is a value.\n  return sale.amount + invoice.amount\n";
    let (_f, u, a) = analyze(text);
    let expected = text
        .match_indices("Sale")
        .filter(|(b, _)| *b < text.find("let ignored").unwrap())
        .map(|(b, _)| b..b + 4)
        .collect::<Vec<_>>();
    assert_eq!(ranges(&a, &u, text, text.find("Sale").unwrap()), expected);
    let expected = text
        .match_indices("Invoice")
        .map(|(b, _)| b..b + 7)
        .collect::<Vec<_>>();
    for r in &expected {
        assert_eq!(ranges(&a, &u, text, r.start), expected);
    }
    let expected = text
        .match_indices("Int")
        .filter(|(b, _)| *b < text.find("let ignored").unwrap())
        .map(|(b, _)| b..b + 3)
        .collect::<Vec<_>>();
    assert_eq!(ranges(&a, &u, text, text.find("Int").unwrap()), expected);
    assert!(ranges(&a, &u, text, text.find("Sale sale").unwrap()).is_empty());
    assert!(ranges(&a, &u, text, text.find("Sale is").unwrap()).is_empty());
    assert!(ranges(&a, &u, text, text.find("return sale").unwrap()).is_empty());
}
#[test]
fn generic_parameters_are_scoped_and_retain_declaration_identity_after_instantiation() {
    let text = "type Box with any Item has\n  value of Item\ndef keep with any Item(in item of Item) ret Item =\n  return item\ndef other with any Item(in item of Item) ret Item =\n  return item\ndef main() ret Int =\n  let box be Box {value: call keep(in: 4)}\n  return box.value\n";
    let (_f, u, a) = analyze(text);
    assert_group(&a, &u, text, &[("Item has", 4), ("Item\ndef keep", 4)]);
    assert_group(
        &a,
        &u,
        text,
        &[
            (
                "Item(in item of Item) ret Item =\n  return item\ndef other",
                4,
            ),
            ("Item) ret Item =\n  return item\ndef other", 4),
            ("Item =\n  return item\ndef other", 4),
        ],
    );
}
#[test]
fn fields_and_constructors_with_equal_spellings_stay_separate() {
    let text = "type Sale has\n  amount of Int\ntype Refund has\n  amount of Int\ntype First is either\n  Ready\n  or Waiting\ntype Second is either\n  Ready\n  or Waiting\ndef check(in state of First) ret Int =\n  return when state\n    is First.Ready then\n      yield 1\n    is First.Waiting then\n      yield 0\ndef main() ret Int =\n  let sale be Sale {amount: 1}\n  let refund be Refund {amount: 2}\n  let second be Second.Ready\n  return sale.amount + refund.amount + call check(in: First.Ready)\n";
    let (_f, u, a) = analyze(text);
    assert_group(
        &a,
        &u,
        text,
        &[
            ("amount of Int\ntype Refund", 6),
            ("amount: 1", 6),
            ("amount + refund", 6),
        ],
    );
    assert_group(
        &a,
        &u,
        text,
        &[
            ("Ready\n  or Waiting\ntype Second", 5),
            ("Ready then", 5),
            ("Ready)\n", 5),
        ],
    );
}
#[test]
fn utf16_crlf_interpolation_and_current_revision_lifecycle() {
    let text = "def main() ret String =\r\n  let rate be \"ok\"\r\n  return call render html(value: html\"\"\"<p>😀 ${rate} rate</p>\"\"\")\r\n";
    let f = Fixture::new();
    let u = f.file("main.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&u, 1, text).unwrap();
    let a = w.analyze(&u).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    assert_group(&a, &u, text, &[("rate be", 4), ("rate}", 4)]);
    assert!(ranges(&a, &u, text, text.find("rate</p>").unwrap()).is_empty());
    let broken = text.replace("ret String", "ret Int");
    w.change(&u, 2, &broken).unwrap();
    let bad = w.analyze(&u).unwrap();
    assert!(!bad.successful);
    assert_eq!(
        document_highlights(&bad, &u, pos(&broken, broken.find("rate").unwrap())),
        serde_json::json!([])
    );
    let moved = format!("# moved\r\n{text}");
    w.change(&u, 3, &moved).unwrap();
    let a = w.analyze(&u).unwrap();
    assert_group(&a, &u, &moved, &[("rate be", 4), ("rate}", 4)]);
    w.close(&u).unwrap();
    let a = w.analyze(&u).unwrap();
    assert_group(&a, &u, text, &[("rate be", 4), ("rate}", 4)]);
}
#[test]
fn imports_keep_definition_identity_and_results_in_requested_document() {
    let f = Fixture::new();
    f.file("rava.toml","[project]\nname = \"highlights\"\nlanguage = \"0.0.1\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n[grants]\n[modules]\nApp = \"app.rava\"\nLibrary = \"library.rava\"\n");
    f.file("library.rava","domain Library\npublic type Sale has\n  amount of Int\npublic def keep(in sale of Sale) ret Sale =\n  return sale\n");
    let text = "domain App\nimport Library as L\ndef copy(in sale of L.Sale) ret L.Sale =\n  return call L.keep(in: sale)\ndef main() ret Int =\n  let sale be call copy(in: L.Sale {amount: 2})\n  return sale.amount\n";
    let u = f.file("app.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&u, 1, text).unwrap();
    let a = w.analyze(&u).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    assert_group(
        &a,
        &u,
        text,
        &[("Sale) ret", 4), ("Sale =", 4), ("Sale {", 4)],
    );
}
#[test]
fn narrative_rules_group_declarations_and_checks() {
    let text =
        "rule positive for Int =\n  it > 0\ndef main() ret Bool =\n  return 2 satisfies positive\n";
    let (_f, u, a) = analyze(text);
    assert_group(&a, &u, text, &[("positive for", 8), ("positive\n", 8)]);
}

#[test]
fn multiword_names_preserve_source_spacing_and_builtin_slots_are_distinct() {
    let text = "def add   tax(rate of Int) ret Int =\n  return rate\ndef main() ret Int =\n  let one be call as number(value: 1)\n  let two be call as number(value: 2)\n  return call add  tax(rate: 2)\n";
    let (_f, u, a) = analyze(text);
    assert_group(&a, &u, text, &[("add   tax", 9), ("add  tax", 8)]);
    assert_group(&a, &u, text, &[("value: 1", 5), ("value: 2", 5)]);
}

#[test]
fn sentence_vocabulary_uses_the_resolved_noun_and_members_declarations() {
    let text = include_str!("../../../examples/native/narrative-team.rava");
    let (_f, u, a) = analyze(text);
    assert_group(&a, &u, text, &[("team names", 4), ("team must", 4)]);
    assert_group(
        &a,
        &u,
        text,
        &[("administrators of", 14), ("administrators\n", 14)],
    );
    let declaration = text.find("valid team must").unwrap();
    let reference = text.find("valid team\n").unwrap();
    let expected = vec![declaration..declaration + 10, reference..reference + 10];
    assert_eq!(ranges(&a, &u, text, declaration), expected);
    assert_eq!(ranges(&a, &u, text, reference), expected);
    // At the end of the declaration's `team`, the narrower noun wins.
}

#[test]
fn function_value_labels_and_builtin_fields_follow_their_owner() {
    let text = "def main() ret Int =\n  let first be function(value of Int) ret Int =\n    return value\n  let second be function(value of Int) ret Int =\n    return value\n  let a be call first(value: 1)\n  let b be call first(value: 2)\n  let c be call second(value: 3)\n  let pair be (a, b)\n  let another be (b, c)\n  return pair.left + another.left\n";
    let (_f, u, a) = analyze(text);
    assert_group(&a, &u, text, &[("value: 1", 5), ("value: 2", 5)]);
    assert_group(&a, &u, text, &[("left +", 4), ("left\n", 4)]);
}
