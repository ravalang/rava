use super::*;
use crate::configured_fixture::Fixture;

fn bytes<'a>(analysis: &'a Analysis, at: &Location) -> &'a str {
    let source = &analysis.sources[&at.uri];
    source
        .slice(source.span(at.bytes.clone()).unwrap())
        .unwrap()
}

#[test]
fn configured_parameter_labels_and_calls_keep_local_and_standard_originals() {
    for standard in [false, true] {
        let fixture = Fixture::new(standard);
        let imports = if standard {
            "import Rava.String as Strings\r\n"
        } else {
            ""
        };
        let call = if standard {
            "  let count be call Strings.utf8 byte count(of: \"é\")\r\n"
        } else {
            ""
        };
        fixture.put(
            "app.rava",
            &format!(
                "domain App\r\n# Café 😀\r\n{imports}\
                 def answer(of amount of Int) ret Int =\r\n  return amount\r\n\
                 def untouched with any T(from input of T) ret T =\r\n  return input\r\n\
                 def main() ret Int =\r\n{call}  \
                   let closure be function(from item of Int) ret Int =\r\n    return item\r\n  \
                   return call answer(of: call closure(from: 42))\r\n"
            ),
        );
        fixture.lock(None);
        let mut workspace = ToolingWorkspace::with_standard_context(fixture.standard.clone());
        workspace
            .set_project_roots(std::slice::from_ref(&fixture.root))
            .unwrap();
        workspace
            .set_toolchain(Some(&fixture.selection), None)
            .unwrap();
        let uri = fixture.uri("app.rava");
        let analysis = workspace.analyze(&uri).unwrap();
        assert!(analysis.successful);
        for (label, binding) in [("of", "amount"), ("from", "input"), ("from", "item")] {
            assert!(analysis.facts.iter().any(|fact| {
                fact.role() == "argument_label"
                    && fact.location.uri == uri
                    && bytes(&analysis, &fact.location) == label
                    && fact.definition.as_ref().is_some_and(|definition| {
                        definition.uri == uri && bytes(&analysis, definition) == binding
                    })
            }));
        }
        assert!(analysis.facts.iter().any(|fact| {
            fact.role() == "argument_label"
                && fact.location.uri == uri
                && bytes(&analysis, &fact.location).starts_with("of: call closure")
                && fact.definition.as_ref().is_some_and(|definition| {
                    definition.uri == uri && bytes(&analysis, definition) == "amount"
                })
        }));
        if standard {
            assert!(analysis.facts.iter().any(|fact| {
                fact.role() == "argument_label"
                    && fact.location.uri == uri
                    && bytes(&analysis, &fact.location) == "of: \"é\""
                    && fact.definition.as_ref().is_some_and(|definition| {
                        definition.uri != uri
                            && analysis.sources[&definition.uri]
                                .name()
                                .starts_with(fixture.root.join("standard").to_str().unwrap())
                            && bytes(&analysis, definition) == "value"
                    })
            }));
            assert!(analysis.facts.iter().any(|fact| {
                fact.role() == "argument_label"
                    && fact.location.uri != uri
                    && bytes(&analysis, &fact.location) == "of"
                    && fact.definition.as_ref().is_some_and(|definition| {
                        definition.uri == fact.location.uri
                            && bytes(&analysis, definition) == "value"
                    })
            }));
        }
    }
}

#[test]
fn declaration_fallback_requires_exact_parameter_target_and_original_revision() {
    let mut store = SourceStore::default();
    let input = b"def answer(of amount of Int) ret Int =\n  return amount\n";
    let source = store
        .add("/tmp/labels.rava", input, SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    let fact = program
        .semantic_facts()
        .iter()
        .find(
            |fact| matches!(&fact.details, Details::Reference { role } if role == "argument_label"),
        )
        .unwrap();
    let definition = fact.definition.unwrap();
    let uri = "file:///tmp/labels.rava";
    let view = Source {
        id: original(fact.span),
        uri,
        snapshot: &source,
    };
    let mut analysis = Analysis::default();
    assert!(!parameter_label(&analysis, fact, view, &[definition]));
    assert!(!parameter_label(&analysis, fact, view, &[]));
    let syntax = rava_syntax::parse(&source).unwrap();
    analysis.modules.insert(uri.into(), Arc::new(syntax));
    assert!(parameter_label(&analysis, fact, view, &[definition]));
    assert!(parameter_label(&analysis, fact, view, &[]));
    let foreign = store
        .add("/tmp/equal-labels.rava", input, SourceLimit::default())
        .unwrap();
    let mut corrupted = fact.clone();
    corrupted.definition = Some(foreign.span(definition.range()).unwrap());
    assert!(!parameter_label(&analysis, &corrupted, view, &[definition]));
    corrupted.definition = Some(source.span(4..10).unwrap());
    assert!(!parameter_label(&analysis, &corrupted, view, &[definition]));
    corrupted = fact.clone();
    corrupted.details = Details::Reference {
        role: "callable_label".into(),
    };
    assert!(!parameter_label(&analysis, &corrupted, view, &[definition]));
    let revised = store
        .revise(source.file(), input, SourceLimit::default())
        .unwrap();
    assert!(!parameter_label(
        &analysis,
        fact,
        Source {
            id: PhysicalSourceId::of(&revised),
            uri,
            snapshot: &revised,
        },
        &[definition]
    ));
}

#[test]
fn declaration_fallback_rejects_an_earlier_label_and_missing_origin_forward_call() {
    let mut store = SourceStore::default();
    let input = b"def main() ret Int =\n  return call answer(of: 42)\ndef answer(of amount of Int) ret Int =\n  return amount\n";
    let source = store
        .add("/tmp/forward-labels.rava", input, SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    let uri = "file:///tmp/forward-labels.rava";
    let view = Source {
        id: PhysicalSourceId::of(&source),
        uri,
        snapshot: &source,
    };
    let facts = program.semantic_facts();
    let declared = facts
        .iter()
        .find(|fact| {
            matches!(&fact.details, Details::Reference { role } if role == "argument_label")
                && source.slice(fact.span).unwrap() == "of"
                && fact
                    .definition
                    .is_some_and(|definition| source.slice(definition).unwrap() == "amount")
        })
        .unwrap();
    let definition = declared.definition.unwrap();
    let mut analysis = Analysis::default();
    analysis
        .modules
        .insert(uri.into(), Arc::new(rava_syntax::parse(&source).unwrap()));
    assert!(parameter_label(&analysis, declared, view, &[definition]));
    let call = facts
        .iter()
        .find(|fact| {
            matches!(&fact.details, Details::Reference { role } if role == "argument_label")
                && fact.span.range().start < declared.span.range().start
        })
        .unwrap();
    // This is the same label fact which would reach the fallback if its call
    // origin were absent. A later checked parameter target cannot admit it.
    assert!(!parameter_label(&analysis, call, view, &[definition]));
    let mut earlier = declared.clone();
    earlier.span = source
        .span(call.span.range().start..call.span.range().start + 2)
        .unwrap();
    assert_eq!(source.slice(earlier.span).unwrap(), earlier.identity);
    assert!(!parameter_label(&analysis, &earlier, view, &[definition]));
    earlier.span = source.span(4..8).unwrap();
    assert!(!parameter_label(&analysis, &earlier, view, &[definition]));
}
