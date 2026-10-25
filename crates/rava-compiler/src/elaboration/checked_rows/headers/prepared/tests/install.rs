//! Predeclaration uses genuine completed rows before any receiving table commit.
use super::super::install::{Identities, predeclare};
use super::*;
use crate::elaboration::{Ty, checked_rows::headers::projection::HeaderKind};
use std::sync::Arc;

mod additional;
mod admitted;
mod authority;
mod callables;
mod receiving;
mod records;

const SOURCE: &str = "domain Child\npublic type Node has\n  next of Option of Node\npublic type Duo with any First, Second has\n  left of First\n  and right of Second\nrule positive for Int =\n  it > 0\npublic def keep with any Element(from value of Element) ret Element =\n  return value\npublic def accept(value of Int) ret Outcome of (Validated of Int by positive) because RuleViolation of (Int) =\n  return value must satisfy positive\n";

fn with_imports<T>(
    operation: impl FnOnce(&mut PreparedImports<'_, '_>, &crate::standard_intrinsics::Calls, usize) -> T,
) -> T {
    with_source(SOURCE, operation)
}

fn with_source<T>(
    source: &str,
    operation: impl FnOnce(&mut PreparedImports<'_, '_>, &crate::standard_intrinsics::Calls, usize) -> T,
) -> T {
    let other = source.replace("it > 0", "it > 0 # second original");
    let modules = graph(source, Some(&other), true);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let calls = receiver::receiving(&imports);
    let retained = receiver::baseline(&imports, &calls, extra + routes.metadata_bytes());
    let at = routes.plan().sources()[0].source.span(0..0).unwrap();
    let mut budget = Budget::package(MAXIMUM, at, "predeclared receiver fixture bytes");
    budget.reserve(retained + size_of::<Budget>()).unwrap();
    imports
        .validate_receiver(
            &calls,
            &crate::elaboration::checked_rows::RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            &mut budget,
        )
        .unwrap();
    operation(&mut imports, &calls, retained + size_of::<Budget>())
}

fn budget(imports: &PreparedImports<'_, '_>, retained: usize) -> Budget {
    let at = imports.originals[0].source.span(0..0).unwrap();
    let mut budget = Budget::package(MAXIMUM, at, "predeclared receiver fixture bytes");
    budget.reserve(retained).unwrap();
    budget
}

fn identity<'a, 'prepared: 'a, 'store: 'prepared>(
    identities: &'a Identities<'prepared, 'store>,
    name: &str,
) -> &'a super::super::install::Identity<'prepared, 'store> {
    identities
        .rows
        .iter()
        .find(|row| row.header.key().name == [name])
        .unwrap()
}

#[test]
fn predeclared_modes_retain_exact_completed_summaries_and_require_the_family_witness() {
    with_imports(|imports, calls, retained| {
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            0,
            0,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        for row in &identities.rows {
            let Some(family) = row.family else {
                assert!(row.borrowed.is_none());
                continue;
            };
            let member = &imports.store.members(family, budget.span()).unwrap()[0];
            let original = imports.store.function(member, budget.span()).unwrap();
            let expected = original.borrowed_parameters().unwrap();
            assert!(std::ptr::eq(row.borrowed.unwrap(), expected));
            let prepared = imports
                .semantic
                .iter()
                .find(|entry| {
                    entry
                        .form
                        .as_ref()
                        .is_some_and(|form| std::ptr::eq(form, row.header))
                })
                .unwrap();
            assert!(std::ptr::eq(prepared.borrowed.unwrap(), expected));
        }
        drop(identities);
        let entry = imports
            .semantic
            .iter_mut()
            .find(|entry| entry.key.name == ["keep"])
            .unwrap();
        let original = entry.borrowed.take().unwrap();
        let at = entry.form.as_ref().unwrap().declaration_span();
        let error = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            0,
            0,
            &mut budget,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert!(error.labels.iter().any(|label| label.span == at));
        error.explanation.as_ref().unwrap().validate().unwrap();
        let family = imports
            .semantic
            .iter()
            .find(|entry| entry.key.name == ["keep"])
            .unwrap()
            .family
            .as_ref()
            .unwrap();
        let member = &imports.store.members(family, at).unwrap()[0];
        assert!(std::ptr::eq(
            imports
                .store
                .function(member, at)
                .unwrap()
                .borrowed_parameters()
                .unwrap(),
            original,
        ));
    });
}

#[test]
fn complete_identities_precede_recursive_and_private_rule_type_conversion() {
    with_imports(|imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let semantic_count = imports.semantic_headers().count();
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        assert_eq!(identities.rows.len(), semantic_count);
        assert_eq!(identities.next_ordinal, 19);
        assert_eq!(identities.next_rigid, 716);
        assert_eq!(
            identities.rigids.iter().map(|v| v.id).collect::<Vec<_>>(),
            [713, 714, 715]
        );
        assert_eq!(
            identities
                .rigids
                .iter()
                .map(|v| v.name.as_ref())
                .collect::<Vec<_>>(),
            ["Element", "First", "Second"]
        );
        for (rigid, parameter) in identities.rigids.iter().zip(&identities.parameters) {
            assert!(
                matches!(parameter, Ty::Rigid { id, name } if *id == rigid.id && Arc::ptr_eq(name, &rigid.name))
            );
            assert!(imports.sources.iter().any(|source| {
                source
                    .snapshot()
                    .slice(rigid.span)
                    .is_ok_and(|written| written == rigid.name.as_ref())
            }));
        }
        let private = identity(&identities, "positive");
        assert!(!private.header.public());
        assert!(private.family.is_none() && private.ordinal.is_none());
        assert_eq!(identity(&identities, "accept").ordinal, Some(17));
        assert_eq!(identity(&identities, "keep").ordinal, Some(18));
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let node = identity(&identities, "Node");
        let HeaderKind::Nominal(nominal) = node.header.kind() else {
            panic!("node header")
        };
        let crate::elaboration::checked_rows::headers::projection::HeaderMembers::Record(fields) =
            &nominal.members
        else {
            panic!("node fields")
        };
        let rebound = context
            .rebind_with_work(
                &fields[0].ty,
                node.header.key(),
                &[],
                fields[0].source,
                budget.used(),
                &mut |count| imports.work.step(count),
            )
            .unwrap();
        assert!(
            matches!(rebound.value(), Ty::Named(name, arguments) if name == "Option" && matches!(&arguments[0], Ty::Named(nominal, values) if nominal == node.name && values.is_empty()))
        );
        drop(rebound);
        let keep = identity(&identities, "keep");
        let HeaderKind::Function(signature) = keep.header.kind() else {
            panic!("generic function")
        };
        let rebound = context
            .rebind_with_work(
                &signature.result,
                keep.header.key(),
                &identities.parameters[keep.parameters.clone()],
                keep.header.declaration_span(),
                budget.used(),
                &mut |count| imports.work.step(count),
            )
            .unwrap();
        assert!(
            matches!(rebound.value(), Ty::Rigid { id: 713, name } if name.as_ref() == "Element")
        );
        drop(rebound);
        let accept = identity(&identities, "accept");
        let HeaderKind::Function(signature) = accept.header.kind() else {
            panic!("validated function")
        };
        let rebound = context
            .rebind_with_work(
                &signature.result,
                accept.header.key(),
                &[],
                accept.header.declaration_span(),
                budget.used(),
                &mut |count| imports.work.step(count),
            )
            .unwrap();
        assert!(format!("{:?}", rebound.value()).contains(private.name));
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn predeclaration_admits_exact_live_vectors_and_shared_rigid_backing() {
    with_imports(|imports, calls, retained| {
        let mut first = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut first,
            &mut imports.work,
        )
        .unwrap();
        let actual = size_of::<Identities<'_, '_>>()
            + identities.rows.capacity() * size_of::<super::super::install::Identity<'_, '_>>()
            + identities.rigids.capacity()
                * size_of::<crate::elaboration::checked_rows::imports::ReceivingRigid>()
            + identities.parameters.capacity() * size_of::<Ty>()
            + identities
                .rigids
                .iter()
                .map(|rigid| 2 * size_of::<usize>() + rigid.name.len())
                .sum::<usize>();
        assert_eq!(identities.metadata_bytes, actual);
        assert_eq!(first.used(), retained + actual);
        assert!(identities.peak_metadata_bytes > actual);
        let peak = identities.peak_metadata_bytes;
        drop(identities);
        let store_bytes = imports.store.metadata_bytes();
        for _ in 0..3 {
            let mut exact = budget(imports, MAXIMUM - peak);
            let identities = predeclare(
                &imports.semantic,
                imports.store,
                calls,
                17,
                713,
                &mut exact,
                &mut imports.work,
            )
            .unwrap();
            assert_eq!(identities.metadata_bytes, actual);
            assert_eq!(identities.peak_metadata_bytes, peak);
            assert_eq!(exact.peak(), MAXIMUM);
            drop(identities);
            let mut short = budget(imports, MAXIMUM - peak + 1);
            let error = predeclare(
                &imports.semantic,
                imports.store,
                calls,
                17,
                713,
                &mut short,
                &mut imports.work,
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
        }
    });
}

#[test]
fn ordinal_rigid_and_shared_work_refusals_leave_the_store_unchanged() {
    with_imports(|imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let mut slots = budget(imports, retained);
        let error = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            rava_core::MAX_FUNCTIONS - 1,
            713,
            &mut slots,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        let mut rigid = budget(imports, retained);
        let error = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            usize::MAX,
            &mut rigid,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        let remaining = imports.work.remaining();
        imports.work.step(remaining - 1).unwrap();
        let mut work = budget(imports, retained);
        let error = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut work,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn retained_function_search_refuses_on_its_shared_cursor_before_the_lookup() {
    with_imports(|imports, calls, retained| {
        let index = imports
            .semantic
            .iter()
            .position(|entry| entry.family.is_some())
            .unwrap();
        let entry = &imports.semantic[index];
        let form = entry.form.as_ref().unwrap();
        assert!(matches!(form.kind(), HeaderKind::Function(value) if value.generics.is_empty()));
        let linked = calls.linked_symbols.as_ref().unwrap();
        let name = linked.spelling(entry.key).unwrap();
        let at = form.declaration_span();
        let member = &imports
            .store
            .members(entry.family.as_ref().unwrap(), at)
            .unwrap()[0];
        let count = imports.store.function_lookup_count(member, at).unwrap();
        assert!(count > 0 && count < rava_core::MAX_FUNCTIONS);
        assert_eq!(
            imports
                .store
                .function(member, at)
                .unwrap()
                .origin()
                .declaration,
            *entry.key
        );

        // The exact retained index supplies the bound independently of the
        // receiver's reserved prefix and the global function-slot ceiling.
        let mut prefix = Work::new(at);
        prefix.step(1).unwrap();
        prefix.keys(entry.key, form.key()).unwrap();
        assert_eq!(
            linked
                .spelling_with_work(entry.key, &mut |count| prefix.step(count))
                .unwrap(),
            Some(name)
        );
        assert_eq!(
            linked
                .key_with_work(name, &mut |count| prefix.step(count))
                .unwrap(),
            Some(entry.key)
        );
        prefix.keys(entry.key, entry.key).unwrap();
        prefix.step(3).unwrap();
        let prefix_steps =
            crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK - prefix.remaining();
        let mut query = Work::new(at);
        imports
            .store
            .function_with_work(member, at, &mut |count| query.step(count))
            .unwrap();
        let query_steps =
            crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK - query.remaining();
        assert!(query_steps > 1);
        let remaining = prefix_steps + query_steps - 1;
        imports
            .work
            .step(imports.work.remaining() - remaining)
            .unwrap();
        let store_bytes = imports.store.metadata_bytes();
        let mut budget = budget(imports, retained);
        let error = predeclare(
            &imports.semantic[index..=index],
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(imports.work.remaining(), 0);
        assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn captured_arguments_keeps_its_exact_opaque_alias_identity() {
    use crate::{
        elaboration::checked_rows::{RowAuthorities, standard as standard_owner},
        package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as standard_support,
        },
        standard::StandardContext,
    };
    let context = StandardContext::from_root("/absent-predeclared-arguments");
    let modules = standard_support::modules(&["Rava.Arguments"], &context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let id = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let store_bytes = store.metadata_bytes();
    let extra = extra(&schedule, &local, &plans)
        + parsed.metadata_bytes()
        + plan.metadata_bytes()
        + id.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let mut imports = PreparedImports::new(&routes, &store, &[], Some(&id), extra).unwrap();
    let calls = receiver::receiving(&imports);
    let retained = receiver::baseline(&imports, &calls, extra + routes.metadata_bytes());
    let mut budget = budget(&imports, retained + size_of::<Budget>());
    imports
        .validate_receiver(
            &calls,
            &RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            &mut budget,
        )
        .unwrap();
    let identities = predeclare(
        &imports.semantic,
        &store,
        &calls,
        17,
        713,
        &mut budget,
        &mut imports.work,
    )
    .unwrap();
    let arguments = identity(&identities, "Arguments");
    assert!(arguments.parameters.is_empty() && arguments.ordinal.is_none());
    assert!(matches!(&arguments.header.key().module,
        ModuleIdentity::Standard { bundle_digest, domain }
        if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == "Rava.Arguments"));
    let HeaderKind::Alias(form) = arguments.header.kind() else {
        panic!("Arguments alias")
    };
    let receiving = identities
        .rebinding(&mut budget, &mut imports.work)
        .unwrap();
    let rebound = receiving
        .rebind_with_work(
            form,
            arguments.header.key(),
            &[],
            arguments.header.declaration_span(),
            budget.used(),
            &mut |count| imports.work.step(count),
        )
        .unwrap();
    assert!(matches!(rebound.value(), Ty::Named(name, values)
        if name == crate::standard_intrinsics::ARGUMENTS_KERNEL && values.is_empty()));
    assert_eq!(store.metadata_bytes(), store_bytes);
}
