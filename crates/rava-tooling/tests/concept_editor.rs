use rava_tooling::{
    editor,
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
        let root = std::env::temp_dir().join(format!(
            "rava-concept-editor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn file(&self, name: &str, source: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, source).unwrap();
        uri_from_path(&path).unwrap()
    }
    fn package(&self, model: &str, app: &str) -> (String, ToolingWorkspace, Arc<Analysis>) {
        self.file("rava.toml", "[project]\nname='concept-editor'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n");
        self.file("model.rava", model);
        let uri = self.file("app.rava", app);
        let mut workspace = ToolingWorkspace::default();
        workspace.open(&uri, 1, app).unwrap();
        let analysis = workspace.analyze(&uri).unwrap();
        (uri, workspace, analysis)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn position(text: &str, byte: usize) -> Position {
    let prefix = &text[..byte];
    Position {
        line: prefix.bytes().filter(|b| *b == b'\n').count(),
        character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    }
}
fn labels(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .or_else(|| value["items"].as_array())
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect()
}
fn analyze(f: &Fixture, text: &str) -> (String, Arc<Analysis>) {
    let uri = f.file("source.rava", text);
    let mut workspace = ToolingWorkspace::default();
    workspace.open(&uri, 1, text).unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    (uri, analysis)
}

#[test]
fn closed_owner_completion_keeps_original_snapshot_authority_in_incomplete_source() {
    for projection in [".", "'s "] {
        let text = format!(
            "closed type Account has\r\n  name of String\r\n  and secret of Int\r\ndef inspect(value of Account) ret String =\r\n  let label be \"🌱\"\r\n  return value{projection}\r\n"
        );
        let f = Fixture::new();
        let (uri, analysis) = analyze(&f, &text);
        let at = text.find(&format!("value{projection}\r\n")).unwrap()
            + "value".len()
            + projection.len();
        let result = editor::completion(&analysis, &uri, position(&text, at));
        assert_eq!(labels(&result), ["name", "secret"], "{result}");
    }
}

#[test]
fn imported_closed_cases_are_hidden_while_public_ordinary_cases_remain_available() {
    let f = Fixture::new();
    let model = "domain Model\npublic closed type Secret is either\n  Hidden\n  or Other\npublic type Choice is either\n  Yes\n  or No\npublic def make() ret Secret =\n  return Secret.Hidden\n";
    let app = "domain App\nimport Model as M\ndef main() ret Unit =\n  return ()\n";
    let (uri, _, analysis) = f.package(model, app);
    assert!(analysis.successful, "{:?}", analysis.diagnostics);
    let result = editor::completion(
        &analysis,
        &uri,
        Position {
            line: 3,
            character: 2,
        },
    );
    let candidates = labels(&result);
    assert!(candidates.contains(&"M.Secret"), "{result}");
    assert!(candidates.contains(&"M.Choice.Yes"), "{result}");
    assert!(!candidates.contains(&"M.Secret.Hidden"), "{result}");
    assert!(!candidates.contains(&"M.Secret.Other"), "{result}");
}

#[test]
fn comparison_keys_have_definition_and_highlights_in_every_placement() {
    for clause in [
        "  supports order using function day key\n",
        "Day supports order using function day key\n",
        "for Day\n  supports order using function day key\n",
    ] {
        let text = format!(
            "public closed type Day has\n  ordinal of Int\n{clause}def day key(from day of Day) ret Int =\n  return day's ordinal\ndef main() ret Int =\n  return call day key(from: Day {{ordinal: 2}})\n"
        );
        let f = Fixture::new();
        let (uri, analysis) = analyze(&f, &text);
        assert!(analysis.successful, "{:?}", analysis.diagnostics);
        let key = text.find("function day key").unwrap() + "function ".len();
        let definition = analysis.definition(&uri, position(&text, key));
        assert_eq!(definition["uri"], uri, "{definition}");
        let highlights = editor::document_highlights(&analysis, &uri, position(&text, key));
        assert_eq!(highlights.as_array().unwrap().len(), 3, "{highlights}");
        let symbol = editor::symbols(&analysis, &uri);
        let day = symbol
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "Day")
            .unwrap();
        assert!(
            day["children"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["name"] == "supports order"),
            "{symbol}"
        );
    }
}

#[test]
fn public_hover_reports_guarantees_without_private_key_or_layout() {
    let f = Fixture::new();
    let model = "domain Model\npublic closed type Day has\n  hidden_ordinal of Int\n  supports order using function private key\ndef private key(from day of Day) ret Int =\n  return day's hidden_ordinal\npublic def make() ret Day =\n  return Day {hidden_ordinal: 2}\n";
    let app = "domain App\nimport Model as M\ndef read(day of M.Day) ret Bool =\n  return day is day\ndef main() ret Bool =\n  return call read(day: call M.make())\n";
    let (uri, _, analysis) = f.package(model, app);
    assert!(analysis.successful, "{:?}", analysis.diagnostics);
    let hover = analysis.hover(&uri, position(app, app.find("M.Day").unwrap() + 2));
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.contains("Supports equality and order"), "{hover}");
    assert!(text.contains("defining module"), "{hover}");
    assert!(
        !text.contains("private key") && !text.contains("hidden_ordinal"),
        "{hover}"
    );
}

#[test]
fn mixed_visibility_and_private_alias_receivers_follow_owner_and_caller() {
    for projection in [".", "'s "] {
        let model = "domain Model\npublic type Account has\n  name of String\n  and private secret of Int\ntype Hidden has\n  data of String\npublic alias Handle to Hidden\npublic def make() ret Handle =\n  return Hidden {data: \"kept\"}\n";
        for (header, binding, expected) in [
            (
                "def inspect(value of M.Account) ret Unit =\n",
                "value",
                vec!["name"],
            ),
            (
                "def inspect() ret Unit =\n  let value be call M.make()\n",
                "value",
                vec![],
            ),
        ] {
            let f = Fixture::new();
            let app =
                format!("domain App\nimport Model as M\n{header}  return {binding}{projection}\n");
            let (uri, _, analysis) = f.package(model, &app);
            let at = app.rfind(&format!("{binding}{projection}")).unwrap()
                + binding.len()
                + projection.len();
            let result = editor::completion(&analysis, &uri, position(&app, at));
            assert_eq!(labels(&result), expected, "{result}");
        }
        let f = Fixture::new();
        let owner = format!(
            "{model}def inspect(value of Account) ret Unit =\n  return value{projection}\n"
        );
        let (uri, analysis) = analyze(&f, &owner);
        let at =
            owner.rfind(&format!("value{projection}")).unwrap() + "value".len() + projection.len();
        assert_eq!(
            labels(&editor::completion(&analysis, &uri, position(&owner, at))),
            ["name", "secret"]
        );
    }
}

#[test]
fn value_hover_uses_actual_generic_arguments_and_refreshed_selection() {
    let f = Fixture::new();
    let source = "closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret T where T supports equality =\n  return box.value\ndef main() ret Bool =\n  let boxed be Box {value: 7}\n  return boxed is boxed\n";
    let uri = f.file("source.rava", source);
    let mut workspace = ToolingWorkspace::default();
    workspace.open(&uri, 1, source).unwrap();
    let first = workspace.analyze(&uri).unwrap();
    assert!(first.successful, "{:?}", first.diagnostics);
    let p = position(source, source.rfind("boxed").unwrap());
    for _ in 0..3 {
        let hover = first.hover(&uri, p);
        let text = hover["contents"]["value"].as_str().unwrap();
        assert!(
            text.contains("Supports equality; order is unavailable"),
            "{hover}"
        );
        assert!(!text.contains("type argument"), "{hover}");
    }
    let revised = source
        .replace("  supports equality using function key\n", "")
        .replace("ret Bool =\n  let boxed", "ret Unit =\n  let boxed")
        .replace(
            "  return boxed is boxed",
            "  let kept be boxed\n  return ()",
        );
    workspace.change(&uri, 2, &revised).unwrap();
    let second = workspace.analyze(&uri).unwrap();
    assert!(second.successful, "{:?}", second.diagnostics);
    let hover = second.hover(&uri, position(&revised, revised.rfind("boxed").unwrap()));
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Equality and order are unavailable"),
        "{hover}"
    );
    assert!(
        first.hover(&uri, p)["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Supports equality")
    );
}

#[test]
fn public_access_edit_replaces_receiver_cache_without_leaking_private_members() {
    let f = Fixture::new();
    let model = "domain Model\npublic type Account has\n  name of String\n  and token of Int\n";
    let app = "domain App\nimport Model as M\ndef inspect(value of M.Account) ret Unit =\n  return value.\n";
    let (uri, mut workspace, first) = f.package(model, app);
    let p = position(app, app.find("value.\n").unwrap() + 6);
    assert_eq!(
        labels(&editor::completion(&first, &uri, p)),
        ["name", "token"]
    );
    let model_uri = uri_from_path(&f.0.join("model.rava")).unwrap();
    workspace.open(&model_uri, 1, model).unwrap();
    workspace
        .change(
            &model_uri,
            2,
            &model.replace("and token", "and private token"),
        )
        .unwrap();
    let second = workspace.analyze(&uri).unwrap();
    assert_eq!(labels(&editor::completion(&second, &uri, p)), ["name"]);
    assert_eq!(
        labels(&editor::completion(&first, &uri, p)),
        ["name", "token"]
    );
}

#[test]
fn private_representation_diagnostics_keep_original_positions_and_hide_other_members() {
    let f = Fixture::new();
    let model = "domain Model\npublic closed type Secret is either\n  HiddenOne with Int\n  or HiddenTwo\npublic def make() ret Secret =\n  return Secret.HiddenOne with 7\n";
    let app = "domain App\r\nimport Model as M\r\ndef main() ret Int =\r\n  let label be \"😀\"\r\n  let value be call M.make()\r\n  return when value\r\n    is M.Secret.HiddenOne with number then\r\n      yield number\r\n    otherwise\r\n      yield 0\r\n";
    let (uri, _, analysis) = f.package(model, app);
    assert!(!analysis.successful);
    let diagnostics = &analysis.diagnostics[&uri];
    let private = diagnostics
        .iter()
        .find(|row| row["code"] == "E_PRIVATE")
        .unwrap();
    let expected = position(app, app.find("M.Secret.HiddenOne").unwrap());
    assert_eq!(
        private["range"]["start"]["line"], expected.line,
        "{private}"
    );
    assert_eq!(
        private["range"]["start"]["character"], expected.character,
        "{private}"
    );
    let text = serde_json::to_string(diagnostics).unwrap();
    assert!(!text.contains("HiddenTwo"), "{text}");
    assert!(!text.contains("missing case"), "{text}");
}

#[test]
fn qualified_highlights_and_tokens_select_the_declaration_component() {
    let f = Fixture::new();
    let model = "domain Model\npublic type Day has\n  ordinal of Int\npublic def make() ret Day =\n  return Day {ordinal: 2}\n";
    let app = "domain App\nimport Model as Day\ndef inspect(value of Day.Day) ret Day.Day =\n  return value\ndef main() ret Int =\n  let day be call Day.make()\n  return day.ordinal\n";
    let (uri, _, analysis) = f.package(model, app);
    assert!(analysis.successful, "{:?}", analysis.diagnostics);
    let starts = app
        .match_indices("Day.Day")
        .map(|(at, _)| position(app, at + 4))
        .collect::<Vec<_>>();
    let highlights = editor::document_highlights(&analysis, &uri, starts[0]);
    let actual = highlights
        .as_array()
        .unwrap()
        .iter()
        .map(|h| Position::from_json(&h["range"]["start"]).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual, starts, "{highlights}");
    let tokens = editor::semantic_tokens(&analysis, &uri);
    let mut at = Position::default();
    let mut selected = Vec::new();
    for token in tokens["data"].as_array().unwrap().chunks_exact(5) {
        let line = token[0].as_u64().unwrap() as usize;
        at.line += line;
        at.character =
            if line == 0 { at.character } else { 0 } + token[1].as_u64().unwrap() as usize;
        if token[3] == 1 && at.line == starts[0].line {
            selected.push(at);
        }
    }
    assert_eq!(selected, starts);
}

#[test]
fn same_spelled_variant_type_and_case_have_distinct_navigation() {
    let f = Fixture::new();
    let model = "domain Model\npublic type Choice is either\n  Choice\n  or Other\npublic def make() ret Choice =\n  return Choice.Choice\n";
    let app =
        "domain App\nimport Model as M\ndef main() ret M.Choice =\n  return M.Choice.Choice\n";
    let (uri, _, analysis) = f.package(model, app);
    assert!(analysis.successful, "{:?}", analysis.diagnostics);
    let source_type = app.rfind("M.Choice.Choice").unwrap() + 2;
    let source_case = source_type + "Choice.".len();
    let type_definition = analysis.definition(&uri, position(app, source_type));
    let case_definition = analysis.definition(&uri, position(app, source_case));
    assert_ne!(type_definition, case_definition);
    assert_eq!(type_definition["range"]["start"]["line"], 1);
    assert_eq!(case_definition["range"]["start"]["line"], 2);
    let types = editor::document_highlights(&analysis, &uri, position(app, source_type));
    assert_eq!(types.as_array().unwrap().len(), 2, "{types}");
    let cases = editor::document_highlights(&analysis, &uri, position(app, source_case));
    assert_eq!(cases.as_array().unwrap().len(), 1, "{cases}");
    assert_eq!(
        cases[0]["range"]["start"],
        position(app, source_case).json()
    );
}
