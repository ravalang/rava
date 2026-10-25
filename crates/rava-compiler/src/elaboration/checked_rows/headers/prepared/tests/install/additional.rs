//! Complete receiving records are compared with genuine original checked owners.
use super::*;
use crate::elaboration::checked_rows::{
    headers::{
        prepared::install::{
            callables::callables,
            records::additional::{OwnedAdditional, additional},
        },
        slots::CallableCandidate,
        state::{ImportedHeaderState, ImportedOriginal},
    },
    storage::RetainedSize,
    typed_storage,
};

const RECORD_SOURCE: &str = r#"domain Child
public type Node has
  next of Option of Node
  and checked of Validated of Int by positive
public type Team with any T has
  ids of List of T
public alias Roster to Team of (Int)
public alias Accepted to Validated of Int by positive
public alias Trail to Node
rule positive for Int =
  it > 0
public rule nonnegative for Int =
  it >= 0
public rule verified for Int =
  it satisfies positive
def entries with any T(from team of Team of (T)) ret List of T =
  return team.ids
public noun team names Roster
public members values of Roster use entries
public members administrators of Roster use entries
public A valid team must have at least 3 administrators
let amount be 7
public def read amount() ret Int =
  return amount
"#;

fn state(value: OwnedAdditional) -> ImportedHeaderState {
    let OwnedAdditional {
        aliases,
        rules,
        constants,
        nouns,
        members,
        ..
    } = value;
    ImportedHeaderState {
        aliases,
        rules,
        constants,
        nouns,
        members,
        ..ImportedHeaderState::default()
    }
}

fn measured(value: OwnedAdditional, callables: &CallableCandidate, at: Span) -> usize {
    let fragments = |_: &rava_source::SourceFragment| false;
    let mut size = RetainedSize::new(MAXIMUM, at, &fragments);
    // The live candidate/store already owns every admitted selector origins Arc.
    // Traverse it independently before measuring this result's additional backing.
    for signature in callables.signatures() {
        typed_storage::add_signature(signature, &mut size).unwrap();
    }
    let before = size.bytes();
    size.add(size_of::<OwnedAdditional>()).unwrap();
    state(value).add_storage(&mut size).unwrap();
    size.bytes() - before
}

fn original(
    value: &ImportedOriginal,
    identities: &Identities<'_, '_>,
    imports: &PreparedImports<'_, '_>,
) {
    let row = identities
        .rows
        .iter()
        .find(|row| row.header.key() == &value.key)
        .unwrap();
    assert_eq!(value.name, row.name);
    assert_eq!(value._public, row.header.public());
    assert_eq!(value.declaration_span, row.header.declaration_span());
    assert_eq!(value.name_span, row.header.name_span());
    let source = imports
        .sources
        .iter()
        .find(|source| source.owner() == &value.key.module)
        .unwrap();
    assert_eq!(
        source.snapshot().slice(value.name_span).unwrap(),
        value.key.name[0]
    );
    assert!(source.snapshot().slice(value.declaration_span).is_ok());
}

#[test]
fn complete_local_records_preserve_alias_rule_and_specialized_vocabulary_meaning() {
    with_source(RECORD_SOURCE, |imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let imports_bytes = imports.metadata_bytes();
        let mut shared = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut shared, &mut imports.work)
            .unwrap();
        let callables = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let before = shared.used();
        let mut owned_budget = budget(imports, before);
        let owned = additional(
            &identities,
            &context,
            &callables,
            imports.store,
            &mut owned_budget,
            &mut imports.work,
        )
        .unwrap();
        assert_eq!(owned.aliases.len(), 3);
        assert_eq!(owned.rules.len(), 4);
        assert!(owned.constants.is_empty());
        assert_eq!(owned.nouns.len(), 1);
        assert_eq!(owned.members.len(), 2);
        assert_eq!(owned_budget.used(), before + owned.metadata_bytes);
        assert!(owned.peak_metadata_bytes > owned.metadata_bytes);
        for names in [
            owned
                .aliases
                .iter()
                .map(|row| &row.original.name)
                .collect::<Vec<_>>(),
            owned.rules.iter().map(|row| &row.original.name).collect(),
            owned.nouns.iter().map(|row| &row.original.name).collect(),
            owned.members.iter().map(|row| &row.original.name).collect(),
        ] {
            assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
        }
        let private = identity(&identities, "positive");
        let accepted = owned
            .aliases
            .iter()
            .find(|row| row.original.key.name == ["Accepted"])
            .unwrap();
        assert!(accepted.parameters.is_empty());
        assert_eq!(
            accepted.target,
            Ty::Named(format!("$Validated:{}", private.name), vec![Ty::Int])
        );
        let trail = owned
            .aliases
            .iter()
            .find(|row| row.original.key.name == ["Trail"])
            .unwrap();
        assert_eq!(
            trail.target,
            Ty::Named(identity(&identities, "Node").name.into(), vec![])
        );
        let expected_subject = Ty::Named(identity(&identities, "Team").name.into(), vec![Ty::Int]);
        let roster = owned
            .aliases
            .iter()
            .find(|row| row.original.key.name == ["Roster"])
            .unwrap();
        assert_eq!(roster.target, expected_subject);
        let selector = identity(&identities, "entries");
        assert!(!selector.header.public());
        let ordinal = selector.ordinal.unwrap();
        let selected_signature = callables.signature(ordinal).unwrap();
        assert_eq!(selected_signature.rigids.len(), 1);
        let first = &imports
            .store
            .members(selector.family.unwrap(), selector.header.declaration_span())
            .unwrap()[0];
        let checked = imports
            .store
            .function(first, selector.header.declaration_span())
            .unwrap();
        let checker = checked.view().checker();
        for alias in &owned.aliases {
            original(&alias.original, &identities, imports);
            assert!(alias.parameters.is_empty());
        }
        for rule in &owned.rules {
            original(&rule.original, &identities, imports);
            let checked = &checker.rules[&rule.original.key.name[0]];
            assert_eq!(rule.fingerprint, checked.fingerprint);
            assert_eq!(rule.dependencies, checked.dependencies);
            assert_eq!(rule.selector, checked.selector);
            assert_eq!(rule.policy, checked.policy);
            assert_eq!(rule.threshold, checked.threshold);
            assert_eq!(
                rule.function,
                identity(&identities, &rule.original.key.name[0]).ordinal
            );
        }
        let positive = owned
            .rules
            .iter()
            .find(|row| row.original.key.name == ["positive"])
            .unwrap();
        assert!(!positive.original._public);
        assert!(positive.function.is_none());
        assert_eq!(positive.subject, Ty::Int);
        let verified = owned
            .rules
            .iter()
            .find(|row| row.original.key.name == ["verified"])
            .unwrap();
        let HeaderKind::Rule(original_verified) = identity(&identities, "verified").header.kind()
        else {
            panic!("original verified rule")
        };
        assert_eq!(verified.dependencies, original_verified.dependencies);
        assert_eq!(verified.fingerprint, original_verified.fingerprint);
        assert!(rava_source::identity::valid_digest(&verified.fingerprint));
        let sentence = owned
            .rules
            .iter()
            .find(|row| row.original.key.name == ["valid team"])
            .unwrap();
        assert_eq!(sentence.subject, expected_subject);
        assert!(
            sentence.selector.is_some()
                && sentence.policy.is_some()
                && sentence.threshold.is_some()
        );
        for noun in &owned.nouns {
            original(&noun.original, &identities, imports);
            assert_eq!(noun.checked.subject, expected_subject);
            assert_eq!(noun.checked.name_span, noun.original.name_span);
            assert_eq!(
                noun.checked.declaration_span,
                noun.original.declaration_span
            );
        }
        for member in &owned.members {
            original(&member.original, &identities, imports);
            assert_eq!(member.selector.as_ref(), Some(selector.header.key()));
            assert_eq!(member.checked.function(), ordinal);
            assert_eq!(member.checked.subject, expected_subject);
            assert_eq!(member.checked.name_span, member.original.name_span);
            assert_eq!(
                member.checked.declaration_span,
                member.original.declaration_span
            );
            let specialized = &member.checked.signature();
            assert!(specialized.rigids.is_empty() && specialized.generic_names.is_empty());
            assert_eq!(
                specialized.parameters,
                [("from".into(), expected_subject.clone())]
            );
            assert_eq!(specialized.result, Ty::Named("List".into(), vec![Ty::Int]));
            assert_eq!(specialized.effects, 0);
            assert!(Arc::ptr_eq(
                &specialized.origins,
                &selected_signature.origins
            ));
            let checked = &checker.checked_headers.members[&(
                member.original.name_span.file(),
                member.original.key.name[0].clone(),
            )];
            assert!(Arc::ptr_eq(
                &specialized.origins,
                &checked.signature().origins
            ));
            assert_eq!(
                specialized.constraints.len(),
                checked.signature().constraints.len()
            );
        }
        assert!(
            !identities
                .rows
                .iter()
                .any(|row| row.header.key().name == ["amount"])
        );
        assert!(checker.functions.iter().flatten().any(|function| {
            function.source_origin.as_ref().is_some_and(|origin| {
                origin.declaration.kind == SymbolKind::Constant
                    && origin.declaration.name == ["amount"]
            })
        }));
        let receipt = owned.metadata_bytes;
        assert_eq!(receipt, measured(owned, &callables, owned_budget.span()));
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
        assert_eq!(imports.metadata_bytes(), imports_bytes);
    });
}

#[test]
fn additional_receipts_admit_exact_peak_and_keep_live_inputs_on_refusal() {
    with_source(RECORD_SOURCE, |imports, calls, retained| {
        let mut shared = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut shared, &mut imports.work)
            .unwrap();
        let callables = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let baseline = shared.used();
        let mut first = budget(imports, baseline);
        let work_before = imports.work.remaining();
        let owned = additional(
            &identities,
            &context,
            &callables,
            imports.store,
            &mut first,
            &mut imports.work,
        )
        .unwrap();
        let work_steps = work_before - imports.work.remaining();
        let receipt = owned.metadata_bytes;
        let peak = owned.peak_metadata_bytes;
        assert!(receipt > size_of::<OwnedAdditional>() && peak > receipt && work_steps > 1);
        assert!(MAXIMUM - peak >= baseline);
        assert_eq!(receipt, measured(owned, &callables, first.span()));
        let store_bytes = imports.store.metadata_bytes();
        let imports_bytes = imports.metadata_bytes();
        let selector = identity(&identities, "entries");
        let signature = callables.signature(selector.ordinal.unwrap()).unwrap();
        let pointer = Arc::as_ptr(&signature.origins);
        for _ in 0..3 {
            let mut exact = budget(imports, MAXIMUM - peak);
            let owned = additional(
                &identities,
                &context,
                &callables,
                imports.store,
                &mut exact,
                &mut imports.work,
            )
            .unwrap();
            assert_eq!(owned.metadata_bytes, receipt);
            assert_eq!(owned.peak_metadata_bytes, peak);
            assert_eq!(exact.peak(), MAXIMUM);
            drop(owned);
            let mut short = budget(imports, MAXIMUM - peak + 1);
            let error = additional(
                &identities,
                &context,
                &callables,
                imports.store,
                &mut short,
                &mut imports.work,
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert!(!error.labels.is_empty());
            assert!(error.labels.iter().all(|label| {
                label.span == short.span()
                    || imports
                        .sources
                        .iter()
                        .any(|source| source.snapshot().slice(label.span).is_ok())
            }));
            assert_eq!(Arc::as_ptr(&signature.origins), pointer);
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
            assert_eq!(imports.metadata_bytes(), imports_bytes);
        }
        imports
            .work
            .step(imports.work.remaining() - work_steps + 1)
            .unwrap();
        let mut late = budget(imports, baseline);
        let error = additional(
            &identities,
            &context,
            &callables,
            imports.store,
            &mut late,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        assert!(late.used() > baseline + size_of::<OwnedAdditional>());
        assert_eq!(imports.work.remaining(), 0);
        assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
        assert_eq!(Arc::as_ptr(&signature.origins), pointer);
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn mismatched_selector_ordinals_refuse_after_partial_records_without_publication() {
    with_source(RECORD_SOURCE, |imports, calls, retained| {
        let mut shared = budget(imports, retained);
        let mut identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut shared, &mut imports.work)
            .unwrap();
        let callables = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        drop(context);
        let wrong = identity(&identities, "read amount").ordinal;
        let selected = identities
            .rows
            .iter()
            .position(|row| row.header.key().name == ["entries"])
            .unwrap();
        identities.rows[selected].ordinal = wrong;
        let context = identities
            .rebinding(&mut shared, &mut imports.work)
            .unwrap();
        let store_bytes = imports.store.metadata_bytes();
        let before = shared.used();
        let error = additional(
            &identities,
            &context,
            &callables,
            imports.store,
            &mut shared,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert!(shared.used() > before + size_of::<OwnedAdditional>());
        assert!(
            error.labels.iter().all(|label| label.span.file()
                == identities.rows[selected].header.declaration_span().file())
        );
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn empty_additional_inventory_keeps_its_complete_nonzero_header_receipt() {
    with_source("domain Child\n", |imports, calls, retained| {
        let mut shared = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut shared, &mut imports.work)
            .unwrap();
        let callables = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        let before = shared.used();
        let owned = additional(
            &identities,
            &context,
            &callables,
            imports.store,
            &mut shared,
            &mut imports.work,
        )
        .unwrap();
        assert!(
            owned.aliases.is_empty()
                && owned.rules.is_empty()
                && owned.constants.is_empty()
                && owned.nouns.is_empty()
                && owned.members.is_empty()
        );
        assert_eq!(owned.metadata_bytes, size_of::<OwnedAdditional>());
        assert_eq!(shared.used(), before + size_of::<OwnedAdditional>());
        assert_eq!(
            measured(owned, &callables, shared.span()),
            size_of::<OwnedAdditional>()
        );
    });
}

#[test]
fn captured_arguments_alias_retains_the_original_opaque_identity() {
    use crate::{
        elaboration::checked_rows::{RowAuthorities, standard as standard_owner},
        package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as standard_support,
        },
        standard::StandardContext,
    };
    let standard_context = StandardContext::from_root("/absent-receiving-records");
    let modules = standard_support::modules(&["Rava.Arguments"], &standard_context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &standard_context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let standard = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let store_bytes = store.metadata_bytes();
    let extra = extra(&schedule, &local, &plans)
        + parsed.metadata_bytes()
        + plan.metadata_bytes()
        + standard.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let mut imports = PreparedImports::new(&routes, &store, &[], Some(&standard), extra).unwrap();
    let calls = receiver::receiving(&imports);
    let retained = receiver::baseline(&imports, &calls, extra + routes.metadata_bytes());
    let mut shared = budget(&imports, retained + size_of::<Budget>());
    imports
        .validate_receiver(
            &calls,
            &RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            &mut shared,
        )
        .unwrap();
    let identities = predeclare(
        &imports.semantic,
        &store,
        &calls,
        17,
        713,
        &mut shared,
        &mut imports.work,
    )
    .unwrap();
    let context = identities
        .rebinding(&mut shared, &mut imports.work)
        .unwrap();
    let callables = callables(
        &identities,
        &context,
        &calls,
        &store,
        &mut shared,
        &mut imports.work,
    )
    .unwrap();
    let before = shared.used();
    let owned = additional(
        &identities,
        &context,
        &callables,
        &store,
        &mut shared,
        &mut imports.work,
    )
    .unwrap();
    let alias = owned
        .aliases
        .iter()
        .find(|row| row.original.key.name == ["Arguments"])
        .unwrap();
    assert!(
        matches!(&alias.original.key.module, ModuleIdentity::Standard { bundle_digest, domain }
        if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == "Rava.Arguments")
    );
    assert_eq!(
        alias.target,
        Ty::Named(crate::standard_intrinsics::ARGUMENTS_KERNEL.into(), vec![])
    );
    assert!(alias.parameters.is_empty() && alias.original._public);
    let original = plan
        .sources()
        .iter()
        .find(|source| source.owner == &alias.original.key.module)
        .unwrap();
    assert_eq!(
        original.source.slice(alias.original.name_span).unwrap(),
        "Arguments"
    );
    assert!(
        original
            .source
            .slice(alias.original.declaration_span)
            .is_ok()
    );
    assert_eq!(shared.used(), before + owned.metadata_bytes);
    let receipt = owned.metadata_bytes;
    assert_eq!(receipt, measured(owned, &callables, at));
    assert_eq!(store.metadata_bytes(), store_bytes);
}
