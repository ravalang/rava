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
            "rava-context-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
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
fn marked(text: &str) -> (String, Position) {
    let prefix = text.split_once('█').unwrap().0;
    (
        text.replace('█', ""),
        Position {
            line: prefix.bytes().filter(|b| *b == b'\n').count(),
            character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
        },
    )
}
fn analyze(text: &str) -> (Fixture, String, Arc<Analysis>, Position) {
    let f = Fixture::new();
    let (text, p) = marked(text);
    let uri = f.file("app.rava", &text);
    let mut w = ToolingWorkspace::default();
    w.open(&uri, 1, &text).unwrap();
    let a = w.analyze(&uri).unwrap();
    (f, uri, a, p)
}
fn items(value: &Value) -> &[Value] {
    value
        .as_array()
        .or_else(|| value["items"].as_array())
        .unwrap()
}
fn fields(value: &Value) -> Vec<(String, String)> {
    items(value)
        .iter()
        .map(|i| {
            (
                i["label"].as_str().unwrap().into(),
                i["detail"].as_str().unwrap().into(),
            )
        })
        .collect()
}

#[test]
fn new_language_diagnostics_follow_buffer_revisions_and_utf16_ranges() {
    let fixtures = Fixture::new();
    let cases = [
        (
            "# Olá 🌱\r\ndef main() ret String =\r\n  return literal   \"${missing}\"\r\n",
            "`literal` prefix",
            "literal   ",
            "literal",
        ),
        (
            "def count(value of Int default true) ret Int =\n  return value\ndef main() ret Int =\n  return call count()\n",
            "default for `value:`",
            "default true",
            "default 1",
        ),
        (
            "type Contact has\n  name of String\n  age of Int\ndef main() ret Contact =\n  return Contact { name: \"Ana\", age: 30 }\n",
            "needs `and`",
            "  age of",
            "  and age of",
        ),
        (
            "type Team has\n  people of Int\nmembers people of Team use its people\ndef main() ret Int =\n  return 0\n",
            "a List or Set field",
            "people of Int",
            "people of List of Int",
        ),
    ];
    for (index, (text, message, old, new)) in cases.into_iter().enumerate() {
        let uri = fixtures.file(&format!("case{index}.rava"), text);
        let mut workspace = ToolingWorkspace::default();
        workspace.open(&uri, 1, text).unwrap();
        let analysis = workspace.analyze(&uri).unwrap();
        assert!(!analysis.successful);
        let errors = &analysis.diagnostics[&uri];
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0]["message"].as_str().unwrap().contains(message),
            "{errors:?}"
        );
        assert!(!errors[0].to_string().contains("\\u001b"));
        if index == 0 {
            assert_eq!(
                errors[0]["range"]["start"],
                serde_json::json!({"line":2,"character":16})
            );
            assert_eq!(
                errors[0]["range"]["end"],
                serde_json::json!({"line":2,"character":19})
            );
        }
        workspace.change(&uri, 2, &text.replace(old, new)).unwrap();
        let fixed = workspace.analyze(&uri).unwrap();
        assert!(fixed.successful, "{:?}", fixed.diagnostics);
        assert!(fixed.diagnostics.values().all(Vec::is_empty));
    }
}

#[test]
fn both_projection_spellings_follow_nested_generic_and_alias_types() {
    let prelude = "type Sale has\n  amount of Int\n  and region of String\ntype Box with any T has\n  value of T\nalias SalesBox to Box of (Sale)\n";
    for receiver in [
        "box.value.",
        "box's value's ",
        "box.value's ",
        "box's value.",
        "(box.value).",
        "(box)'s value.",
    ] {
        let text =
            format!("{prelude}def inspect(box of SalesBox) ret Int =\n  return {receiver}█\n");
        let (_f, u, a, p) = analyze(&text);
        assert_eq!(
            fields(&editor::completion(&a, &u, p)),
            [
                ("amount".into(), "Int".into()),
                ("region".into(), "String".into())
            ],
            "{receiver}"
        );
    }
}

#[test]
fn inferred_receiver_types_use_current_bindings_and_visibility() {
    for projection in [".", "'s "] {
        let text = format!(
            "type Parcel with any T has\n  content of T\ndef inspect() ret Int =\n  let parcel be Parcel {{ content: 42 }}\n  return parcel{projection}█\n"
        );
        let (_f, u, a, p) = analyze(&text);
        assert_eq!(
            fields(&editor::completion(&a, &u, p)),
            [("content".into(), "Int".into())]
        );
    }
    for ty in [
        "Json",
        "Dictionary of String to Int",
        "Set of Int",
        "TextProvider",
    ] {
        for projection in [".", "'s "] {
            let text =
                format!("def inspect(value of {ty}) ret Unit =\n  return value{projection}█\n");
            let (_f, u, a, p) = analyze(&text);
            assert!(items(&editor::completion(&a, &u, p)).is_empty(), "{ty}");
        }
    }
}

#[test]
fn imported_generic_records_use_aliases_and_keep_private_carriers_hidden() {
    let f = Fixture::new();
    f.file("rava.toml", "[project]\nname = \"context\"\nlanguage = \"0.0.1\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n[grants]\n[modules]\nApp = \"app.rava\"\nLibrary = \"library.rava\"\n");
    f.file("library.rava", "domain Library\npublic type Box with any T has\n  content of T\npublic type Sale has\n  amount of Int\ntype Secret has\n  hidden of String\npublic def secret() ret Secret =\n  return Secret { hidden: \"private\" }\n");
    for (body, expected) in [
        (
            "def inspect(box of L.Box of (L.Sale)) ret Int =\n  return box.content.█\n",
            vec![("amount".into(), "Int".into())],
        ),
        (
            "def inspect() ret String =\n  let value be call L.secret()\n  return value's █\n",
            vec![],
        ),
    ] {
        let (text, p) = marked(&format!("domain App\nimport Library as L\n{body}"));
        let u = f.file("app.rava", &text);
        let mut w = ToolingWorkspace::default();
        w.open(&u, 1, &text).unwrap();
        let a = w.analyze(&u).unwrap();
        assert_eq!(
            fields(&editor::completion(&a, &u, p)),
            expected,
            "{body} {:?}",
            a.diagnostics
        );
    }
}

#[test]
fn effect_completion_uses_only_the_current_list_including_later_entries() {
    let (_f, u, a, p) = analyze(
        "def earlier() ret Unit requires [Network] =\n  return ()\ndef later() ret Unit requires [█, Console] =\n  return ()\n",
    );
    let c = editor::completion(&a, &u, p);
    assert!(items(&c).iter().any(|i| i["label"] == "Network"), "{c}");
    assert!(!items(&c).iter().any(|i| i["label"] == "Console"), "{c}");
}

#[test]
fn labels_and_signature_agree_in_nested_and_reordered_calls() {
    let prelude = "def outer(first x of Int, second y of Int, third z of Int) ret Int =\n  return x + y + z\ndef inner(value of Int) ret Int =\n  return value\ndef main() ret Int =\n";
    for (body, label, active) in [
        (
            "  return call outer(second: call inner(value: 2), █, third: 3)\n",
            "first",
            0,
        ),
        (
            "  return call outer(second: call inner(█), third: 3, first: 1)\n",
            "value",
            0,
        ),
        (
            "  return call outer(second: 2, third: 3, first: █)\n",
            "",
            0,
        ),
    ] {
        let (_f, u, a, p) = analyze(&format!("{prelude}{body}"));
        let c = editor::completion(&a, &u, p);
        if !label.is_empty() {
            let labels = items(&c)
                .iter()
                .filter(|i| i["textEdit"]["newText"].as_str().unwrap().ends_with(": "))
                .map(|i| i["label"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(labels, [label], "{body}");
        }
        assert_eq!(
            editor::signature_help(&a, &u, p)["activeParameter"],
            active,
            "{body}"
        );
    }
}

#[test]
fn member_replacement_preserves_utf16_positions_and_original_crlf_bytes() {
    let (_f, u, a, p) = analyze(
        "type Sale has\r\n  amount of Int\r\ndef inspect(sale of Sale) ret Int =\r\n  return call choose(label: \"😀é\", value: sale.am█)\r\ndef choose(label of String, value of Int) ret Int =\r\n  return value\r\n",
    );
    let c = editor::completion(&a, &u, p);
    let item = items(&c).iter().find(|i| i["label"] == "amount").unwrap();
    assert_eq!(item["textEdit"]["range"]["start"]["line"], 3);
    assert_eq!(item["textEdit"]["range"]["start"]["character"], 47);
    assert_eq!(item["textEdit"]["range"]["end"]["character"], 49);
    let start = rava_tooling::workspace::byte_offset(
        &a.sources[&u],
        Position::from_json(&item["textEdit"]["range"]["start"]).unwrap(),
    )
    .unwrap();
    let end = rava_tooling::workspace::byte_offset(
        &a.sources[&u],
        Position::from_json(&item["textEdit"]["range"]["end"]).unwrap(),
    )
    .unwrap();
    assert_eq!(&a.sources[&u].text()[start..end], "am");
}

#[test]
fn receiver_completion_does_not_reuse_an_earlier_buffer_type() {
    let f = Fixture::new();
    let (first, p) = marked(
        "type Old has\n  previous of Int\ndef inspect(value of Old) ret Int =\n  return value.█\n",
    );
    let u = f.file("app.rava", &first);
    let mut w = ToolingWorkspace::default();
    w.open(&u, 1, &first).unwrap();
    let old = w.analyze(&u).unwrap();
    assert_eq!(
        fields(&editor::completion(&old, &u, p)),
        [("previous".into(), "Int".into())]
    );
    let (next, p) = marked(
        "type New has\n  current of String\ndef inspect(value of New) ret Int =\n  return value.█\n",
    );
    w.change(&u, 2, &next).unwrap();
    let current = w.analyze(&u).unwrap();
    assert_eq!(
        fields(&editor::completion(&current, &u, p)),
        [("current".into(), "String".into())]
    );
    let (unknown, p) = marked("def inspect() ret Int =\n  return value.█\n");
    w.change(&u, 3, &unknown).unwrap();
    let current = w.analyze(&u).unwrap();
    assert!(items(&editor::completion(&current, &u, p)).is_empty());
}

#[test]
fn synthetic_zero_width_subject_reference_never_becomes_a_source_occurrence() {
    let (_f, u, a, p) = analyze("rule valid for Int =\n  █it > 0 and it == 7\n");
    assert!(a.successful, "{:?}", a.diagnostics);
    let before_tokens = editor::semantic_tokens(&a, &u);
    let before_highlights = editor::document_highlights(&a, &u, p);
    let byte = a.sources[&u].text().find("==").unwrap();
    let at =
        rava_tooling::workspace::location(&a.sources[&u], a.sources[&u].span(byte..byte).unwrap())
            .unwrap();
    let before_definition = a.definition(&u, at.start);
    let mut next = (*a).clone();
    let reference = a
        .facts
        .iter()
        .find(|f| f.kind == "reference" && f.role() == "binding")
        .unwrap();
    let mut synthetic = (**reference).clone();
    synthetic.location = at.clone();
    next.facts.push(Arc::new(synthetic));
    assert_eq!(editor::semantic_tokens(&next, &u), before_tokens);
    assert_eq!(editor::document_highlights(&next, &u, p), before_highlights);
    assert_eq!(next.definition(&u, at.start), before_definition);
}

#[test]
fn editing_a_label_keeps_its_existing_colon_and_selects_its_parameter() {
    for (written, length) in [("fi█rst", 5), ("f█rst", 4), ("█first", 5)] {
        let (_f, u, a, p) = analyze(&format!(
            "def combine(first x of Int, second y of Int) ret Int =\n  return x + y\ndef main() ret Int =\n  return call combine(second: 2, {written}: 1)\n",
        ));
        let c = editor::completion(&a, &u, p);
        let first = items(&c).iter().find(|i| i["label"] == "first").unwrap();
        assert_eq!(first["textEdit"]["newText"], "first", "{written}");
        assert_eq!(
            first["textEdit"]["range"]["end"]["character"]
                .as_u64()
                .unwrap()
                - first["textEdit"]["range"]["start"]["character"]
                    .as_u64()
                    .unwrap(),
            length,
            "{written}"
        );
        assert_eq!(editor::signature_help(&a, &u, p)["activeParameter"], 0);
    }
}

#[test]
fn an_unfinished_call_does_not_collect_labels_from_a_later_function() {
    let (_f, u, a, p) = analyze(
        "def combine(first x of Int, second y of Int) ret Int =\n  return x + y\ndef main() ret Int =\n  return call combine(first: 1, █\ndef later() ret Int =\n  return call combine(second: 2, first: 1)\n",
    );
    let c = editor::completion(&a, &u, p);
    assert!(
        items(&c)
            .iter()
            .any(|i| i["label"] == "second" && i["textEdit"]["newText"] == "second: ")
    );
}

#[test]
fn constant_receivers_keep_their_compiler_resolved_type() {
    let (_f, u, a, p) = analyze(
        "type Sale has\n  amount of Int\nlet sale be Sale { amount: 42 }\ndef inspect() ret Int =\n  return sale.█\n",
    );
    assert_eq!(
        fields(&editor::completion(&a, &u, p)),
        [("amount".into(), "Int".into())]
    );
}

#[test]
fn receiver_bindings_with_the_same_name_keep_their_lexical_identity() {
    let (_f, u, a, p) = analyze(
        "type Earlier has\n  first of Int\ntype Current has\n  second of String\ndef earlier(value of Earlier) ret Int =\n  return value.first\ndef inspect(value of Current) ret String =\n  return value's █\n",
    );
    assert_eq!(
        fields(&editor::completion(&a, &u, p)),
        [("second".into(), "String".into())]
    );
}

#[test]
fn generic_receiver_members_keep_unsubstituted_type_parameters() {
    let (_f, u, a, p) = analyze(
        "type Box with any T has\n  content of T\ndef inspect with any Item(value of Box of (Item)) ret Unit =\n  return value.█\n",
    );
    assert_eq!(
        fields(&editor::completion(&a, &u, p)),
        [("content".into(), "Item".into())]
    );
}

#[test]
fn completing_inside_a_multiword_call_replaces_the_written_name() {
    let (_f, u, a, p) = analyze(
        "def assemble score(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return call asse█mble score(value: 42)\n",
    );
    let c = editor::completion(&a, &u, p);
    let selected = items(&c)
        .iter()
        .find(|i| i["label"] == "assemble score")
        .unwrap();
    let start = rava_tooling::workspace::byte_offset(
        &a.sources[&u],
        Position::from_json(&selected["textEdit"]["range"]["start"]).unwrap(),
    )
    .unwrap();
    let end = rava_tooling::workspace::byte_offset(
        &a.sources[&u],
        Position::from_json(&selected["textEdit"]["range"]["end"]).unwrap(),
    )
    .unwrap();
    assert_eq!(&a.sources[&u].text()[start..end], "assemble score");
    assert_eq!(selected["textEdit"]["newText"], "assemble score");
}

fn complete_e02_receiver() -> (Fixture, String, Arc<Analysis>, Position, f64) {
    let f = Fixture::new();
    let bundle = f.0.join("standard");
    rava_stdlib::write_payload(&bundle).unwrap();
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/complete/e02/app.rava")
        .canonicalize()
        .unwrap();
    let mut text = std::fs::read_to_string(&app).unwrap();
    text.push_str("\ndef inspect(settings of Config.Settings) ret Int =\n  return settings.█\n");
    let (text, p) = marked(&text);
    let uri = uri_from_path(&app).unwrap();
    let mut workspace = ToolingWorkspace::with_standard_context(
        rava_compiler::standard::StandardContext::from_root(&bundle),
    );
    workspace.open(&uri, 1, &text).unwrap();
    let started = std::time::Instant::now();
    let analysis = workspace.analyze(&uri).unwrap();
    let analysis_ms = started.elapsed().as_secs_f64() * 1000.0;
    (f, uri, analysis, p, analysis_ms)
}

#[test]
fn receiver_completion_keeps_admitted_standard_types_and_attestations() {
    let (_fixture, uri, analysis, p, _) = complete_e02_receiver();
    assert_eq!(
        fields(&editor::completion(&analysis, &uri, p)),
        [("limit".into(), "Int".into())]
    );
}

#[test]
#[ignore = "manual completion cost measurement on the maintained E02 package"]
fn measure_receiver_completion_on_complete_e02_package() {
    let (_fixture, uri, analysis, p, analysis_ms) = complete_e02_receiver();
    let started = std::time::Instant::now();
    assert_eq!(
        fields(&editor::completion(&analysis, &uri, p)),
        [("limit".into(), "Int".into())],
        "{:?}",
        analysis.diagnostics
    );
    let cold_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut samples = Vec::new();
    for _ in 0..100 {
        let started = std::time::Instant::now();
        assert_eq!(
            fields(&editor::completion(&analysis, &uri, p)),
            [("limit".into(), "Int".into())],
            "{:?}",
            analysis.diagnostics
        );
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{}",
        serde_json::json!({"profile":"debug","modules":analysis.modules.len(),"source_bytes":analysis.sources.values().map(|s| s.text().len()).sum::<usize>(),"analysis_ms":analysis_ms,"cold_completion_ms":cold_ms,"analysis_and_first_completion_ms":analysis_ms+cold_ms,"repeat_samples":samples.len(),"repeat_p50_ms":samples[49],"repeat_p95_ms":samples[94],"repeat_max_ms":samples[99]})
    );
}

#[test]
fn cached_fields_respect_accessing_module_and_changed_visibility() {
    let f = Fixture::new();
    f.file("rava.toml", "[project]\nname='visibility'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='app.rava'\nLibrary='library.rava'\n");
    let (library, inside) = marked(
        "domain Library\npublic type Secret has\n  hidden of String\npublic def secret() ret Secret =\n  return Secret { hidden: \"private\" }\ndef inspect(secret of Secret) ret String =\n  return secret.█\n",
    );
    let (app, outside) = marked(
        "domain App\nimport Library as L\ndef inspect() ret String =\n  let value be call L.secret()\n  return value.█\n",
    );
    let library_uri = f.file("library.rava", &library);
    let app_uri = f.file("app.rava", &app);
    let mut workspace = ToolingWorkspace::default();
    workspace.open(&library_uri, 1, &library).unwrap();
    workspace.open(&app_uri, 1, &app).unwrap();
    let public = workspace.analyze(&app_uri).unwrap();
    assert_eq!(
        fields(&editor::completion(&public, &app_uri, outside)),
        [("hidden".into(), "String".into())]
    );
    let private = library.replace("public type Secret", "type Secret");
    workspace.change(&library_uri, 2, &private).unwrap();
    let changed = workspace.analyze(&app_uri).unwrap();
    let inside_uri = changed
        .domains
        .iter()
        .find(|(_, domain)| *domain == "Library")
        .unwrap()
        .0;
    for _ in 0..2 {
        assert_eq!(
            fields(&editor::completion(&changed, inside_uri, inside)),
            [("hidden".into(), "String".into())]
        );
        assert!(items(&editor::completion(&changed, &app_uri, outside)).is_empty());
    }
}

#[test]
fn established_receiver_survives_an_unrelated_invalid_signature() {
    let (_fixture, uri, analysis, cursor) = analyze(
        "type Sale has\n  amount of Int\ndef broken(value of Missing) ret Int =\n  return 0\ndef inspect(sale of Sale) ret Int =\n  return sale.█\n",
    );
    assert_eq!(
        fields(&editor::completion(&analysis, &uri, cursor)),
        [("amount".into(), "Int".into())]
    );
}

#[test]
fn parsed_subject_continuation_adds_no_editor_occurrence() {
    use rava_syntax::{Binary, ExprKind, RuleBody};
    let (_fixture, uri, analysis, written_subject) =
        analyze("rule valid for Int =\n  █it > 0 and is equal to 7\n");
    assert!(analysis.successful, "{:?}", analysis.diagnostics);
    let RuleBody::Predicate { expression, .. } = &analysis.modules[&uri].rules[0].body else {
        panic!("predicate rule");
    };
    let ExprKind::Binary(Binary::And, _, continuation) = &expression.kind else {
        panic!("conjunction");
    };
    let ExprKind::Binary(Binary::Equal, subject, _) = &continuation.kind else {
        panic!("continued equality");
    };
    assert!(matches!(&subject.kind, ExprKind::Name(name) if name == "it"));
    let source = &analysis.sources[&uri];
    let start = source.text().find("is equal to").unwrap();
    assert_eq!(subject.span.range(), start..start);
    assert_eq!(source.slice(subject.span).unwrap(), "");
    let mut without_synthetic = (*analysis).clone();
    let before = without_synthetic.facts.len();
    without_synthetic.facts.retain(|fact| {
        !(fact.kind == "reference"
            && fact.location.uri == uri
            && fact.location.bytes == (start..start))
    });
    assert!(
        without_synthetic.facts.len() < before,
        "retain an actual compiler-produced synthetic reference"
    );
    assert_eq!(
        editor::semantic_tokens(&analysis, &uri),
        editor::semantic_tokens(&without_synthetic, &uri)
    );
    assert_eq!(
        editor::document_highlights(&analysis, &uri, written_subject),
        editor::document_highlights(&without_synthetic, &uri, written_subject)
    );
    assert!(!analysis.definition(&uri, written_subject).is_null());
    for offset in [0, 3, 9] {
        let at = rava_tooling::workspace::location(
            source,
            source.span(start + offset..start + offset).unwrap(),
        )
        .unwrap()
        .start;
        assert_eq!(
            analysis.definition(&uri, at),
            without_synthetic.definition(&uri, at)
        );
        assert_eq!(
            editor::document_highlights(&analysis, &uri, at),
            editor::document_highlights(&without_synthetic, &uri, at)
        );
    }
}

#[test]
fn editing_the_second_label_selects_its_own_signature_parameter() {
    let (_fixture, uri, analysis, cursor) = analyze(
        "def combine(first x of Int, second y of Int) ret Int =\n  return x + y\ndef main() ret Int =\n  return call combine(first: 1, se█cond: 2)\n",
    );
    let completion = editor::completion(&analysis, &uri, cursor);
    let second = items(&completion)
        .iter()
        .find(|item| item["label"] == "second")
        .unwrap();
    assert_eq!(second["textEdit"]["newText"], "second");
    assert_eq!(
        editor::signature_help(&analysis, &uri, cursor)["activeParameter"],
        1
    );
}

#[test]
fn canonical_call_infers_generic_siblings_and_ranks_aliases() {
    let prelude = "alias Count to Int\ndef choose with any T(first left of T, second right of T) ret T =\n  return left\n";
    for arguments in ["first: count, second: █", "second: █, first: count"] {
        let source = format!(
            "{prelude}def inspect(count of Count, words of String) ret Int =\n  return call choose({arguments})\n"
        );
        let (_f, uri, analysis, cursor) = analyze(&source);
        let help = editor::signature_help(&analysis, &uri, cursor);
        assert!(
            help["signatures"][0]["label"]
                .as_str()
                .unwrap()
                .contains("first: Int, second: Int"),
            "{help}"
        );
        let completion = editor::completion(&analysis, &uri, cursor);
        let count = items(&completion)
            .iter()
            .find(|value| value["label"] == "count")
            .unwrap();
        let words = items(&completion)
            .iter()
            .find(|value| value["label"] == "words")
            .unwrap();
        assert_eq!(count["sortText"], "0:count", "{completion}");
        assert_eq!(words["sortText"], "1:words", "{completion}");
    }
}

#[test]
fn canonical_call_keeps_sound_siblings_beside_an_unresolved_argument() {
    let source = "def broken() ret Bool =\n  return 42\ndef choose with any T(first left of T, second right of T, third extra of T) ret T =\n  return left\ndef inspect(count of Int, words of String) ret Int =\n  return call choose(first: unknown, second: count, third: █\n";
    let (_f, uri, analysis, cursor) = analyze(source);
    let help = editor::signature_help(&analysis, &uri, cursor);
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("third: Int"),
        "{help}"
    );
    let completion = editor::completion(&analysis, &uri, cursor);
    assert!(
        items(&completion)
            .iter()
            .any(|item| item["label"] == "count" && item["sortText"] == "0:count"),
        "{completion}"
    );
}

#[test]
fn canonical_call_uses_function_effect_coercion() {
    let source = "def use(operation of Function (value of Int) ret (Int) requires [Console]) ret Unit =\n  return ()\ndef inspect(pure of Function (value of Int) ret (Int) requires [], network of Function (value of Int) ret (Int) requires [Network]) ret Unit =\n  return call use(operation: █\n";
    let (_f, uri, analysis, cursor) = analyze(source);
    let completion = editor::completion(&analysis, &uri, cursor);
    let rank = |name| {
        items(&completion)
            .iter()
            .find(|item| item["label"] == name)
            .unwrap()["sortText"]
            .clone()
    };
    assert_eq!(rank("pure"), "0:pure", "{completion}");
    assert_eq!(rank("network"), "1:network", "{completion}");
}

#[test]
fn canonical_nested_call_survives_following_declaration_and_utf16_positions() {
    let source = "# café 😀\r\ndef identity with any T(first left of T, second right of T) ret T =\r\n  return left\r\ndef outer(value of Int) ret Int =\r\n  return value\r\ndef inspect(count of Int, words of String) ret Int =\r\n  return call outer(value: call identity(first: count, second: █\r\ndef after() ret Int =\r\n  return 42\r\n";
    let (_f, uri, analysis, cursor) = analyze(source);
    let help = editor::signature_help(&analysis, &uri, cursor);
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("identity\n(first: Int, second: Int)"),
        "{help}"
    );
    assert!(
        analysis.modules[&uri]
            .functions
            .iter()
            .any(|f| f.name == "after")
    );
    assert!(!analysis.successful);
}

#[test]
fn canonical_call_distinguishes_same_spelling_from_different_modules() {
    let f = Fixture::new();
    f.file("rava.toml", "[project]\nname='calls'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='app.rava'\nFirst='first.rava'\nSecond='second.rava'\n");
    f.file("first.rava", "domain First\npublic closed type Item has\n  amount of Int\npublic def consume(value of Item) ret Int =\n  return value.amount\n");
    f.file(
        "second.rava",
        "domain Second\npublic type Item has\n  amount of Int\n",
    );
    let (text, cursor) = marked(
        "domain App\nimport First as F\nimport Second as S\ndef inspect(right of F.Item, wrong of S.Item) ret Int =\n  return call F.consume(value: █\n",
    );
    let uri = f.file("app.rava", &text);
    let mut workspace = ToolingWorkspace::default();
    workspace.open(&uri, 1, &text).unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    let completion = editor::completion(&analysis, &uri, cursor);
    let rank = |name| {
        items(&completion)
            .iter()
            .find(|item| item["label"] == name)
            .unwrap()["sortText"]
            .clone()
    };
    assert_eq!(rank("right"), "0:right", "{completion}");
    assert_eq!(rank("wrong"), "1:wrong", "{completion}");
    assert!(!completion.to_string().contains("amount"), "{completion}");
    let changed = text.replace(
        "right of F.Item, wrong of S.Item",
        "right of S.Item, wrong of F.Item",
    );
    workspace.change(&uri, 2, &changed).unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    let completion = editor::completion(&analysis, &uri, cursor);
    assert!(
        items(&completion)
            .iter()
            .any(|item| item["label"] == "wrong" && item["sortText"] == "0:wrong"),
        "{completion}"
    );
    assert_eq!(std::fs::read_to_string(f.0.join("app.rava")).unwrap(), text);
}

#[test]
fn canonical_call_keeps_distinct_validated_rule_identities() {
    let source = "rule first name for String =\n  it != \"\"\nrule second name for String =\n  it != \"\"\ndef use(value of Validated of String by first name) ret Unit =\n  return ()\ndef inspect(right of Validated of String by first name, wrong of Validated of String by second name, raw of String) ret Unit =\n  return call use(value: █\n";
    let (_f, uri, analysis, cursor) = analyze(source);
    let completion = editor::completion(&analysis, &uri, cursor);
    for (name, expected) in [("right", "0:right"), ("wrong", "1:wrong"), ("raw", "1:raw")] {
        let item = items(&completion)
            .iter()
            .find(|item| item["label"] == name)
            .unwrap();
        assert_eq!(item["sortText"], expected, "{completion}");
    }
}

#[test]
fn canonical_call_checks_generic_capability_obligations() {
    let source = "closed type Hidden has\n  value of Int\ndef accept with any T(value of T) ret Unit where T supports order =\n  return ()\ndef inspect(number of Int, hidden of Hidden) ret Unit =\n  return call accept(value: █\n";
    let (_f, uri, analysis, cursor) = analyze(source);
    let completion = editor::completion(&analysis, &uri, cursor);
    for (name, expected) in [("number", "0:number"), ("hidden", "1:hidden")] {
        let item = items(&completion)
            .iter()
            .find(|item| item["label"] == name)
            .unwrap();
        assert_eq!(item["sortText"], expected, "{completion}");
    }
}

#[test]
fn canonical_call_reuses_resolved_headers_beside_inferred_constants() {
    let source = "let size be 42\ndef choose with any T(first left of T, second right of T) ret T =\n  return left\ndef inspect(count of Int, words of String) ret Int =\n  return call choose(first: count, second: █\n";
    let (_f, uri, analysis, cursor) = analyze(source);
    let help = editor::signature_help(&analysis, &uri, cursor);
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("second: Int"),
        "{help}"
    );
    let completion = editor::completion(&analysis, &uri, cursor);
    assert!(
        items(&completion)
            .iter()
            .any(|item| item["label"] == "count" && item["sortText"] == "0:count"),
        "{completion}"
    );
}

#[test]
fn private_sibling_projection_cannot_supply_a_call_type() {
    let f = Fixture::new();
    f.file("rava.toml", "[project]\nname='calls'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='app.rava'\nModel='model.rava'\n");
    let model = "domain Model\npublic closed type Account has\n  secret of String\n";
    let model_uri = f.file("model.rava", model);
    let (text, cursor) = marked(
        "domain App\nimport Model as M\ndef discard with any T(first left of T, second right of T) ret Unit =\n  return ()\ndef inspect(account of M.Account, words of String, count of Int) ret Unit =\n  return call discard(first: account.secret, second: █\n",
    );
    let uri = f.file("app.rava", &text);
    let mut workspace = ToolingWorkspace::default();
    workspace.open(&uri, 1, &text).unwrap();
    workspace.open(&model_uri, 1, model).unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    let help = editor::signature_help(&analysis, &uri, cursor);
    assert!(!help.to_string().contains("first: String"), "{help}");
    workspace
        .change(&model_uri, 2, &model.replace("closed type", "type"))
        .unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    let help = editor::signature_help(&analysis, &uri, cursor);
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("first: String, second: String"),
        "{help}"
    );
    assert_eq!(
        std::fs::read_to_string(f.0.join("model.rava")).unwrap(),
        model
    );
}
