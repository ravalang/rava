//! Original-source guidance for closed types and comparison declarations.
use rava_compiler::package::Package;
use rava_diagnostics::{Sources, diagnostic_json, human};
use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const BASE: &str = "closed type Token has\n  value of Int\n  supports equality using function token key\ndef token key(from token of Token) ret Int =\n  return token.value\ndef main() ret Int =\n  return 42\n";

fn failure(text: &str, code: &str) -> (Arc<SourceSnapshot>, Diagnostic) {
    let source = SourceStore::default()
        .add(
            "concept-guidance.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    let diagnostic = errors
        .into_iter()
        .find(|d| d.code == code)
        .unwrap_or_else(|| panic!("missing {code}: {text}"));
    diagnostic.explanation.as_ref().unwrap().validate().unwrap();
    for label in &diagnostic.labels {
        source.slice(label.span).unwrap();
    }
    for fact in &diagnostic.explanation.as_ref().unwrap().facts {
        if let Some(span) = fact.origin {
            source.slice(span).unwrap();
        }
    }
    (source, diagnostic)
}
fn plain(source: &SourceSnapshot, diagnostic: &Diagnostic) -> String {
    human(diagnostic, &Sources::new([source]), false)
}
fn unstyle(value: &str) -> String {
    let mut chars = value.chars();
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            assert_eq!(chars.next(), Some('['));
            for code in chars.by_ref() {
                if code == 'm' {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[test]
fn missing_key_and_capability_use_the_exact_grammar_slot_after_unicode_and_crlf() {
    let prefix =
        "def title() ret String =\n  return \"café 🌱\"\nclosed type Token has\n  value of Int\n";
    for (clause, slot) in [
        ("Token supports equality using function", "key function"),
        ("Token supports", "equality or order"),
    ] {
        for ending in ["", "\n", "\r\n"] {
            let text = format!("{}{clause}{ending}", prefix.replace('\n', "\r\n"));
            let (source, diagnostic) = failure(&text, "E_PARSE");
            let span = diagnostic
                .labels
                .iter()
                .find(|label| label.primary)
                .unwrap()
                .span;
            assert!(span.range().is_empty());
            assert_eq!(span.range().start, text.len() - ending.len());
            assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f|
                matches!(&f.value, FactValue::Insertion { expected: Some(expected) } if expected == slot)
                && f.origin == Some(span)));
            let rendered = plain(&source, &diagnostic);
            assert!(
                rendered.contains(&format!("{clause} ⟨{slot}⟩")),
                "{rendered}"
            );
            assert!(!rendered.contains("⟨expression⟩"));
            assert!(!rendered.contains('^'));
            let position = source.position(span.range().start).unwrap();
            let json = diagnostic_json(&Sources::new([source.as_ref()]), &diagnostic);
            assert_eq!(json["labels"][0]["line"], position.line);
            assert_eq!(json["labels"][0]["column"], position.byte_column);
        }
    }
}

#[test]
fn missing_required_words_anchor_before_the_following_token() {
    for (from, to, word) in [
        ("equality using function", "equality function", "using"),
        ("using function token key", "using token key", "function"),
    ] {
        let text = BASE.replacen(from, to, 1);
        let (source, diagnostic) = failure(&text, "E_PARSE");
        let span = diagnostic.labels[0].span;
        assert!(span.range().is_empty());
        let following = if word == "using" {
            "function token key"
        } else {
            "token key"
        };
        assert_eq!(span.range().start, text.find(following).unwrap());
        assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f|
            matches!(&f.value, FactValue::Insertion { expected: Some(expected) } if expected == word)));
        assert!(plain(&source, &diagnostic).contains(&format!("⟨{word}⟩")));
    }
}

#[test]
fn duplicate_associations_keep_both_sites_and_explain_one_selection_per_type() {
    let declaration = "closed type Token has\n  value of Int\n";
    let function = "def token key(from token of Token) ret Int =\n  return token.value\ndef main() ret Int =\n  return 42\n";
    for clauses in [
        "  supports equality using function token key\nToken supports equality using function token key\n",
        "Token supports equality using function token key\nfor Token\n  supports order using function token key\n",
        "  supports equality using function token key\nalias Alias to Token\nAlias supports equality using function token key\n",
    ] {
        let text = format!("{declaration}{clauses}{function}");
        let (source, diagnostic) = failure(&text, "E_TYPE");
        assert_eq!(
            diagnostic.explanation.as_ref().unwrap().reason,
            Reason::DuplicateDeclaration
        );
        let primary = diagnostic.labels.iter().find(|l| l.primary).unwrap();
        let previous = diagnostic.labels.iter().find(|l| !l.primary).unwrap();
        assert!(source.slice(primary.span).unwrap().starts_with("supports"));
        assert!(source.slice(previous.span).unwrap().starts_with("supports"));
        assert!(previous.span.range().start < primary.span.range().start);
        let rendered = plain(&source, &diagnostic);
        assert!(
            rendered.contains("already has a comparison selection"),
            "{rendered}"
        );
        assert!(
            rendered.contains("Keep one `supports` clause"),
            "{rendered}"
        );
        assert!(!rendered.contains("distinct name"), "{rendered}");
        assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f|
            matches!(&f.value, FactValue::Requirement {detail,..} if detail.contains("one comparison selection"))));
    }
}

#[test]
fn key_parameter_mismatch_shows_the_actual_signature_and_expected_owner() {
    let text = BASE
        .replace("from token of Token", "from token of Int")
        .replace("return token.value", "return token");
    let (source, diagnostic) = failure(&text, "E_TYPE");
    let facts = &diagnostic.explanation.as_ref().unwrap().facts;
    assert!(facts.iter().any(|f| matches!(&f.value, FactValue::Signature {name,parameters,result,effects}
        if name == "token key" && parameters == &[("from".into(),"Int".into())] && result == "Int" && effects.is_empty())));
    assert!(
        facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::ExpectedType {value,..} if value == "Token"))
    );
    assert!(
        facts
            .iter()
            .all(|f| !matches!(&f.value, FactValue::ActualType(ty) if ty == "source concept"))
    );
    let rendered = plain(&source, &diagnostic);
    assert!(
        rendered.contains("must accept a whole `Token` value"),
        "{rendered}"
    );
    assert!(
        rendered.contains("Function (from of Int) ret (Int) requires []"),
        "{rendered}"
    );
    assert!(rendered.contains("sole labelled parameter"), "{rendered}");
    assert_eq!(
        source.slice(diagnostic.labels[0].span).unwrap(),
        "token key"
    );
}

#[test]
fn generic_key_failures_identify_the_failed_correspondence() {
    let prefix = "closed type Box with any A, B has\n  value of A\n  supports equality using function box key\n";
    for (signature, expected) in [
        (
            "with any T(from box of Box of (T, T)) ret Int",
            "declares 2 type parameters",
        ),
        (
            "with any T, U(from box of Box of (T, T)) ret Int",
            "more than once",
        ),
        (
            "with any T, U(from box of Box of (Int, U)) ret Int",
            "keep every type argument",
        ),
        (
            "with any T, U(from box of Box of (List of T, U)) ret Int",
            "keep every type argument",
        ),
        (
            "with any T, U(from box of Box of (T, U), extra of Int) ret Int",
            "takes 2 parameters",
        ),
    ] {
        let text = format!(
            "{prefix}def box key {signature} =\n  return 0\ndef main() ret Int =\n  return 42\n"
        );
        let (source, diagnostic) = failure(&text, "E_TYPE");
        let rendered = plain(&source, &diagnostic);
        assert!(rendered.contains(expected), "{rendered}");
        assert!(rendered.contains("Declared signature:"), "{rendered}");
        assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f|
            matches!(&f.value,FactValue::ExpectedType {value,..} if value.contains("Box") && value.contains('A') && value.contains('B'))));
    }
}

#[test]
fn effectful_key_names_its_required_effect_and_original_declaration() {
    let text = BASE.replace(
        "ret Int =\n  return token.value",
        "ret Int requires [FileRead] =\n  return token.value",
    );
    let (source, diagnostic) = failure(&text, "E_EFFECT");
    assert_eq!(
        diagnostic.explanation.as_ref().unwrap().reason,
        Reason::RequiredEffects
    );
    assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f|
        matches!(&f.value, FactValue::Effects {required,available} if required == &["FileRead"] && available.is_empty())));
    let related = diagnostic.labels.iter().find(|l| !l.primary).unwrap();
    assert_eq!(source.slice(related.span).unwrap(), "requires [FileRead]");
    let rendered = plain(&source, &diagnostic);
    assert!(
        rendered.contains("`token key` requires FileRead"),
        "{rendered}"
    );
    assert!(
        rendered.contains("pure key") && rendered.contains("Token"),
        "{rendered}"
    );
}

#[test]
fn concept_guidance_uses_shared_intent_first_numbered_and_color_aware_frames() {
    let text = BASE
        .replace("from token of Token", "from token of Int")
        .replace("return token.value", "return token");
    let (source, diagnostic) = failure(&text, "E_TYPE");
    let sources = Sources::new([source.as_ref()]);
    let plain = human(&diagnostic, &sources, false);
    let color = human(&diagnostic, &sources, true);
    assert!(plain.starts_with(diagnostic.message.as_ref()));
    assert!(plain.lines().any(|line| line.starts_with(" 3  ")));
    assert!(!plain.contains("E_TYPE") && !plain.contains('\x1b'));
    assert!(color.starts_with("\x1b[1m"));
    assert!(color.contains("\x1b[31m"));
    assert_eq!(unstyle(&color), plain);
}

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Project(PathBuf);
impl Project {
    fn new(model: &str, app: &str) -> Self {
        let directory = std::env::temp_dir().join(format!(
            "rava-concept-guidance-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("rava.toml"),"[project]\nname='guidance'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n").unwrap();
        fs::write(directory.join("model.rava"), model).unwrap();
        fs::write(directory.join("app.rava"), app).unwrap();
        Self(directory)
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn consumer_guidance_keeps_hidden_members_and_factory_arguments_private() {
    let model = "domain Model\npublic closed type Account has\n  hidden_balance of Int\n  and hidden_pin of String\n  supports equality using function private account key\ndef private account key(from account of Account) ret Int =\n  return account.hidden_balance\npublic closed type Decision is either\n  Granted with Account\n  or HiddenReview with String\npublic def account() ret Account =\n  return Account {hidden_balance: 42, hidden_pin: \"pin\"}\npublic def decision() ret Decision =\n  return Decision.Granted with call account()\n";
    for body in [
        "  let account be call M.account()\n  return account.unknown_field\n",
        "  let account be M.Account {unknown_field: 1}\n  return 0\n",
        "  let decision be call M.decision()\n  return when decision\n    is M.Decision.Granted with account then\n      yield 1\n    otherwise\n      yield 0\n",
    ] {
        let app = format!("domain App\nimport Model as M\ndef main() ret Int =\n{body}");
        let project = Project::new(model, &app);
        let package = Package::load(&project.0.join("rava.toml")).unwrap();
        let errors = package.compile(None).unwrap_err();
        let diagnostic = errors.iter().find(|d| d.code == "E_PRIVATE").unwrap();
        let sources = Sources::new(package.modules.values().map(|m| m.source.as_ref()));
        let rendered = human(diagnostic, &sources, false);
        let machine = diagnostic_json(&sources, diagnostic).to_string();
        for hidden in [
            "hidden_balance",
            "hidden_pin",
            "HiddenReview",
            "private account key",
        ] {
            assert!(!rendered.contains(hidden), "{rendered}");
            assert!(!machine.contains(hidden), "{machine}");
        }
        assert!(
            diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .proposals
                .is_empty()
        );
        let primary = diagnostic.labels.iter().find(|l| l.primary).unwrap();
        assert_eq!(
            primary.span.file(),
            package.modules[&rava_source::identity::ModuleIdentity::Project {
                domain: "App".into()
            }]
                .source
                .file()
        );
        for label in diagnostic.labels.iter().filter(|l| !l.primary) {
            let text = sources.get(label.span).unwrap().slice(label.span).unwrap();
            assert!(matches!(text, "Account" | "Decision"), "{text}");
        }
    }
}

#[test]
fn key_spelling_hints_require_the_checked_generic_bijection_and_purity() {
    let prefix = "closed type Box with any A, B has\n  value of A\n  supports equality using function box ke\n";
    for (signature, eligible) in [
        ("with any T, U(from box of Box of (T, U)) ret Int", true),
        ("with any T, U(from box of Box of (U, T)) ret Int", true),
        ("with any T, U(from box of Box of (T, T)) ret Int", false),
        ("with any T, U(from box of Box of (Int, U)) ret Int", false),
        (
            "with any T, U(from box of Box of (List of T, U)) ret Int",
            false,
        ),
        (
            "with any T, U(from box of Box of (T, U)) ret Int requires [State]",
            false,
        ),
    ] {
        let text = format!(
            "{prefix}def box key {signature} =\n  return 0\ndef main() ret Int =\n  return 42\n"
        );
        let (_, diagnostic) = failure(&text, "E_SCOPE");
        let proposals = &diagnostic.explanation.as_ref().unwrap().proposals;
        assert_eq!(
            proposals
                .iter()
                .flat_map(|p| &p.edits)
                .any(|edit| edit.replacement == "box key"),
            eligible,
            "{diagnostic:?}"
        );
    }
}

#[test]
fn key_spelling_hints_prove_the_requested_result_capability() {
    for (capability, result, bound, value, eligible) in [
        ("order", "Bool", "", "true", false),
        ("equality", "Bool", "", "true", true),
        ("order", "Int", "", "0", true),
        ("equality", "T", "", "box.value", false),
        (
            "equality",
            "T",
            " where T supports equality",
            "box.value",
            true,
        ),
        (
            "order",
            "T",
            " where T supports equality",
            "box.value",
            false,
        ),
        ("order", "T", " where T supports order", "box.value", true),
    ] {
        let text = format!(
            "closed type Box with any T has\n  value of T\n  supports {capability} using function box ke\ndef box key with any T(from box of Box of (T)) ret {result}{bound} =\n  return {value}\ndef main() ret Int =\n  return 42\n"
        );
        let (_, diagnostic) = failure(&text, "E_SCOPE");
        assert_eq!(
            diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .proposals
                .iter()
                .flat_map(|p| &p.edits)
                .any(|edit| edit.replacement == "box key"),
            eligible,
            "{diagnostic:?}"
        );
    }
    for result in ["Cell of (Int)", "Function () ret (Int) requires []"] {
        let text = format!(
            "closed type Box has\n  value of {result}\n  supports equality using function box ke\ndef box key(from box of Box) ret {result} =\n  return box.value\ndef main() ret Int =\n  return 42\n"
        );
        let (_, diagnostic) = failure(&text, "E_SCOPE");
        assert!(
            diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .proposals
                .is_empty(),
            "{diagnostic:?}"
        );
    }
}
