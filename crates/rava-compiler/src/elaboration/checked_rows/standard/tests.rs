use super::*;
use crate::{
    package::local::all_rows::{
        schedule::RowSchedule,
        standard::{ParsedStandard, test_support::*},
    },
    standard::StandardContext,
};
use rava_source::identity::{ModuleIdentity, SymbolKind};
mod parity;

const ALL: &[&str] = &[
    "Rava.Arguments",
    "Rava.Codec",
    "Rava.Failure",
    "Rava.Json",
    "Rava.Mathematics",
    "Rava.String",
];
fn checked<'a>(plan: &'a StandardPlan<'a, 'a>) -> CheckedRowSummary<'a> {
    let (module, calls) = crate::package::resolve::standard::link(plan, 4096).unwrap();
    check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        4096,
    )
    .unwrap()
}
fn at(plan: &StandardPlan<'_, '_>) -> Span {
    plan.modules().discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .unwrap()
}
fn key(domain: &str, name: &str) -> SymbolKey {
    SymbolKey {
        module: ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: domain.into(),
        },
        kind: SymbolKind::Function,
        name: vec![name.into()],
    }
}
fn error<T>(result: Result<T, Diagnostic>, code: &str) {
    let error = result.err().expect("rejected");
    assert_eq!(error.code, code);
    error.explanation.as_ref().unwrap().validate().unwrap();
}
#[test]
fn complete_standard_is_checked_once_and_singletons_keep_helpers_and_lambdas() {
    let context = StandardContext::from_root("/absent-single-standard");
    let modules = modules(ALL, &context);
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let mut store = CheckedRowStore::new(4096, at(&plan)).unwrap();
    CHECK_COUNT.with(|count| count.set(0));
    let id = check_and_store(&mut store, &plan, 4096).unwrap().unwrap();
    CHECK_COUNT.with(|count| assert_eq!(count.get(), 1));
    assert!(check_and_store(&mut store, &plan, 4096).is_err());
    CHECK_COUNT.with(|count| assert_eq!(count.get(), 1));
    assert_eq!(
        store
            .standard_common(&id, at(&plan))
            .unwrap()
            .modules()
            .len(),
        ALL.len()
    );
    assert!(store.standard_matches(&id, &modules, at(&plan)).unwrap());
    let equivalent =
        crate::package::local::all_rows::standard::test_support::modules(ALL, &context);
    assert!(!store.standard_matches(&id, &equivalent, at(&plan)).unwrap());
    let inventory = store.standard_headers(&id, at(&plan), 4096).unwrap();
    assert!(
        !inventory
            .get(&key("Rava.Codec", "field failure"))
            .unwrap()
            .public()
    );
    for source in plan.sources() {
        let checked = inventory.source_module(source.owner, at(&plan)).unwrap();
        assert!(std::ptr::eq(checked.snapshot(), source.source));
    }
    let standard = store.retained_standard(&id, at(&plan)).unwrap();
    assert!(
        standard
            .summary
            .checker
            .standard_intrinsics
            .linked_symbols
            .is_none()
    );
    assert!(
        standard
            .summary
            .checker
            .standard_intrinsics
            .presentation
            .is_none()
    );
    let mut lambdas = 0;
    for &ordinal in &standard.functions {
        let member = standard.function(ordinal).unwrap();
        let origin = member.origin();
        assert!(
            plan.sources()
                .iter()
                .any(|source| source.source.slice(origin.declaration_span).is_ok())
        );
        member.borrowed_parameters().unwrap();
        let handle = store
            .standard_function(&id, &origin.declaration, origin.derivation, at(&plan), 4096)
            .unwrap()
            .unwrap();
        assert!(store.function(&handle, at(&plan)).unwrap() == member);
        let mut work = 0;
        assert!(
            store
                .function_with_work(&handle, at(&plan), &mut |n| {
                    work += n;
                    Ok(())
                })
                .unwrap()
                == member
        );
        assert!(work > 0);
        for allowance in [work, work - 1] {
            let mut remaining = allowance;
            let result = store.function_with_work(&handle, at(&plan), &mut |n| {
                if n > remaining {
                    return Err(Diagnostic::at(
                        "E_LIMIT",
                        "R065",
                        "Standard function query work",
                        at(&plan),
                    ));
                }
                remaining -= n;
                Ok(())
            });
            assert_eq!(result.is_ok(), allowance == work);
            if let Ok(found) = result {
                assert!(found == member);
                assert_eq!(remaining, 0);
            } else {
                assert_eq!(result.err().unwrap().labels[0].span, at(&plan));
            }
        }

        assert_eq!(
            store.function_lookup_count(&handle, at(&plan)).unwrap(),
            standard.functions.len()
        );
        if matches!(origin.derivation, SourceDerivation::Lambda { .. }) {
            lambdas += 1;
        }
    }
    assert!(lambdas >= 4);
    for family in &standard.families {
        assert_eq!(family.members.len(), 1);
        let member = store.function(&family.members[0], at(&plan)).unwrap();
        assert_eq!(member.origin().derivation, SourceDerivation::Body);
        let handle = store
            .standard_family(&id, &member.origin().declaration, at(&plan), 4096)
            .unwrap()
            .unwrap();
        assert_eq!(store.members(&handle, at(&plan)).unwrap().len(), 1);
    }
    let foreign = CheckedRowStore::new(4096, at(&plan)).unwrap();
    error(
        foreign.standard_matches(&id, &modules, at(&plan)),
        "E_METADATA",
    );
    let family = store
        .standard_family(&id, &key("Rava.Codec", "compose codecs"), at(&plan), 4096)
        .unwrap()
        .unwrap();
    error(foreign.members(&family, at(&plan)), "E_METADATA");
    error(
        foreign.function(&store.members(&family, at(&plan)).unwrap()[0], at(&plan)),
        "E_METADATA",
    );
    let mut original = store.members(&family, at(&plan)).unwrap()[0].clone();
    error(
        foreign.function_lookup_count(&original, at(&plan)),
        "E_METADATA",
    );
    original.ordinal = usize::MAX;
    error(
        store.function_lookup_count(&original, at(&plan)),
        "E_METADATA",
    );
}
#[test]
fn empty_union_checks_no_standard_and_retains_no_handle() {
    let context = StandardContext::from_root("/absent-empty-check");
    let modules = modules(&[], &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    let mut store = CheckedRowStore::new(1024, at(&plan)).unwrap();
    let before = store.metadata_bytes();
    CHECK_COUNT.with(|count| count.set(0));
    assert!(check_and_store(&mut store, &plan, 1024).unwrap().is_none());
    assert!(store.standard.is_none());
    assert_eq!(store.metadata_bytes(), before);
    CHECK_COUNT.with(|count| assert_eq!(count.get(), 0));
}
#[test]
fn changed_original_refs_and_missing_or_foreign_functions_are_rejected() {
    let context = StandardContext::from_root("/absent-invalid-index");
    let modules = modules(&["Rava.Codec"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    let copied: Vec<_> = plan
        .sources()
        .iter()
        .map(|source| source.source.clone())
        .collect();
    let changed: Vec<_> = plan
        .sources()
        .iter()
        .zip(&copied)
        .map(|(source, copy)| CommonSource {
            owner: source.owner,
            source: copy,
            declarations: source.declarations,
        })
        .collect();
    let mut summary = checked(&plan);
    summary._authorities.originals = &changed;
    error(
        authority::admit(
            &summary,
            OriginalAuthority::Standard(&plan),
            4096,
            size_of::<AdmittedFunctions>(),
            at(&plan),
        ),
        "E_METADATA",
    );
    for mutation in 0..3 {
        let mut summary = checked(&plan);
        let function = summary
            .checker
            .functions
            .iter_mut()
            .find_map(|function| function.as_mut())
            .unwrap();
        match mutation {
            0 => function.source_origin = None,
            1 => {
                function.source_origin.as_mut().unwrap().declaration.module =
                    ModuleIdentity::Standard {
                        bundle_digest: "0".repeat(64),
                        domain: "Rava.Codec".into(),
                    }
            }
            _ => {
                function.source_origin.as_mut().unwrap().declaration.name =
                    vec!["missing original".into()]
            }
        }
        error(
            authority::admit(
                &summary,
                OriginalAuthority::Standard(&plan),
                4096,
                size_of::<AdmittedFunctions>(),
                at(&plan),
            ),
            "E_METADATA",
        );
    }
}
#[test]
fn index_append_and_headers_keep_exact_nonzero_peak_boundaries() {
    let context = StandardContext::from_root("/absent-store-boundaries");
    let modules = modules(&["Rava.Codec"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    let summary = checked(&plan);
    let index = authority::admit(
        &summary,
        OriginalAuthority::Standard(&plan),
        4096,
        size_of::<AdmittedFunctions>(),
        at(&plan),
    )
    .unwrap();
    let exact = MAXIMUM - index.peak_metadata_bytes;
    let repeated = authority::admit(
        &summary,
        OriginalAuthority::Standard(&plan),
        exact,
        size_of::<AdmittedFunctions>(),
        at(&plan),
    )
    .unwrap();
    assert_eq!(index.functions, repeated.functions);
    error(
        authority::admit(
            &summary,
            OriginalAuthority::Standard(&plan),
            exact + 1,
            size_of::<AdmittedFunctions>(),
            at(&plan),
        ),
        "E_LIMIT",
    );
    drop(index);
    drop(repeated);
    drop(summary);
    let mut store = CheckedRowStore::new(4096, at(&plan)).unwrap();
    let id = store.append_standard(checked(&plan), &plan, 4096).unwrap();
    let exact = MAXIMUM - store.peak_metadata_bytes();
    let mut accepted = CheckedRowStore::new(exact, at(&plan)).unwrap();
    accepted
        .append_standard(checked(&plan), &plan, exact)
        .unwrap();
    assert_eq!(accepted.metadata_bytes(), store.metadata_bytes());
    let mut rejected = CheckedRowStore::new(exact + 1, at(&plan)).unwrap();
    let before = (rejected.metadata_bytes(), rejected.peak_metadata_bytes());
    error(
        rejected.append_standard(checked(&plan), &plan, exact + 1),
        "E_LIMIT",
    );
    assert!(rejected.standard.is_none());
    assert_eq!(
        (rejected.metadata_bytes(), rejected.peak_metadata_bytes()),
        before
    );
    let inventory = store.standard_headers(&id, at(&plan), 8192).unwrap();
    let exact = MAXIMUM - store.metadata_bytes() - inventory.peak_metadata_bytes();
    let bytes = inventory.metadata_bytes();
    drop(inventory);
    assert_eq!(
        store
            .standard_headers(&id, at(&plan), exact)
            .unwrap()
            .metadata_bytes(),
        bytes
    );
    error(store.standard_headers(&id, at(&plan), exact + 1), "E_LIMIT");
}
#[test]
fn standard_append_preserves_local_handles_and_same_authored_names() {
    use super::super::test_support::{PreparedRow, modules as local_modules};
    let context = StandardContext::from_root("/absent-local-standard-overlap");
    let modules = modules(&["Rava.Codec"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    let local = "domain App\npublic def decode string() ret Int =\n  return 42\n";
    let local_modules = local_modules(local, local);
    let schedule = RowSchedule::new(&local_modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let original = schedule.originals(instance, Some("left"), 0).unwrap();
    let prepared = PreparedRow::new(&local_modules, &original, false);
    let sources = [prepared.original()];
    let mut store = CheckedRowStore::new(4096, at(&plan)).unwrap();
    let local_id = store
        .append(prepared.check(&sources), &original, 4096)
        .unwrap();
    let local = store
        .row(&local_id, at(&plan))
        .unwrap()
        .functions()
        .next()
        .unwrap();
    let local_key = local.origin().declaration.clone();
    let local_pointer = local.function() as *const Function;
    let local_handle = store
        .retain_function(&local_id, local, at(&plan), 4096)
        .unwrap();
    let mut probe = CheckedRowStore::new(4096, at(&plan)).unwrap();
    probe
        .append(prepared.check(&sources), &original, 4096)
        .unwrap();
    probe.append_standard(checked(&plan), &plan, 4096).unwrap();
    let short = MAXIMUM - probe.peak_metadata_bytes() + 1;
    let before = (store.metadata_bytes(), store.peak_metadata_bytes());
    error(
        store.append_standard(checked(&plan), &plan, short),
        "E_LIMIT",
    );
    assert!(store.standard.is_none());
    assert_eq!(
        (store.metadata_bytes(), store.peak_metadata_bytes()),
        before
    );
    assert_eq!(
        store.function(&local_handle, at(&plan)).unwrap().function() as *const Function,
        local_pointer
    );
    let standard_id = store.append_standard(checked(&plan), &plan, 4096).unwrap();
    let family = store
        .standard_family(
            &standard_id,
            &key("Rava.Codec", "decode string"),
            at(&plan),
            4096,
        )
        .unwrap()
        .unwrap();
    let standard = store
        .function(&store.members(&family, at(&plan)).unwrap()[0], at(&plan))
        .unwrap();
    assert_eq!(standard.origin().declaration.name, local_key.name);
    assert_ne!(standard.origin().declaration.module, local_key.module);
    assert_ne!(standard.function() as *const Function, local_pointer);
    assert_eq!(
        store.function(&local_handle, at(&plan)).unwrap().function() as *const Function,
        local_pointer
    );
    let before = (store.metadata_bytes(), store.peak_metadata_bytes());
    error(
        store.append_standard(checked(&plan), &plan, 4096),
        "E_METADATA",
    );
    assert_eq!(
        (store.metadata_bytes(), store.peak_metadata_bytes()),
        before
    );
    assert_eq!(
        store.function(&local_handle, at(&plan)).unwrap().function() as *const Function,
        local_pointer
    );
}
