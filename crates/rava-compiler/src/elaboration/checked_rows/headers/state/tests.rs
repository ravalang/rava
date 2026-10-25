//! Record ownership and structural transfer use genuine completed checked state.
use super::*;
use crate::{
    elaboration::checked_rows::{MAXIMUM, store::CheckedRowStore, test_support::*},
    package::local::all_rows::{
        schedule::RowSchedule,
        standard::{ParsedStandard, StandardPlan, test_support as standard_support},
    },
    standard::StandardContext,
};
use rava_source::{
    SourceSnapshot,
    identity::{ModuleIdentity, SymbolKind},
};
use std::{mem::size_of, sync::Arc};

const SOURCE: &str = "domain App\npublic type Team with any T has\n  ids of List of T\npublic type Node has\n  next of Option of Node\n  and mark of Validated of Int by positive\npublic closed type Stone has\n  id of Int\npublic type Answer is either\n  Yes\n  or No with Int\npublic type ScalarRange has\n  value of Int\nalias Roster to Team of (Int)\nalias Positive to Validated of Int by positive\ndef entries with any T(from team of Team of (T)) ret List of T =\n  return team.ids\npublic noun team names Roster\npublic members values of Roster use entries\nrule positive for Int =\n  it > 0\nlet amount be 7\npublic def answer() ret Int =\n  return amount\n";

// This leaf copies the owned record shape before the separately reviewed
// installer assigns receiving spellings, fresh rigids and bodyless slot ordinals.
fn records(checker: &Checker<'_>, entries: &[CommonHeaderRef<'_>]) -> ImportedHeaderState {
    let mut state = ImportedHeaderState::default();
    for entry in entries {
        let name = entry.internal_name;
        let original = || ImportedOriginal {
            name: name.into(),
            key: entry.key().clone(),
            _public: entry.public(),
            declaration_span: entry.declaration_span(),
            name_span: entry.name_span(),
        };
        match entry.key().kind {
            SymbolKind::Record | SymbolKind::Variant => {
                let concept = checker.concepts[name].clone();
                let generics = concept
                    .parameters
                    .iter()
                    .map(|id| ReceivingRigid {
                        id: *id,
                        name: Arc::clone(&checker.rigid_names[id]),
                        span: checker.generic_origins[id],
                    })
                    .collect();
                state.nominals.push(ImportedNominal {
                    name: name.into(),
                    public: entry.public(),
                    name_span: entry.name_span(),
                    generics,
                    concept,
                });
            }
            SymbolKind::Alias => state.aliases.push(ImportedAlias {
                original: original(),
                parameters: vec![],
                target: checker.checked_headers.aliases[name].clone(),
            }),
            SymbolKind::Rule => {
                let checked = &checker.rules[name];
                state.rules.push(ImportedRule {
                    original: original(),
                    subject: checked.subject.clone(),
                    fingerprint: checked.fingerprint.clone(),
                    dependencies: checked.dependencies.clone(),
                    selector: checked.selector.clone(),
                    policy: checked.policy.clone(),
                    threshold: checked.threshold.clone(),
                    function: entry.public().then_some(checked.function),
                });
            }
            SymbolKind::Constant => state.constants.push(ImportedConstant {
                original: original(),
                ty: checker
                    .solver
                    .resolve_checked(&checker.globals[name].ty, entry.declaration_span())
                    .unwrap(),
                initializer: entry.initializer.unwrap(),
            }),
            SymbolKind::Noun => state.nouns.push(ImportedNoun {
                original: original(),
                checked: entry.noun.unwrap().clone(),
            }),
            SymbolKind::Members => state.members.push(ImportedMembers {
                original: original(),
                selector: Some(
                    checker.functions[entry.members.unwrap().function()]
                        .as_ref()
                        .unwrap()
                        .source_origin
                        .as_ref()
                        .unwrap()
                        .declaration
                        .clone(),
                ),
                checked: entry.members.unwrap().clone(),
            }),
            SymbolKind::Function => {}
            _ => unreachable!(),
        }
    }
    state.nominals.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    state
        .aliases
        .sort_unstable_by(|a, b| a.original.name.cmp(&b.original.name));
    state
        .rules
        .sort_unstable_by(|a, b| a.original.name.cmp(&b.original.name));
    state
        .constants
        .sort_unstable_by(|a, b| a.original.name.cmp(&b.original.name));
    state
}

fn with_local(action: impl FnOnce(&Checker<'_>, ImportedHeaderState, &SourceSnapshot, usize)) {
    let modules = modules(SOURCE, SOURCE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = [
        schedule.originals(instance, Some("left"), 0).unwrap(),
        schedule.originals(instance, Some("right"), 0).unwrap(),
    ];
    let rows = [
        PreparedRow::new(&modules, &originals[0], false),
        PreparedRow::new(&modules, &originals[1], true),
    ];
    let sources = [[rows[0].original()], [rows[1].original()]];
    let at = rows[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let retained = [
        store
            .append(rows[0].check(&sources[0]), &originals[0], 4096)
            .unwrap(),
        store
            .append(rows[1].check(&sources[1]), &originals[1], 4096)
            .unwrap(),
    ];
    let dependency = store
        .complete_dependency(&schedule, instance, &retained, 4096)
        .unwrap();
    let before = (store.metadata_bytes(), store.peak_metadata_bytes());
    let inventory = store.headers(&dependency, at, 4096).unwrap();
    let row = store.row(&retained[0], at).unwrap();
    let view = row.view();
    let checker = view.checker();
    action(
        checker,
        records(checker, inventory.declarations()),
        rows[0].source,
        store.metadata_bytes(),
    );
    assert_eq!(
        (store.metadata_bytes(), store.peak_metadata_bytes()),
        before
    );
}

fn measure(
    state: &ImportedHeaderState,
    maximum: usize,
    baseline: usize,
    at: Span,
) -> Result<(usize, usize), Diagnostic> {
    let mut size = RetainedSize::new(maximum, at, &|_| false);
    size.add(baseline + size_of::<ImportedHeaderState>())?;
    state.add_storage(&mut size)?;
    Ok((size.bytes(), size.peak_bytes()))
}

#[test]
fn owned_records_clone_and_detach_complete_original_checked_values() {
    with_local(|checker, state, source, _| {
        let node = state.nominal("Node").unwrap();
        let concepts::CheckedMembers::Record(fields) = &node.concept.members else {
            panic!()
        };
        assert_eq!(fields[0].ty, Ty::option(Ty::named("Node", vec![])));
        assert_eq!(
            fields[1].ty,
            Ty::named("$Validated:positive", vec![Ty::Int])
        );
        let stone = state.nominal("Stone").unwrap();
        assert_eq!(
            stone.concept.representation,
            concepts::Representation::Closed
        );
        assert_eq!(stone.concept.construction, concepts::Construction::Owner);
        let concepts::CheckedMembers::Record(fields) = &stone.concept.members else {
            panic!()
        };
        assert_eq!(fields[0].access, concepts::MemberAccess::Owner);
        let team = state.nominal("Team").unwrap();
        assert_eq!(team.generics.len(), 1);
        assert_eq!(team.generics[0].id, team.concept.parameters[0]);
        assert_eq!(team.generics[0].name.as_ref(), "T");
        assert!(source.slice(team.generics[0].span).is_ok());
        assert!(state.rule("positive").unwrap().function.is_none());
        assert_eq!(
            state.rule("positive").unwrap().fingerprint,
            checker.rules["positive"].fingerprint
        );
        assert_eq!(
            state.alias("Positive").unwrap().target,
            fields_type(checker, "Node", 1)
        );
        assert_eq!(state.constant("amount").unwrap().ty, Ty::Int);
        let members = &state.members[0];
        assert!(Arc::ptr_eq(
            &members.checked.signature().origins,
            &checker.checked_headers.members[&(source.file(), "values".into())]
                .signature()
                .origins
        ));
        assert_eq!(
            state.nouns[0].checked.subject,
            Ty::named("Team", vec![Ty::Int])
        );
        for entry in &state.nominals {
            assert_eq!(
                source.slice(entry.name_span).unwrap(),
                entry.concept.declaration.name[0]
            );
            assert!(source.slice(entry.concept.declaration_span).is_ok());
        }
        let syntax = checker.module.clone();
        let mut cloned = checker.clone();
        cloned.imported_headers = state.clone();
        let detached = cloned.detach_module();
        let attached = detached.attach_module(Box::new((*syntax).clone()));
        assert_eq!(attached.module.tokens.len(), checker.module.tokens.len());
        for (actual, original) in attached.module.tokens.iter().zip(&checker.module.tokens) {
            assert_eq!(actual.kind, original.kind);
            assert_eq!(actual.span, original.span);
        }
        assert_eq!(
            attached
                .imported_headers
                .nominal("Node")
                .unwrap()
                .concept
                .declaration,
            node.concept.declaration
        );
        assert_eq!(
            attached
                .imported_headers
                .rule("positive")
                .unwrap()
                .fingerprint,
            state.rule("positive").unwrap().fingerprint
        );
        assert_eq!(
            attached
                .imported_headers
                .constant("amount")
                .unwrap()
                .initializer,
            state.constant("amount").unwrap().initializer
        );
        assert!(Arc::ptr_eq(
            &attached.imported_headers.members[0]
                .checked
                .signature()
                .origins,
            &members.checked.signature().origins
        ));
    });
}

fn fields_type(checker: &Checker<'_>, name: &str, ordinal: usize) -> Ty {
    let concepts::CheckedMembers::Record(fields) = &checker.concepts[name].members else {
        panic!()
    };
    fields[ordinal].ty.clone()
}

#[test]
fn storage_counts_spare_backing_and_repeats_at_the_complete_exact_peak() {
    with_local(|_, mut state, source, store_bytes| {
        let at = source.span(0..0).unwrap();
        let baseline = 1024 * 1024 + store_bytes;
        let original = measure(&state, MAXIMUM, baseline, at).unwrap();
        let old_names = state.constants[0].original.name.capacity();
        state.constants[0].original.name.reserve_exact(97);
        let old_generics = state.nominal("Team").unwrap().generics.capacity();
        state
            .nominals
            .iter_mut()
            .find(|row| row.name == "Team")
            .unwrap()
            .generics
            .reserve_exact(9);
        let old_parameters = state.aliases[0].parameters.capacity();
        state.aliases[0].parameters.reserve_exact(7);
        let spare = state.constants[0].original.name.capacity() - old_names
            + (state.nominal("Team").unwrap().generics.capacity() - old_generics)
                * size_of::<ReceivingRigid>()
            + (state.aliases[0].parameters.capacity() - old_parameters) * size_of::<usize>();
        assert!(spare > 0);
        let complete = measure(&state, MAXIMUM, baseline, at).unwrap();
        assert_eq!(complete.0, original.0 + spare);
        assert!(complete.1 >= complete.0 && complete.0 > baseline);
        for _ in 0..3 {
            assert_eq!(measure(&state, complete.1, baseline, at).unwrap(), complete);
            let error = measure(&state, complete.1 - 1, baseline, at).err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            validate(&error, source);
            let cloned = state.clone();
            assert!(measure(&cloned, MAXIMUM, baseline, at).unwrap().0 > baseline);
            drop(cloned);
        }
    });
}

#[test]
fn captured_standard_records_preserve_distinct_equal_spelled_originals() {
    let context = StandardContext::from_root("/absent-owned-state-standard");
    let modules = standard_support::modules(&["Rava.String"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plan.sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let id = crate::elaboration::checked_rows::standard::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let before = (store.metadata_bytes(), store.peak_metadata_bytes());
    let inventory = store.standard_headers(&id, at, 4096).unwrap();
    let standard = store.retained_standard(&id, at).unwrap();
    let state = records(&standard.summary.checker, inventory.declarations());
    let range = state
        .nominals
        .iter()
        .find(|row| row.concept.declaration.name == ["ScalarRange"])
        .unwrap();
    let original = plan
        .sources()
        .iter()
        .find(|source| source.owner == &range.concept.declaration.module)
        .unwrap();
    assert_eq!(
        original.source.slice(range.name_span).unwrap(),
        "ScalarRange"
    );
    assert!(matches!(
        range.concept.declaration.module,
        ModuleIdentity::Standard { .. }
    ));
    with_local(|_, local, _, _| {
        let other = local.nominal("ScalarRange").unwrap();
        assert_eq!(
            other.concept.declaration.name,
            range.concept.declaration.name
        );
        assert_ne!(
            other.concept.declaration.module,
            range.concept.declaration.module
        );
    });
    let baseline = store.metadata_bytes() + parsed.metadata_bytes() + plan.metadata_bytes() + 4096;
    let measured = measure(&state, MAXIMUM, baseline, at).unwrap();
    assert!(measured.0 > baseline);
    assert_eq!(measure(&state, measured.1, baseline, at).unwrap(), measured);
    assert_eq!(
        measure(&state, measured.1 - 1, baseline, at)
            .err()
            .unwrap()
            .code,
        "E_LIMIT"
    );
    drop(state);
    assert_eq!(
        (store.metadata_bytes(), store.peak_metadata_bytes()),
        before
    );
}
