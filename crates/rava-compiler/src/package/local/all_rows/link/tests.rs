use super::super::{
    originals::{ParsedOriginals, RowPlan, RowPlans},
    schedule::RowSchedule,
    standard::{ParsedStandard, StandardPlan, test_support as standard_support},
    test_support::*,
};
use super::*;
use crate::{
    elaboration::checked_rows::{
        RowAuthorities, check_complete_row, standard as standard_owner,
        store::{CheckedRowStore, StoredDependencyId},
        syntax_receipt::linked_row_receipt,
    },
    package::{
        interface::admission::{Budget, MAXIMUM},
        local::configured_modules::ConfiguredModuleSet,
    },
    standard::StandardContext,
    standard_intrinsics::DeclarationOrigin,
};
use rava_core::source_ownership::SourceOwnershipTable;
use rava_source::{
    diagnostic::{FactValue, Reason},
    identity::{ModuleIdentity, SymbolKind},
    package_identity::Digest,
};
use std::{mem::size_of, sync::Arc};

mod standard;
mod storage;
mod support;
mod syntax;
use support::*;
pub(crate) use support::{graph, with_owned_row, with_row};

#[test]
fn one_inventory_links_own_and_checked_names_without_imported_bodies() {
    let root = "domain App\nimport Child as Own\nimport Library.Child as Lib\nimport Library.Empty as Empty\npublic def preserve(from value of Lib.Box of (Int)) ret Lib.Box of (Int) =\n  return value\npublic def answer() ret Int =\n  return call Own.helper()\n";
    let own = "domain Child\npublic type Secret has\n  ids of List of Int\npublic def helper() ret Int =\n  return 42\n";
    let modules = graph(root, CHILD, Some(own), &[]);
    with_row(&modules, |routes, imports, store, extra| {
        let store_bytes = store.metadata_bytes();
        let originals_before: Vec<_> = routes
            .plan()
            .sources()
            .iter()
            .map(|original| format!("{:?}", original.declarations))
            .collect();
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        assert_eq!(linked.module().functions.len(), 3);
        assert_eq!(linked.module().records.len(), 1);
        assert!(linked.module().variants.is_empty());
        assert!(linked.module().rules.is_empty());
        assert!(linked.module().nouns.is_empty() && linked.module().members.is_empty());
        assert_eq!(
            linked.module().tokens.len(),
            routes
                .plan()
                .sources()
                .iter()
                .map(|source| source.declarations.tokens.len())
                .sum::<usize>()
        );
        assert!(linked.calls().presentation.is_some());
        assert!(linked.calls().entries.is_empty());
        let owners = linked.calls().source_ownership().unwrap().unwrap();
        let symbols = linked.calls().linked_symbols.as_ref().unwrap();
        assert_eq!(symbols.entry_count(), owners.declaration_count());
        assert!(
            symbols
                .entries()
                .any(|(_, key)| key.kind == SymbolKind::Field)
        );
        assert!(
            symbols
                .entries()
                .any(|(_, key)| key.kind == SymbolKind::Case)
        );
        let helper_keys: Vec<_> = symbols
            .entries()
            .filter(|(_, key)| key.kind == SymbolKind::Function && key.name == ["helper"])
            .collect();
        assert_eq!(helper_keys.len(), 2);
        assert_ne!(helper_keys[0].0, helper_keys[1].0);
        assert_ne!(helper_keys[0].1.module, helper_keys[1].1.module);
        assert_eq!(helper_keys[0].1.module.domain(), Some("Child"));
        assert_eq!(helper_keys[1].1.module.domain(), Some("Child"));
        for source in imports.source_modules() {
            let actual = owners.module(source.owner()).unwrap();
            assert!(std::ptr::eq(actual.snapshot(), source.snapshot()));
            if source.owner().domain() == Some("Empty") {
                assert_eq!(actual.declarations().len(), 0);
            }
        }
        let private = helper_keys
            .iter()
            .find(|(_, key)| imports.headers(&key.module).is_some())
            .unwrap();
        assert!(!linked.calls().symbols[&(SymbolKind::Function, private.0.into())].public);
        let own = helper_keys
            .iter()
            .find(|(_, key)| {
                routes
                    .plan()
                    .sources()
                    .iter()
                    .any(|source| source.owner == &key.module)
            })
            .unwrap();
        assert!(linked.calls().symbols[&(SymbolKind::Function, own.0.into())].public);
        gate(routes, imports, &linked, extra);
        assert_eq!(store.metadata_bytes(), store_bytes);
        assert_eq!(
            routes
                .plan()
                .sources()
                .iter()
                .map(|original| format!("{:?}", original.declarations))
                .collect::<Vec<_>>(),
            originals_before
        );
        let owner_pointer = Arc::as_ptr(
            linked
                .calls()
                .source_ownership
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap(),
        );
        let symbol_pointer = Arc::as_ptr(linked.calls().linked_symbols.as_ref().unwrap());
        let (_, transferred) = linked.into_parts();
        assert_eq!(
            Arc::as_ptr(
                transferred
                    .source_ownership
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap()
            ),
            owner_pointer
        );
        assert_eq!(
            Arc::as_ptr(transferred.linked_symbols.as_ref().unwrap()),
            symbol_pointer
        );
    });
}

#[test]
fn private_and_unknown_imports_keep_original_unicode_and_crlf_spans() {
    for (written, code, reason) in [
        ("helper", "E_PRIVATE", Reason::PackagePrivate),
        ("missing", "E_SCOPE", Reason::PackageName),
    ] {
        let root = format!(
            "domain App\r\n# olá é\r\nimport Library.Child as Lib\r\npublic def answer() ret Int =\r\n  return call Lib.{written}()\r\n"
        );
        let modules = graph(&root, CHILD, None, &[]);
        with_row(&modules, |routes, imports, store, extra| {
            let store_bytes = store.metadata_bytes();
            let originals = routes.plan().sources();
            let source = originals[0].source;
            let error = LinkedRow::new(routes, imports, extra).err().unwrap();
            assert_eq!(error.code, code);
            assert_eq!(error.explanation.as_ref().unwrap().reason, reason);
            validate(&error, &modules);
            let primary = error.labels.iter().find(|label| label.primary).unwrap();
            assert_eq!(
                source.slice(primary.span).unwrap(),
                if written == "helper" {
                    "Lib.helper"
                } else {
                    written
                }
            );
            assert!(source.text().contains("olá é\r\n"));
            if written == "helper" {
                assert!(error.labels.iter().any(|label| !label.primary
                    && imports.source_modules().iter().any(|child| {
                        child
                            .snapshot()
                            .slice(label.span)
                            .is_ok_and(|text| text == "helper")
                    })));
            }
            assert_eq!(store.metadata_bytes(), store_bytes);
        });
    }
}

#[test]
fn generic_aliases_and_vocabulary_keep_the_ordinary_source_policy() {
    let generic = "domain App\nimport Library.Child as Lib\npublic type Box with any Lib has\n  item of Lib\n";
    let modules = graph(generic, CHILD, None, &[]);
    with_row(&modules, |routes, imports, _, extra| {
        let error = LinkedRow::new(routes, imports, extra).err().unwrap();
        assert_eq!(error.code, "E_IMPORT");
        assert_eq!(error.rule, Some("R017"));
        validate(&error, &modules);
    });
    let local =
        "domain App\nimport Library.Child as Lib\npublic def answer() ret Int =\n  return 42\n";
    let modules = graph(local, CHILD, None, &[]);
    with_row(&modules, |routes, imports, _, extra| {
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        assert!(linked.module().nouns.is_empty() && linked.module().members.is_empty());
        for kind in [SymbolKind::Noun, SymbolKind::Members] {
            assert!(linked.calls().symbols.iter().any(|((actual, _), origin)| {
                *actual == kind && imports.headers(&origin.key.module).is_some()
            }));
        }
        gate(routes, imports, &linked, extra);
    });
}

#[test]
fn preparation_rejects_equal_byte_inactive_routes_and_recaptured_inputs() {
    let modules = alternatives();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let store = CheckedRowStore::new(0, at).unwrap();
    let extra = schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes()
        + store.metadata_bytes()
        + 4096;
    let left = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let right = RowRoutes::new(&schedule, &plans.plans()[1], &store, &[], extra).unwrap();
    assert_eq!(
        left.plan().sources()[0].source.text(),
        right.plan().sources()[0].source.text()
    );
    assert_ne!(
        left.plan().sources()[0].source.file(),
        right.plan().sources()[0].source.file()
    );
    let mut prepared = PreparedImports::new(&left, &store, &[], None, extra).unwrap();
    let error = LinkedRow::new(&right, &mut prepared, extra).err().unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);
    let modules2 = alternatives();
    let schedule2 = RowSchedule::new(&modules2, 0).unwrap();
    let parsed2 = ParsedOriginals::new(&schedule2, 0).unwrap();
    let plans2 = RowPlans::new(&schedule2, &parsed2, 0).unwrap();
    let routes2 = RowRoutes::new(&schedule2, &plans2.plans()[0], &store, &[], extra).unwrap();
    let error = LinkedRow::new(&routes2, &mut prepared, extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules2);
    let linked = LinkedRow::new(&left, &mut prepared, extra).unwrap();
    gate(&left, &mut prepared, &linked, extra);
}
