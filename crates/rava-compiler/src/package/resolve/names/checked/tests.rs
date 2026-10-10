use super::*;
use crate::package::local::all_rows::link::tests::{graph, with_row};

fn modules() -> crate::package::local::configured_modules::ConfiguredModuleSet {
    let child = "domain Child\r\npublic type Choice is either\r\n  Oui\r\n  or Non with Int\r\ntype Secret has\r\n  value of Int\r\npublic def garder name(value of Secret) ret Secret =\r\n  return value\r\ndef hidden() ret Int =\r\n  return 1\r\n";
    graph(
        "domain App\n",
        child,
        None,
        &["Rava.Arguments", "Rava.String"],
    )
}

#[test]
fn complete_local_and_standard_names_match_original_categories_privacy_and_spans() {
    let modules = modules();
    with_row(&modules, |_, imports, _, _| {
        for source in imports.source_modules() {
            let headers = imports.headers(source.owner()).unwrap();
            let at = source.snapshot().span(0..0).unwrap();
            let symbols = Symbols::checked(headers.declarations(), at, |_| Ok(())).unwrap();
            let parsed = rava_syntax::parse(source.snapshot()).unwrap();
            let ordinary = Symbols::local(source.owner().domain().unwrap(), &parsed).unwrap();
            let mut expected = BTreeSet::new();
            for (category, names) in [
                ("type", &ordinary.types),
                ("rule", &ordinary.rules),
                ("value", &ordinary.values),
            ] {
                for name in names {
                    expected.insert((category, name.as_str()));
                    let actual = symbols
                        .checked_name(category, name, &mut |_| Ok(()))
                        .unwrap()
                        .unwrap();
                    assert_eq!(
                        actual.kind,
                        ordinary.kinds[&(category.into(), name.clone())]
                    );
                    assert_eq!(
                        actual.public,
                        ordinary.public.contains(&format!("{category}:{name}"))
                    );
                    assert_eq!(source.snapshot().slice(actual.span).unwrap(), name);
                }
            }
            let actual: Vec<_> = symbols
                .checked
                .as_ref()
                .unwrap()
                .iter()
                .map(|n| (n.category, n.text.as_str()))
                .collect();
            assert_eq!(actual, expected.into_iter().collect::<Vec<_>>());
            assert_eq!(symbols.cases, ordinary.cases);
            for header in headers.declarations() {
                let category = match header.key().kind {
                    SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias => "type",
                    SymbolKind::Rule => "rule",
                    SymbolKind::Function | SymbolKind::Constant => "value",
                    SymbolKind::Noun | SymbolKind::Members => continue,
                    _ => unreachable!(),
                };
                let actual = symbols
                    .checked_name(category, &header.key().name[0], &mut |_| Ok(()))
                    .unwrap()
                    .unwrap();
                assert_eq!(actual.span, header.name_span());
                assert_eq!(actual.public, header.public());
            }
            assert!(
                symbols
                    .checked_name("value", "missing λ", &mut |_| Ok(()))
                    .unwrap()
                    .is_none()
            );
        }
    });
}

#[test]
fn checked_index_constructor_and_query_keep_exact_and_short_shared_work() {
    let modules = modules();
    with_row(&modules, |_, imports, _, _| {
        for source in imports.source_modules() {
            let headers = imports.headers(source.owner()).unwrap();
            let at = source.snapshot().span(0..0).unwrap();
            let mut used = 0;
            let symbols = Symbols::checked(headers.declarations(), at, |n| {
                used += n;
                Ok(())
            })
            .unwrap();
            assert!(used > 0);
            let measured = symbols.retained_bytes();
            let names = symbols.checked.as_ref().unwrap();
            let independent = names.capacity() * size_of::<Name>()
                + names.iter().map(|n| n.text.capacity()).sum::<usize>()
                + case_nodes(symbols.cases.len())
                + symbols
                    .cases
                    .iter()
                    .map(|(case, owners)| {
                        case.capacity()
                            + owners.capacity() * size_of::<String>()
                            + owners.iter().map(String::capacity).sum::<usize>()
                    })
                    .sum::<usize>();
            assert_eq!(measured, independent);
            for maximum in [used, used - 1] {
                let mut performed = 0;
                let result = Symbols::checked(headers.declarations(), at, |n| {
                    performed += n;
                    if performed > maximum {
                        Err(crate::package::diagnostics::limit(
                            "prepared import work",
                            maximum as u64,
                            performed as u64,
                            Some(at),
                        ))
                    } else {
                        Ok(())
                    }
                });
                assert_eq!(result.is_ok(), maximum == used);
                assert_eq!(performed, used);
                if let Err(error) = result {
                    assert_eq!(error.code, "E_LIMIT");
                    assert_eq!(error.labels[0].span, at);
                }
            }
            for name in names {
                let mut used = 0;
                symbols
                    .checked_name(name.category, &name.text, &mut |n| {
                        used += n;
                        Ok(())
                    })
                    .unwrap()
                    .unwrap();
                assert!(used > 0);
                for maximum in [used, used - 1] {
                    let mut performed = 0;
                    let result = symbols.checked_name(name.category, &name.text, &mut |n| {
                        performed += n;
                        if performed > maximum {
                            Err(crate::package::diagnostics::limit(
                                "prepared import work",
                                maximum as u64,
                                performed as u64,
                                Some(at),
                            ))
                        } else {
                            Ok(())
                        }
                    });
                    assert_eq!(result.is_ok(), maximum == used);
                    assert_eq!(performed, used);
                    if let Err(error) = result {
                        assert_eq!(error.labels[0].span, at);
                    }
                }
            }
            if let Some(header) = headers
                .declarations()
                .find(|h| matches!(h.key().kind, SymbolKind::Function))
            {
                let error = Symbols::checked([header, header].into_iter(), at, |_| Ok(()))
                    .err()
                    .unwrap();
                assert_eq!(error.labels[0].span, header.name_span());
            }
        }
    });
}

// Rust 1.96 B=6: eleven keys/values and twelve child slots at pinned alignment.
fn case_nodes(count: usize) -> usize {
    let slots = 11 * (size_of::<String>() + size_of::<Vec<String>>());
    let node = 12 * size_of::<usize>()
        + size_of::<usize>()
        + 4
        + slots
        + 6 * std::mem::align_of::<String>();
    (1 + count.saturating_sub(1) / 5) * node
}

#[test]
fn duplicate_refusal_keeps_the_first_later_original_span_across_name_sorting() {
    let source = rava_source::SourceStore::default()
        .add(
            "duplicate.rava",
            b"z z a a",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let mut names: Vec<_> = ["z", "z", "a", "a"]
        .into_iter()
        .enumerate()
        .map(|(ordinal, text)| Name {
            category: "value",
            text: text.into(),
            kind: SymbolKind::Function,
            span: source.span(ordinal * 2..ordinal * 2 + 1).unwrap(),
            public: false,
            ordinal,
        })
        .collect();
    let error = finish(&mut names, &mut |_| Ok(())).unwrap_err();
    assert_eq!(error.labels[0].span, source.span(2..3).unwrap());
    assert_eq!(
        names.iter().map(|n| n.ordinal).collect::<Vec<_>>(),
        [2, 3, 0, 1]
    );
}
