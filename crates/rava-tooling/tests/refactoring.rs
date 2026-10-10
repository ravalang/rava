use rava_tooling::{
    refactoring,
    workspace::{Analysis, Position, ToolingWorkspace, byte_offset, path_from_uri, uri_from_path},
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
        let root = std::env::temp_dir().join(format!(
            "rava-rename-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        uri_from_path(&path).unwrap()
    }
    fn standalone(&self, text: &str) -> (String, ToolingWorkspace, Arc<Analysis>) {
        let uri = self.file("source.rava", text);
        let mut w = ToolingWorkspace::default();
        w.open(&uri, 7, text).unwrap();
        let a = w.analyze(&uri).unwrap();
        assert!(a.successful, "{:?}", a.diagnostics);
        (uri, w, a)
    }
    fn package(&self, model: &str, app: &str) -> (String, String, ToolingWorkspace, Arc<Analysis>) {
        self.file("rava.toml","[project]\nname='rename'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n");
        let model_uri = self.file("model.rava", model);
        let uri = self.file("app.rava", app);
        let mut w = ToolingWorkspace::default();
        w.open(&uri, 7, app).unwrap();
        let a = w.analyze(&uri).unwrap();
        assert!(a.successful, "{:?}", a.diagnostics);
        (uri, model_uri, w, a)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn pos(text: &str, needle: &str) -> Position {
    let byte = text.find(needle).unwrap();
    let prefix = &text[..byte];
    Position {
        line: prefix.bytes().filter(|b| *b == b'\n').count(),
        character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    }
}
fn applied(w: &mut ToolingWorkspace, edits: &Value) -> Vec<(String, String)> {
    let mut outputs = Vec::new();
    for doc in edits["documentChanges"].as_array().unwrap() {
        let uri = doc["textDocument"]["uri"].as_str().unwrap();
        let source = w.source(uri).unwrap();
        let mut text = source.text().to_owned();
        for edit in doc["edits"].as_array().unwrap().iter().rev() {
            let start = byte_offset(
                &source,
                Position::from_json(&edit["range"]["start"]).unwrap(),
            )
            .unwrap();
            let end =
                byte_offset(&source, Position::from_json(&edit["range"]["end"]).unwrap()).unwrap();
            text.replace_range(start..end, edit["newText"].as_str().unwrap());
        }
        if let Some(d) = w.documents().get(uri) {
            w.change(uri, d.version + 1, &text).unwrap();
        } else {
            w.open(uri, 1, &text).unwrap();
        }
        outputs.push((uri.into(), text));
    }
    outputs
}

#[test]
fn selected_key_and_type_references_rename_in_all_clause_placements() {
    for placement in ["inline", "standalone", "grouped"] {
        let clause = match placement {
            "inline" => "  supports order using function day key\n",
            "standalone" => "Day supports order using function day key\n",
            _ => "for Day\n  supports order using function day key\n",
        };
        let text = format!(
            "closed type Day has\n  ordinal of Int\n{clause}def day key(from day of Day) ret Int =\n  return day's ordinal\ndef main() ret Bool =\n  let first be Day {{ordinal: 1}}\n  let second be Day {{ordinal: 2}}\n  return first == second\n"
        );
        let f = Fixture::new();
        let (uri, mut w, a) = f.standalone(&text);
        let key = pos(&text, "day key");
        let refs = refactoring::references(&a, &uri, key, true).unwrap();
        assert_eq!(refs.as_array().unwrap().len(), 2, "{placement}: {refs}");
        assert_eq!(
            refactoring::references(&a, &uri, key, false)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let prepare = refactoring::prepare_rename(&w, &a, &uri, key).unwrap();
        assert_eq!(prepare["placeholder"], "day key");
        let change = refactoring::rename(&mut w, &a, &uri, key, "calendar key").unwrap();
        assert_eq!(change["documentChanges"][0]["textDocument"]["version"], 7);
        let values = applied(&mut w, &change);
        assert_eq!(values[0].1.matches("calendar key").count(), 2);
        assert!(w.analyze(&uri).unwrap().successful);
        let a = w.analyze(&uri).unwrap();
        let current = w.source(&uri).unwrap();
        let change = refactoring::rename(
            &mut w,
            &a,
            &uri,
            pos(current.text(), "Day has"),
            "CalendarDay",
        )
        .unwrap();
        let values = applied(&mut w, &change);
        assert!(values[0].1.contains("of CalendarDay"));
        assert!(w.analyze(&uri).unwrap().successful);
        assert_eq!(
            std::fs::read_to_string(path_from_uri(&uri).unwrap()).unwrap(),
            text
        );
    }
}
#[test]
fn unopened_package_modules_qualified_calls_aliases_and_private_keys() {
    let f = Fixture::new();
    let model = "domain Model\npublic closed type Day has\n  ordinal of Int\n  supports order using function day key\npublic alias Date to Day\ndef day key(from day of Day) ret Int =\n  return day's ordinal\npublic def make(from value of Int) ret Date =\n  return Day {ordinal: value}\n";
    let app = "domain App\nimport Model as M\ndef main() ret Bool =\n  let first as M.Date be call M.make(from: 1)\n  return first == call M.make(from: 2)\n";
    let (uri, model_uri, mut w, a) = f.package(model, app);
    let refs = refactoring::references(&a, &uri, pos(app, "make(from: 1"), true).unwrap();
    assert_eq!(refs.as_array().unwrap().len(), 3, "{refs}");
    let change =
        refactoring::rename(&mut w, &a, &uri, pos(app, "make(from: 1"), "make day").unwrap();
    assert_eq!(change["documentChanges"].as_array().unwrap().len(), 2);
    assert!(
        change["documentChanges"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |d| d["textDocument"]["uri"] == model_uri && d["textDocument"]["version"].is_null()
            )
    );
    let values = applied(&mut w, &change);
    assert!(
        values
            .iter()
            .any(|(_, text)| text.contains("M.make day(from:"))
    );
    assert!(w.analyze(&uri).unwrap().successful);
    let a = w.analyze(&uri).unwrap();
    let source = w.source(&model_uri).unwrap();
    let change = refactoring::rename(
        &mut w,
        &a,
        &model_uri,
        pos(source.text(), "day key"),
        "ordinal key",
    )
    .unwrap();
    applied(&mut w, &change);
    assert!(w.analyze(&uri).unwrap().successful);
    let a = w.analyze(&uri).unwrap();
    let source = w.source(&uri).unwrap();
    let change =
        refactoring::rename(&mut w, &a, &uri, pos(source.text(), "Date be"), "PublicDay").unwrap();
    let values = applied(&mut w, &change);
    assert!(values.iter().any(|(_, text)| text.contains("M.PublicDay")));
    assert!(w.analyze(&uri).unwrap().successful);
}
#[test]
fn quoted_names_and_unicode_crlf_keep_exact_spelling_and_positions() {
    let text = "# 🌱 é\r\ndef `day key`(from value of Int) ret Int =\r\n  return value\r\ndef main() ret Int =\r\n  return call `day key`(from: 2)\r\n";
    let f = Fixture::new();
    let (uri, mut w, a) = f.standalone(text);
    let change =
        refactoring::rename(&mut w, &a, &uri, pos(text, "day key`(from: 2"), "date key").unwrap();
    let values = applied(&mut w, &change);
    assert_eq!(values[0].1.matches("`date key`").count(), 2);
    assert_eq!(values[0].1.matches("\r\n").count(), 5);
    assert!(values[0].1.contains("🌱 é"));
    assert!(w.analyze(&uri).unwrap().successful);
}
#[test]
fn shadowed_names_stay_separate_and_rename_rejects_capture_and_collision() {
    let text = "def first(value of Int) ret Int =\n  return value\ndef second(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  let rate be 1\n  let tax be 2\n  return rate + tax\n";
    let f = Fixture::new();
    let (uri, mut w, a) = f.standalone(text);
    let refs = refactoring::references(&a, &uri, pos(text, "value of Int"), true).unwrap();
    assert_eq!(refs.as_array().unwrap().len(), 2, "{refs}");
    let edits = refactoring::rename(&mut w, &a, &uri, pos(text, "rate be"), "amount").unwrap();
    let values = applied(&mut w, &edits);
    assert!(values[0].1.contains("return amount + tax"));
    let a = w.analyze(&uri).unwrap();
    let source = w.source(&uri).unwrap();
    assert!(refactoring::rename(&mut w, &a, &uri, pos(source.text(), "amount be"), "tax").is_err());
    assert!(
        refactoring::rename(
            &mut w,
            &a,
            &uri,
            pos(source.text(), "first(value"),
            "second"
        )
        .is_err()
    );
}
#[test]
fn generic_type_parameters_and_same_spelling_records_preserve_identity() {
    let text = "type Box with any T has\n  value of T\ndef identity with any T(value of T) ret T =\n  return value\ndef main() ret Int =\n  return call identity(value: 2)\n";
    let f = Fixture::new();
    let (uri, mut w, a) = f.standalone(text);
    let change = refactoring::rename(&mut w, &a, &uri, pos(text, "T(value"), "Item").unwrap();
    let values = applied(&mut w, &change);
    assert!(values[0].1.contains("type Box with any T"));
    assert!(
        values[0]
            .1
            .contains("with any Item(value of Item) ret Item")
    );
    assert!(w.analyze(&uri).unwrap().successful);
}
#[test]
fn stale_malformed_missing_sources_and_synthetic_subjects_refuse_edits() {
    let f = Fixture::new();
    let text = "def main() ret Int =\n  let rate be 2\n  return rate\n";
    let (uri, mut w, a) = f.standalone(text);
    w.change(&uri, 8, &text.replace("rate be 2", "rate be 3"))
        .unwrap();
    assert!(refactoring::rename(&mut w, &a, &uri, pos(text, "rate be"), "amount").is_err());
    w.change(&uri, 9, "def main() ret Int =\n  return\n")
        .unwrap();
    let invalid = w.analyze(&uri).unwrap();
    assert!(refactoring::prepare_rename(&w, &invalid, &uri, Position::default()).is_err());
    let uri = f.file("synthetic.rava", "def main() ret Int =\n  return 2\n");
    let a = w.analyze(&uri).unwrap();
    assert!(
        refactoring::prepare_rename(
            &w,
            &a,
            &uri,
            Position {
                line: 1,
                character: 9
            }
        )
        .unwrap()
        .is_null()
    );
    std::fs::remove_file(path_from_uri(&uri).unwrap()).unwrap();
    assert!(refactoring::rename(&mut w, &a, &uri, Position::default(), "other").is_err());

    let text = "rule valid for Int =\n  it > 0 and is equal to 7\n";
    let uri = f.file("continued.rava", text);
    let a = w.analyze(&uri).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    let start = text.find("is equal to").unwrap();
    assert!(a.facts.iter().any(|fact| {
        fact.kind == "reference"
            && fact.location.uri == uri
            && fact.location.bytes == (start..start)
    }));
    for needle in ["is equal to", "equal to", "to 7"] {
        let at = pos(text, needle);
        assert!(
            refactoring::references(&a, &uri, at, true)
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            refactoring::prepare_rename(&w, &a, &uri, at)
                .unwrap()
                .is_null()
        );
        assert!(refactoring::rename(&mut w, &a, &uri, at, "subject").is_err());
    }
}
#[test]
fn standard_declarations_reject_rename() {
    let f = Fixture::new();
    let root = f.0.join("stdlib");
    rava_stdlib::write_payload(&root).unwrap();
    let text = "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"abc\")\n";
    let uri = f.file("standard.rava", text);
    let mut w = ToolingWorkspace::with_standard_context(
        rava_compiler::standard::StandardContext::from_root(&root),
    );
    let a = w.analyze(&uri).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    assert!(refactoring::rename(&mut w, &a, &uri, pos(text, "grapheme count"), "count").is_err());
}

#[test]
fn candidate_typechecking_alone_is_insufficient_for_capture_avoidance() {
    let text = "def read(rate of Int) ret Int =\n  return when true\n    is true then\n      let tax be 3\n      yield rate + tax\n    is false then\n      yield rate\ndef main() ret Int =\n  return call read(rate: 5)\n";
    let f = Fixture::new();
    let (uri, mut w, a) = f.standalone(text);
    // Both programs typecheck; their source references bind differently.
    let captured = text.replace("tax", "rate");
    let other = f.file("captured.rava", &captured);
    assert!(w.analyze(&other).unwrap().successful);
    assert!(refactoring::rename(&mut w, &a, &uri, pos(text, "tax be"), "rate").is_err());
    assert_eq!(w.source(&uri).unwrap().text(), text);
}

#[test]
fn incomplete_occurrence_coverage_cannot_produce_partial_rename() {
    let text =
        "def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return call answer()\n";
    let f = Fixture::new();
    let (uri, mut w, a) = f.standalone(text);
    let mut incomplete = (*a).clone();
    incomplete.facts.retain(|fact| fact.kind != "call");
    assert!(
        refactoring::rename(
            &mut w,
            &incomplete,
            &uri,
            pos(text, "answer() ret"),
            "result"
        )
        .is_err()
    );
    let mut absent = (*a).clone();
    absent.sources.clear();
    assert!(
        refactoring::rename(&mut w, &absent, &uri, pos(text, "answer() ret"), "result").is_err()
    );
}

#[test]
fn qualified_alias_equal_to_type_preserves_the_import_qualifier() {
    let f = Fixture::new();
    let model = "domain Model\npublic type Day has\n  ordinal of Int\npublic def make() ret Day =\n  return Day {ordinal: 2}\n";
    let app = "domain App\nimport Model as Day\ndef inspect(value of Day.Day) ret Day.Day =\n  return value\ndef main() ret Int =\n  let day be call Day.make()\n  return day.ordinal\n";
    let (uri, _, mut w, a) = f.package(model, app);
    let position = pos(app, "Day) ret");
    let prepare = refactoring::prepare_rename(&w, &a, &uri, position).unwrap();
    assert_eq!(prepare["range"]["start"], position.json());
    let change = refactoring::rename(&mut w, &a, &uri, position, "CalendarDay").unwrap();
    let values = applied(&mut w, &change);
    let source = &values.iter().find(|(u, _)| u == &uri).unwrap().1;
    assert!(source.contains("import Model as Day"));
    assert_eq!(source.matches("Day.CalendarDay").count(), 2);
    assert!(w.analyze(&uri).unwrap().successful);
}
#[test]
fn type_and_case_with_the_same_name_keep_distinct_qualified_occurrences() {
    let f = Fixture::new();
    let model = "domain Model\npublic type Choice is either\n  Choice\n  or Other\npublic def make() ret Choice =\n  return Choice.Choice\n";
    let app =
        "domain App\nimport Model as M\ndef main() ret M.Choice =\n  return M.Choice.Choice\n";
    let (uri, _, mut w, a) = f.package(model, app);
    let position = pos(app, "Choice.Choice");
    // The middle path component names the type; the final component names its case.
    let change = refactoring::rename(&mut w, &a, &uri, position, "Decision").unwrap();
    let values = applied(&mut w, &change);
    assert!(
        values.iter().any(|(_, s)| s.contains("M.Decision.Choice")),
        "{values:?}"
    );
    assert!(values.iter().any(|(_, s)| s.contains("Decision.Choice")));
    let a = w.analyze(&uri).unwrap();
    let source = w.source(&uri).unwrap();
    let position = pos(source.text(), "Choice\n");
    let change = refactoring::rename(&mut w, &a, &uri, position, "Chosen").unwrap();
    let values = applied(&mut w, &change);
    assert!(values.iter().any(|(_, s)| s.contains("M.Decision.Chosen")));
    assert!(w.analyze(&uri).unwrap().successful);
}
#[test]
fn quoted_multiword_coverage_uses_the_whole_phrase() {
    let text = "type Box with any T has\n  value of T\ndef `with value`() ret Int =\n  return 2\ndef main() ret Int =\n  return call `with value`()\n";
    let f = Fixture::new();
    let (uri, mut w, a) = f.standalone(text);
    let change =
        refactoring::rename(&mut w, &a, &uri, pos(text, "with value`"), "boxed value").unwrap();
    let values = applied(&mut w, &change);
    assert_eq!(values[0].1.matches("`boxed value`").count(), 2);
    assert!(values[0].1.contains("with any T"));
    assert!(w.analyze(&uri).unwrap().successful);
}
