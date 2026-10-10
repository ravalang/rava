//! Source-facing package failures retain readable names and original locations.
use super::*;
use rava_source::{
    Diagnostic,
    diagnostic::FactValue,
    identity::{SymbolKey, SymbolKind},
};

const LIBRARY: &str = "domain Library\npublic type Token has\n  value of Int\npublic def make() ret Token =\n  return Token {value: 42}\npublic def read(value of Token) ret Int =\n  return value.value\ndef hidden(value of Token) ret Int =\n  return value.value\n";

#[test]
fn semantic_facts_keep_authored_names_and_original_definition_spans() {
    let fixture = Fixture::new();
    fixture.library("library", "Library", LIBRARY);
    fixture.app(
        &[("Lib", "library")],
        "domain App\nimport Lib.Library as Items\ndef main() ret Int =\n  return call Items.read(value: call Items.make())\n",
    );
    let package = fixture.load();
    let program = package.compile(None).unwrap();
    let facts = program.semantic_facts();
    assert!(!format!("{facts:?}").contains("$rava_link$"));
    for name in ["Token", "Token.value", "make", "read", "hidden", "main"] {
        assert!(
            facts.iter().any(|fact| {
                fact.kind == rava_core::SemanticFactKind::Declaration && fact.identity == name
            }),
            "missing {name}: {facts:?}"
        );
    }
    for name in ["Items.read", "Items.make"] {
        let call = facts
            .iter()
            .find(|fact| fact.kind == rava_core::SemanticFactKind::Call && fact.identity == name)
            .unwrap();
        let definition = call.definition.unwrap();
        assert!(package.sources().iter().any(|source| {
            source.name().ends_with("/library/main.rava")
                && source
                    .slice(definition)
                    .is_ok_and(|text| text.starts_with(name.rsplit('.').next().unwrap()))
        }));
    }
}
fn failure(body: &str) -> (Fixture, Package, Vec<Diagnostic>) {
    let fixture = Fixture::new();
    fixture.library("library", "Library", LIBRARY);
    fixture.app(
        &[("Lib", "library")],
        &format!("# café\r\ndomain App\r\nimport Lib.Library as Items\r\n{body}"),
    );
    let package = fixture.load();
    let errors = package.compile(None).unwrap_err();
    for error in &errors {
        assert!(!format!("{error:?}").contains("$rava_link$"), "{error:?}");
        for label in &error.labels {
            assert!(
                package
                    .resolved_sources()
                    .unwrap()
                    .sources()
                    .iter()
                    .any(|source| source.snapshot().slice(label.span).is_ok()),
                "{label:?}"
            );
        }
        if let Some(explanation) = &error.explanation {
            explanation.validate().unwrap();
        }
    }
    (fixture, package, errors)
}
#[test]
fn imported_types_are_readable_across_argument_field_and_control_failures() {
    for (body, code, expected) in [
        (
            "def main() ret Int =\r\n  return call Items.read()\r\n",
            "E_LABEL",
            "Items.Token",
        ),
        (
            "def main() ret Int =\r\n  let token be call Items.make()\r\n  return token.missing\r\n",
            "E_TYPE",
            "Items.Token",
        ),
        (
            "def main() ret Items.Token =\r\n  let token be call Items.make()\r\n",
            "E_MISSING_RETURN",
            "Items.Token",
        ),
        (
            "def main() ret Int =\r\n  return call Items.read(value: true)\r\n",
            "E_TYPE",
            "Items.Token",
        ),
    ] {
        let (_, _, errors) = failure(body);
        let error = errors
            .iter()
            .find(|d| d.code == code)
            .unwrap_or_else(|| panic!("{errors:?}"));
        assert!(format!("{error:?}").contains(expected), "{error:?}");
    }
}
#[test]
fn compared_dependency_types_keep_their_selected_aliases() {
    let fixture = Fixture::new();
    fixture.library("left", "Library", LIBRARY);
    fixture.library(
        "right",
        "Library",
        &LIBRARY.replace("value: 42", "value: 43"),
    );
    fixture.app(&[("Left", "left"), ("Right", "right")], "domain App\nimport Left.Library as LeftItems\nimport Right.Library as RightItems\ndef main() ret Int =\n  return call RightItems.read(value: call LeftItems.make())\n");
    let errors = fixture.load().compile(None).unwrap_err();
    let text = format!("{errors:?}");
    assert!(
        text.contains("RightItems.Token") && text.contains("LeftItems.Token"),
        "{text}"
    );
    assert!(!text.contains("$rava_link$"), "{text}");
}
#[test]
fn equal_fallback_names_keep_package_instance_distinctions() {
    let fixture = Fixture::new();
    fixture.library("left", "Library", LIBRARY);
    fixture.library(
        "right",
        "Library",
        &LIBRARY.replace("value: 42", "value: 43"),
    );
    for (directory, leaf) in [("left-facade", "left"), ("right-facade", "right")] {
        fixture.put(&format!("{directory}/rava.toml"), &format!("{PROJECT}[package]\nname='facade'\nversion='1.0.0'\nexports=['Gateway']\n[modules]\nGateway='main.rava'\n[dependencies.Leaf]\npath='../{leaf}/rava.toml'\n"));
        fixture.put(&format!("{directory}/main.rava"), "domain Gateway\nimport Leaf.Library as Items\npublic def make() ret Items.Token =\n  return call Items.make()\npublic def read(value of Items.Token) ret Int =\n  return call Items.read(value: value)\n");
    }
    fixture.app(&[("Left", "left-facade"), ("Right", "right-facade")], "domain App\nimport Left.Gateway as LeftGate\nimport Right.Gateway as RightGate\ndef main() ret Int =\n  return call RightGate.read(value: call LeftGate.make())\n");
    let package = fixture.load();
    let errors = package.compile(None).unwrap_err();
    let error = errors.iter().find(|e| e.code == "E_TYPE").unwrap();
    let text = format!("{error:?}");
    assert!(text.contains("Library.Token (from library"), "{text}");
    assert!(!text.contains("$rava_link$"), "{text}");
    for directory in ["left", "right"] {
        let ModuleIdentity::Local { instance, .. } = owner(&package, directory) else {
            panic!("local instance expected")
        };
        assert!(text.contains(&instance[..12]), "{text}");
        assert!(
            error.labels.iter().any(|label| {
                !label.primary
                    && package
                        .resolved_sources()
                        .unwrap()
                        .sources()
                        .iter()
                        .any(|source| {
                            source
                                .snapshot()
                                .name()
                                .ends_with(&format!("/{directory}/main.rava"))
                                && source.snapshot().slice(label.span).is_ok()
                        })
            }),
            "{error:?}"
        );
    }
}
#[test]
fn field_suggestions_retain_authored_edit_text_and_displayed_owner() {
    let (_, _, errors) = failure(
        "def main() ret Int =\r\n  let token be call Items.make()\r\n  return token.valu\r\n",
    );
    let explanation = errors
        .iter()
        .find_map(|d| {
            d.explanation.as_ref().filter(|e| {
                e.proposals
                    .iter()
                    .any(|p| p.edits.iter().any(|edit| edit.replacement == "value"))
            })
        })
        .expect("field repair");
    assert!(
        explanation
            .facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Shape { owner, .. } if owner == "Items.Token"))
    );
    assert!(
        explanation
            .proposals
            .iter()
            .flat_map(|p| &p.edits)
            .all(|e| !e.replacement.contains("$rava_link$"))
    );
}
#[test]
fn authored_linker_looking_text_keeps_its_exact_value() {
    let fixture = Fixture::new();
    fixture.library("library", "Library", LIBRARY);
    fixture.app(&[("Lib", "library")], "domain App\nimport Lib.Library as Items\ndef main() ret String =\n  return \"$rava_link$17.Token café\"\n");
    assert_eq!(run(&fixture.load()), "$rava_link$17.Token café\n");
}
#[test]
fn invalid_narrative_subject_names_remain_authored() {
    let fixture = Fixture::new();
    fixture.app(
        &[],
        "domain App\nnoun people names Int\ndef main() ret Int =\n  return 0\n",
    );
    let errors = fixture.load().compile(None).unwrap_err();
    let error = errors.iter().find(|e| e.code == "E_VOCABULARY").unwrap();
    assert!(error.message.contains("`people`"), "{error:?}");
    assert!(!format!("{errors:?}").contains("$rava_link$"), "{errors:?}");
}
#[test]
fn canonical_entry_selects_only_the_exact_application_function() {
    let fixture = Fixture::new();
    fixture.library(
        "library",
        "Library",
        "domain Library\npublic def chosen() ret Int =\n  return 99\n",
    );
    fixture.app(&[("Lib", "library")], "domain App\nimport Lib.Library as Items\ndef chosen() ret Int =\n  return 42\ndef main() ret Int =\n  return 0\n");
    let package = fixture.load();
    let key = SymbolKey {
        module: owner(&package, "app"),
        kind: SymbolKind::Function,
        name: vec!["chosen".into()],
    };
    let program = package.compile_entry(&key).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "42\n"
    );
    let (_, calls) = package.linked_for_selection(true, None, false).unwrap();
    let dependency = owner(&package, "library");
    let linked_dependency = calls
        .symbols
        .iter()
        .find_map(|((kind, name), origin)| {
            (*kind == SymbolKind::Function
                && origin.key.module == dependency
                && origin.key.name == ["chosen"])
            .then_some(name)
        })
        .unwrap();
    let errors = package.compile(Some(linked_dependency)).unwrap_err();
    assert!(errors.iter().any(|e| e.code == "E_ENTRY"), "{errors:?}");
    assert!(!format!("{errors:?}").contains("$rava_link$"));
    for fact in errors
        .iter()
        .filter_map(|d| d.explanation.as_ref())
        .flat_map(|e| &e.facts)
    {
        if let FactValue::Alternatives { names, .. } = &fact.value {
            assert!(
                names.iter().all(|name| name.starts_with("App.")),
                "{names:?}"
            );
        }
    }
    for changed in [
        SymbolKey {
            module: owner(&package, "library"),
            ..key.clone()
        },
        SymbolKey {
            kind: SymbolKind::Record,
            ..key.clone()
        },
        SymbolKey {
            name: vec!["missing".into()],
            ..key.clone()
        },
    ] {
        let errors = package.compile_entry(&changed).unwrap_err();
        assert!(errors.iter().any(|e| e.code == "E_ENTRY"), "{errors:?}");
        assert!(!format!("{errors:?}").contains("$rava_link$"));
    }
}
