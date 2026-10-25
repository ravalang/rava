use rava_tooling::{
    editor,
    workspace::{Analysis, Position, ToolingWorkspace, uri_from_path},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-editor-{}-{}",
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
    fn manifest(&self) {
        self.file("rava.toml","[project]\nname = \"editor\"\nlanguage = \"0.0.1\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n[grants]\n[modules]\nApp = \"app.rava\"\nLibrary = \"library.rava\"\n");
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn position(text: &str, needle: &str) -> Position {
    let byte = text.find(needle).unwrap();
    let prefix = &text[..byte];
    Position {
        line: prefix.bytes().filter(|b| *b == b'\n').count(),
        character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    }
}
fn analyze(text: &str) -> (Fixture, String, std::sync::Arc<Analysis>) {
    let f = Fixture::new();
    let uri = f.file("test.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&uri, 1, text).unwrap();
    let a = w.analyze(&uri).unwrap();
    (f, uri, a)
}
fn marked(text: &str) -> (Fixture, String, std::sync::Arc<Analysis>, Position) {
    let p = position(text, "█");
    let (f, u, a) = analyze(&text.replace('█', ""));
    (f, u, a, p)
}
fn items(value: &Value) -> &[Value] {
    value
        .as_array()
        .or_else(|| value["items"].as_array())
        .unwrap()
}

#[test]
fn buffer_versions_precedence_and_close_disk_fallback() {
    let f = Fixture::new();
    let disk = "def main() ret Int =\n  return 1\n";
    let uri = f.file("buffer space.rava", disk);
    let mut w = ToolingWorkspace::default();
    w.open(&uri, 1, "def main() ret Int =\n  return true\n")
        .unwrap();
    assert!(!w.analyze(&uri).unwrap().successful);
    assert!(w.change(&uri, 1, disk).is_err());
    assert!(w.open(&uri, 2, disk).is_err());
    w.change(&uri, 2, disk).unwrap();
    assert!(w.analyze(&uri).unwrap().successful);
    assert_eq!(
        std::fs::read_to_string(f.0.join("buffer space.rava")).unwrap(),
        disk
    );
    w.close(&uri).unwrap();
    assert!(w.analyze(&uri).unwrap().successful);
    assert!(w.close(&uri).is_err());
}
#[test]
fn package_overlay_definition_and_failed_revision() {
    let f = Fixture::new();
    f.manifest();
    let library = f.file(
        "library.rava",
        "domain Library\npublic def answer() ret Int =\n  return 41\n",
    );
    let text = "domain App\nimport Library as L\ndef main() ret Int =\n  return call L.answer()\n";
    let app = f.file("app.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&app, 1, text).unwrap();
    w.open(
        &library,
        1,
        "domain Library\npublic def answer() ret Int =\n  return 42\n",
    )
    .unwrap();
    let a = w.analyze(&app).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    let d = a.definition(&app, position(text, "L.answer"));
    assert_eq!(d["uri"], library);
    assert_eq!(d["range"]["start"]["line"], 1);
    w.change(
        &library,
        2,
        "domain Library\npublic def answer() ret Int =\n  return false\n",
    )
    .unwrap();
    let a = w.analyze(&app).unwrap();
    assert!(!a.successful);
    assert!(a.facts.is_empty());
    assert_eq!(a.diagnostics[&library][0]["code"], "E_TYPE");
    w.close(&library).unwrap();
    assert!(w.analyze(&app).unwrap().successful);
    std::fs::remove_file(f.0.join("library.rava")).unwrap();
    let a = w.analyze(&app).unwrap();
    assert!(!a.successful);
    assert!(
        a.diagnostics
            .values()
            .flatten()
            .any(|d| d["code"] == "E_MODULE_PATH")
    );
}
#[test]
fn exact_utf16_offsets_with_crlf_combining_marks_and_emoji() {
    let text = "é😀e\u{301}\r\nnext\rlast\n";
    let s = rava_source::SourceStore::default()
        .add(
            "unicode",
            text.as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    for byte in 0..=text.len() {
        if text.is_char_boundary(byte) && !matches!(text.as_bytes().get(byte), Some(b'\r' | b'\n'))
        {
            let p = s.position(byte).unwrap();
            assert_eq!(s.byte_offset_utf16(p.line, p.utf16_column).unwrap(), byte);
        }
    }
    assert!(s.byte_offset_utf16(1, 3).is_err());
    assert!(s.byte_offset_utf16(0, 1).is_err());
    assert!(s.byte_offset_utf16(99, 1).is_err());
    assert!(s.byte_offset_utf16(2, 999).is_err());
}
#[test]
fn formatting_is_the_shared_formatter_over_unsaved_text() {
    let f = Fixture::new();
    let uri = f.file("buffer.rava", "unchanged disk");
    let text = "def main() ret Int =\n    return 1+2\n";
    let mut w = ToolingWorkspace::default();
    w.open(&uri, 1, text).unwrap();
    let edits = w.format(&uri).unwrap();
    let source = w.source(&uri).unwrap();
    let expected = rava_tooling::format(&source, rava_tooling::FormatOptions::canonical()).unwrap();
    assert_eq!(edits[0]["newText"], expected.text);
    assert_eq!(
        std::fs::read_to_string(f.0.join("buffer.rava")).unwrap(),
        "unchanged disk"
    );
}
#[test]
fn labelled_completion_and_signature_work_during_incomplete_calls() {
    let (_f, u, a, p) = marked(
        "def combine(first x of Int, second y of Int) ret Int =\n  return x + y\ndef main() ret Int =\n  return call combine(first: 1, █\n",
    );
    assert!(!a.successful);
    assert!(a.facts.is_empty());
    let c = editor::completion(&a, &u, p);
    let c = items(&c);
    assert!(
        c.iter()
            .any(|i| i["label"] == "second" && i["textEdit"]["newText"] == "second: ")
    );
    assert!(!c.iter().any(|i| i["label"] == "first"));
    let sig = editor::signature_help(&a, &u, p);
    assert_eq!(sig["activeParameter"], 1);
    assert!(
        sig["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("first: Int, second: Int")
    );
}
#[test]
fn completion_respects_lexical_scope_and_type_ranking() {
    let (_f, u, a, p) = marked(
        "def other(hidden of String) ret String =\n  return hidden\ndef consume(from text of String, using provider of TextProvider) ret String =\n  return text\ndef main(provider of TextProvider, extra of String) ret String =\n  let before be 1\n  return call consume(from: extra, using: █\n",
    );
    let c = editor::completion(&a, &u, p);
    let c = items(&c);
    assert!(!c.iter().any(|i| i["label"] == "hidden"));
    assert!(c.iter().any(|i| i["label"] == "before"));
    assert_eq!(c[0]["label"], "provider");
}
#[test]
fn projection_effect_and_import_completions_are_contextual() {
    let (_f, u, a, p) = marked(
        "type Sale has\n  amount of Int\n  and region of String\ndef report(sale of Sale) ret Int =\n  return sale's █\n",
    );
    let c = editor::completion(&a, &u, p);
    let labels = items(&c)
        .iter()
        .map(|v| v["label"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["amount", "region"]);
    let (_f, u, a, p) = marked("def main() ret Unit requires [Console, █\n");
    let c = editor::completion(&a, &u, p);
    assert!(items(&c).iter().any(|v| v["label"] == "Network"));
    assert!(!items(&c).iter().any(|v| v["label"] == "Console"));
    let f = Fixture::new();
    f.manifest();
    f.file("library.rava","domain Library\npublic def visible() ret Int =\n  return 1\ndef hidden() ret Int =\n  return 2\n");
    let text = "domain App\nimport Library as L\ndef main() ret Int =\n  return call L.\n";
    let uri = f.file("app.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&uri, 1, text).unwrap();
    let a = w.analyze(&uri).unwrap();
    let p = position(text, "L.\n");
    let p = Position {
        character: p.character + 2,
        ..p
    };
    let c = editor::completion(&a, &uri, p);
    assert!(items(&c).iter().any(|v| v["label"] == "visible"));
    assert!(!items(&c).iter().any(|v| v["label"] == "hidden"));
}
#[test]
fn hover_tokens_symbols_and_inlay_hints_are_source_oriented() {
    let text = "type Sale has\n  amount of Int\ndef main() ret Int =\n  let sale be Sale { amount: 42 }\n  return sale's amount\n";
    let (_f, u, a) = analyze(text);
    assert!(a.successful);
    let hover = a.hover(&u, position(text, "amount\n"));
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("field amount of Int on Sale")
    );
    let symbols = editor::symbols(&a, &u);
    assert!(
        symbols
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "main")
    );
    let data = editor::semantic_tokens(&a, &u);
    let tokens = data["data"].as_array().unwrap();
    assert!(!tokens.is_empty());
    assert_eq!(tokens.len() % 5, 0);
    let range = json!({"start":{"line":0,"character":0},"end":{"line":10,"character":0}});
    assert_eq!(editor::inlay_hints(&a, &u, &range, false), json!([]));
    assert!(
        !editor::inlay_hints(&a, &u, &range, true)
            .as_array()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn safe_argument_label_action_is_compiler_validated() {
    let text = "def compute(value of Int) ret Int =\n  return value * 2\ndef main() ret Int =\n  return call compute(21)\n";
    let (_f, u, a) = analyze(text);
    let actions = editor::code_actions(
        &a,
        &u,
        &json!({"start":{"line":0,"character":0},"end":{"line":10,"character":0}}),
    );
    assert!(
        actions
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["title"] == "Insert argument label value"),
        "{actions:?} {:?}",
        a.diagnostics
    );
}
#[test]
fn open_document_limit_and_uri_contract() {
    let f = Fixture::new();
    let mut w = ToolingWorkspace::default();
    for i in 0..256 {
        w.open(
            &uri_from_path(&f.0.join(format!("{i}.rava"))).unwrap(),
            0,
            "",
        )
        .unwrap();
    }
    assert!(
        w.open(&uri_from_path(&f.0.join("overflow.rava")).unwrap(), 0, "")
            .is_err()
    );
    assert!(w.open("https://example.com/file.rava", 0, "").is_err());
}

#[test]
fn compiler_infers_fields_from_current_incomplete_prefix() {
    let (_f, u, a, p) = marked(
        "type Parcel with any T has\n  content of T\ndef inspect() ret Int =\n  let parcel be Parcel { content: 42 }\n  return parcel's █\n",
    );
    assert!(!a.successful);
    assert!(a.facts.is_empty());
    let c = editor::completion(&a, &u, p);
    assert!(
        items(&c)
            .iter()
            .any(|v| v["label"] == "content" && v["detail"] == "Int"),
        "{c:?}"
    );
    let (_f, u, a, p) =
        marked("def inspect(transcript of Transcript) ret Text =\n  return transcript's █\n");
    let c = editor::completion(&a, &u, p);
    assert!(
        items(&c)
            .iter()
            .any(|v| v["label"] == "content" && v["detail"] == "Text")
    );
    let (_f, u, a, p) =
        marked("def inspect(provider of TextProvider) ret Unit =\n  return provider's █\n");
    assert!(items(&editor::completion(&a, &u, p)).is_empty());
}

#[test]
fn phrase_completion_replaces_the_written_prefix() {
    let (_f, u, a, p) = marked(
        "def assemble score(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return call assemble sc█\n",
    );
    let c = editor::completion(&a, &u, p);
    let item = items(&c)
        .iter()
        .find(|v| v["label"] == "assemble score")
        .unwrap();
    assert_eq!(item["textEdit"]["newText"], "assemble score");
    assert_eq!(item["textEdit"]["range"]["start"]["character"], 14);
}

#[test]
fn generic_inlays_come_from_checked_type_arguments() {
    let text = "def identity with any T(value of T) ret T =\n  return value\ndef main() ret Int =\n  let annotated as Int be 3\n  let inferred be call identity(value: annotated)\n  return inferred\n";
    let (_f, u, a) = analyze(text);
    assert!(a.successful, "{:?}", a.diagnostics);
    let range = json!({"start":{"line":0,"character":0},"end":{"line":20,"character":0}});
    let hints = editor::inlay_hints(&a, &u, &range, true);
    let hints = hints.as_array().unwrap();
    assert!(
        hints.iter().any(|h| h["label"] == " [T = Int]"),
        "{hints:?}"
    );
    assert!(!hints.iter().any(|h| h["position"]["line"] == 3));
    assert!(hints.iter().any(|h| h["label"] == ": Int"));
}

#[test]
fn callable_parameter_signature_and_nested_label_selection() {
    let (_f, u, a, p) = marked(
        "def apply(operation of Function (value of Int) ret (Int) requires []) ret Int =\n  return call operation(value: █\n",
    );
    let help = editor::signature_help(&a, &u, p);
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("value: Int")
    );
    let (_f, u, a, p) = marked(
        "def outer(first x of Int, second y of Int) ret Int =\n  return x + y\ndef inner(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return call outer(second: call inner(value: 1), first: █)\n",
    );
    assert_eq!(editor::signature_help(&a, &u, p)["activeParameter"], 0);
}

#[test]
fn ambiguous_constructor_fix_requires_one_compiling_choice() {
    let f = Fixture::new();
    f.manifest();
    f.file("library.rava", "domain Library\n");
    let text = "domain App\ntype Alpha is either\n  Same\ntype Beta is either\n  Same\ndef main() ret Alpha =\n  return Same\n";
    let u = f.file("app.rava", text);
    let mut w = ToolingWorkspace::default();
    w.open(&u, 1, text).unwrap();
    let a = w.analyze(&u).unwrap();
    assert!(!a.successful);
    let actions = editor::code_actions(
        &a,
        &u,
        &json!({"start":{"line":0,"character":0},"end":{"line":20,"character":0}}),
    );
    assert!(
        actions
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["title"] == "Qualify as Alpha.Same"),
        "{actions:?} {:?}",
        a.diagnostics
    );
}

#[test]
fn new_package_module_overlay_is_present_until_close() {
    let f = Fixture::new();
    f.manifest();
    let app = f.file(
        "app.rava",
        "domain App\nimport Library as L\ndef main() ret Int =\n  return call L.answer()\n",
    );
    let library = uri_from_path(&f.0.join("library.rava")).unwrap();
    let mut w = ToolingWorkspace::default();
    w.open(
        &library,
        1,
        "domain Library\npublic def answer() ret Int =\n  return 42\n",
    )
    .unwrap();
    assert!(w.analyze(&app).unwrap().successful);
    assert!(!f.0.join("library.rava").exists());
    w.close(&library).unwrap();
    assert!(!w.analyze(&app).unwrap().successful);
}

#[test]
fn narrative_row_hints_and_semantic_categories_are_exact() {
    let text = "def main() ret Int requires [Console] =\n  let total be from [1, 2] as number\n    keep those where number > 0\n    then calculate sum of number\n  return total\n";
    let (_f, u, a) = analyze(text);
    assert!(a.successful, "{:?}", a.diagnostics);
    let hover = a.hover(&u, position(text, "keep those"));
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("row number of Int")
    );
    let tokens = editor::semantic_tokens(&a, &u);
    let data = tokens["data"].as_array().unwrap();
    assert!(data.chunks(5).any(|t| t[3] == 11));
    assert!(data.chunks(5).any(|t| t[3] == 9));
    let hover = a.hover(&u, position(text, "return total"));
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("return → function")
    );
}

#[test]
fn comments_and_literal_text_do_not_propose_code() {
    for text in [
        "# comment █\n",
        "def main() ret String =\n  return \"literal █\"\n",
        "def main() ret String =\n  return \"unfinished █\n",
    ] {
        let (_f, u, a, p) = marked(text);
        assert!(items(&editor::completion(&a, &u, p)).is_empty());
    }
}

#[cfg(unix)]
#[test]
fn non_regular_source_is_rejected_without_waiting_for_a_writer() {
    let f = Fixture::new();
    let path = f.0.join("pipe.rava");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let uri = uri_from_path(&path).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        send.send(ToolingWorkspace::default().source(&uri).is_err())
            .unwrap();
    });
    assert!(
        receive
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap()
    );
}
