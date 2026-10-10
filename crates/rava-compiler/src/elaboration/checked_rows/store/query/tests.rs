use super::super::super::test_support::*;
use super::*;
use crate::package::local::all_rows::{
    schedule::RowSchedule,
    standard::{ParsedStandard, StandardPlan},
};
use crate::standard::StandardContext;
use rava_source::identity::ModuleIdentity;

fn raw(
    store: &CheckedRowStore<'_>,
    owner: &FamilyOwner,
    key: &SymbolKey,
    at: Span,
    retained: usize,
) -> Result<Option<StoredFamilyId>, Diagnostic> {
    match owner {
        FamilyOwner::Local(id) => store.family(id, key, at, retained),
        FamilyOwner::Standard(id) => store.standard_family(id, key, at, retained),
    }
}

fn metered(
    store: &CheckedRowStore<'_>,
    owner: &FamilyOwner,
    key: &SymbolKey,
    at: Span,
    retained: usize,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<StoredFamilyId>, Diagnostic> {
    match owner {
        FamilyOwner::Local(id) => store.family_with_work(id, key, at, retained, charge),
        FamilyOwner::Standard(id) => store.standard_family_with_work(id, key, at, retained, charge),
    }
}

fn same(
    store: &CheckedRowStore<'_>,
    actual: &Option<StoredFamilyId>,
    expected: &Option<StoredFamilyId>,
    at: Span,
) {
    assert_eq!(actual.is_some(), expected.is_some());
    if let (Some(actual), Some(expected)) = (actual, expected) {
        assert_eq!(actual.ordinal, expected.ordinal);
        match (&actual.owner, &expected.owner) {
            (FamilyOwner::Local(actual), FamilyOwner::Local(expected)) => {
                assert_eq!(actual.ordinal, expected.ordinal);
                assert!(Arc::ptr_eq(&actual.token, &expected.token));
            }
            (FamilyOwner::Standard(actual), FamilyOwner::Standard(expected)) => {
                assert!(Arc::ptr_eq(&actual.token, &expected.token));
            }
            _ => panic!("completed family owner variant differs"),
        }
        assert!(std::ptr::eq(
            store.members(actual, at).unwrap(),
            store.members(expected, at).unwrap(),
        ));
    }
}

fn exercise(store: &CheckedRowStore<'_>, owner: &FamilyOwner, keys: &[SymbolKey], at: Span) {
    assert!(!keys.is_empty());
    let before = (store.metadata_bytes(), store.peak_metadata_bytes());
    let mut probes = keys.to_vec();
    let mut missing = keys[0].clone();
    missing.name.push("absent λ original".into());
    let mut foreign = keys[0].clone();
    match &mut foreign.module {
        ModuleIdentity::Local { instance, .. } => *instance = "0".repeat(64),
        ModuleIdentity::Standard { bundle_digest, .. } => *bundle_digest = "0".repeat(64),
        _ => panic!("genuine completed family owner"),
    }
    assert!(raw(store, owner, &missing, at, 8192).unwrap().is_none());
    assert!(raw(store, owner, &foreign, at, 8192).unwrap().is_none());
    probes.extend([missing, foreign]);
    for key in &probes {
        let expected = raw(store, owner, key, at, 8192).unwrap();
        let mut work = 0usize;
        let actual = metered(store, owner, key, at, 8192, &mut |count| {
            work += count;
            Ok(())
        })
        .unwrap();
        same(store, &actual, &expected, at);
        assert!(work > 0);
        let sentinel = Diagnostic::at("E_LIMIT", "R065", "original family work cursor", at);
        for allowance in [work, work - 1] {
            let mut remaining = allowance;
            let result = metered(store, owner, key, at, 8192, &mut |count| {
                if count > remaining {
                    return Err(sentinel.clone());
                }
                remaining -= count;
                Ok(())
            });
            if allowance == work {
                same(store, &result.unwrap(), &expected, at);
                assert_eq!(remaining, 0);
            } else {
                assert_eq!(
                    format!("{:?}", result.err().unwrap()),
                    format!("{sentinel:?}"),
                );
            }
            assert_eq!(
                before,
                (store.metadata_bytes(), store.peak_metadata_bytes())
            );
        }
    }

    // The input and completed store remain live beside the query's Budget,
    // concrete borrowed workspace and separately returned family handle.
    let complete = store.metadata_bytes()
        + size_of::<Budget>()
        + CheckedRowStore::family_query_workspace_bytes()
        + size_of::<StoredFamilyId>();
    let retained = MAXIMUM - complete;
    let expected = raw(store, owner, &keys[0], at, 8192).unwrap();
    let exact = metered(store, owner, &keys[0], at, retained, &mut |_| Ok(())).unwrap();
    same(store, &exact, &expected, at);
    let error = metered(store, owner, &keys[0], at, retained + 1, &mut |_| Ok(()))
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().any(|label| label.span == at));
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert_eq!(
        before,
        (store.metadata_bytes(), store.peak_metadata_bytes())
    );
}

fn wrong_owner(store: &CheckedRowStore<'_>, owner: &FamilyOwner, key: &SymbolKey, at: Span) {
    let before = (store.metadata_bytes(), store.peak_metadata_bytes());
    let expected = raw(store, owner, key, at, 8192).err().unwrap();
    let actual = metered(store, owner, key, at, 8192, &mut |_| Ok(()))
        .err()
        .unwrap();
    assert_eq!(expected.code, "E_METADATA");
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    assert!(actual.labels.iter().any(|label| label.span == at));
    assert_eq!(
        before,
        (store.metadata_bytes(), store.peak_metadata_bytes())
    );
}

#[test]
fn complete_local_family_queries_keep_both_rows_and_exact_work_and_metadata_boundaries() {
    let text = "domain App\npublic def alpha() ret Int =\n  return 1\npublic def middle() ret Int =\n  return 2\npublic def zeta() ret Int =\n  return 3\n";
    let modules = modules(text, text);
    let schedule = RowSchedule::new(&modules, 8192).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = [
        schedule.originals(instance, Some("left"), 8192).unwrap(),
        schedule.originals(instance, Some("right"), 8192).unwrap(),
    ];
    let prepared = [
        PreparedRow::new(&modules, &originals[0], false),
        PreparedRow::new(&modules, &originals[1], true),
    ];
    let sources = [[prepared[0].original()], [prepared[1].original()]];
    let at = row_span(&originals[0]);
    let mut store = CheckedRowStore::new(8192, at).unwrap();
    let first = store
        .append(prepared[0].check(&sources[0]), &originals[0], 8192)
        .unwrap();
    let second = store
        .append(prepared[1].check(&sources[1]), &originals[1], 8192)
        .unwrap();
    let keys: Vec<_> = store
        .row(&first, at)
        .unwrap()
        .functions()
        .map(|member| member.origin().declaration.clone())
        .collect();
    let dependency = store
        .complete_dependency(&schedule, instance, &[first, second], 8192)
        .unwrap();
    let owner = FamilyOwner::Local(dependency.clone());
    exercise(&store, &owner, &keys, at);
    for key in &keys {
        let family = metered(&store, &owner, key, at, 8192, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let members = store.members(&family, at).unwrap();
        assert_eq!(members.len(), 2);
        let left = store.function(&members[0], at).unwrap();
        let right = store.function(&members[1], at).unwrap();
        assert_ne!(left.origin().source.file, right.origin().source.file);
    }
    let foreign = CheckedRowStore::new(8192, at).unwrap();
    wrong_owner(&foreign, &owner, &keys[0], at);
    let mut future = dependency;
    future.ordinal = usize::MAX;
    wrong_owner(&store, &FamilyOwner::Local(future), &keys[0], at);
}

#[test]
fn captured_standard_family_queries_match_every_original_singleton_and_refuse_foreign_store() {
    let context = StandardContext::from_root("/absent-metered-standard-families");
    let modules = crate::package::local::all_rows::standard::test_support::modules(
        &[
            "Rava.Arguments",
            "Rava.Codec",
            "Rava.Failure",
            "Rava.Json",
            "Rava.String",
        ],
        &context,
    );
    let parsed = ParsedStandard::new(&modules, &context, 8192).unwrap();
    let plan = StandardPlan::new(&parsed, 8192).unwrap();
    let at = plan.modules().discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .unwrap();
    let mut store = CheckedRowStore::new(8192, at).unwrap();
    let id = super::super::super::standard::check_and_store(&mut store, &plan, 8192)
        .unwrap()
        .unwrap();
    let standard = store.retained_standard(&id, at).unwrap();
    let keys: Vec<_> = standard
        .families
        .iter()
        .map(|family| store.family_key(family).clone())
        .collect();
    let owner = FamilyOwner::Standard(id.clone());
    exercise(&store, &owner, &keys, at);
    for key in &keys {
        let family = metered(&store, &owner, key, at, 8192, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(store.members(&family, at).unwrap().len(), 1);
    }
    let foreign = CheckedRowStore::new(8192, at).unwrap();
    wrong_owner(&foreign, &owner, &keys[0], at);
    let wrong = StoredStandardId {
        token: foreign.token.clone(),
    };
    wrong_owner(&store, &FamilyOwner::Standard(wrong), &keys[0], at);
}
