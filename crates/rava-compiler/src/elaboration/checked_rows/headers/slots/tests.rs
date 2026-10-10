use super::*;
use crate::elaboration::checked_rows::{index::CheckedRowIndex, test_support::*};
use crate::package::local::all_rows::schedule::{RowOriginals, RowSchedule};
use rava_source::identity::ModuleIdentity;

const GENERIC: &str =
    "domain App\npublic def identity with any T(value of T) ret T =\n  return value\n";

fn fixture(
    text: &str,
    run: impl FnOnce(
        &CheckedRowStore<'_>,
        StoredFamilyId,
        &mut CheckedRowSummary<'_>,
        &PreparedRow<'_>,
        &RowOriginals<'_>,
    ),
) {
    let modules = modules(text, text);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = [
        schedule.originals(instance, Some("left"), 0).unwrap(),
        schedule.originals(instance, Some("right"), 0).unwrap(),
    ];
    let prepared = [
        PreparedRow::new(&modules, &originals[0], false),
        PreparedRow::new(&modules, &originals[1], true),
    ];
    let sources = [[prepared[0].original()], [prepared[1].original()]];
    let mut receiver = prepared[0].check(&sources[0]);
    let at = prepared[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let rows = [
        store
            .append(prepared[0].check(&sources[0]), &originals[0], 4096)
            .unwrap(),
        store
            .append(prepared[1].check(&sources[1]), &originals[1], 4096)
            .unwrap(),
    ];
    let key = store
        .row(&rows[0], at)
        .unwrap()
        .functions()
        .next()
        .unwrap()
        .origin()
        .declaration
        .clone();
    let dependency = store
        .complete_dependency(&schedule, instance, &rows, 4096)
        .unwrap();
    let family = store.family(&dependency, &key, at, 4096).unwrap().unwrap();
    run(&store, family, &mut receiver, &prepared[0], &originals[0]);
}
fn rejects(result: Result<(), Diagnostic>, source: &rava_source::SourceSnapshot) {
    let error = result.unwrap_err();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, source);
}

#[test]
fn ordinary_empty_table_keeps_local_callable_and_clone_behavior() {
    fixture(SIMPLE, |_, _, receiver, prepared, _| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["answer"];
        let view = receiver.view();
        assert!(view.imported_function(ordinal).is_none());
        let callable = view.callable(ordinal, at).unwrap();
        assert_eq!(callable.origin.declaration.name, ["answer"]);
        assert_eq!(
            callable.span,
            receiver.checker.functions[ordinal].as_ref().unwrap().span
        );
        let cloned = receiver.checker.clone();
        assert!(cloned.imported_functions.entries.is_empty());
        cloned.imported_functions.validate(&cloned, at).unwrap();
    });
}

#[test]
fn local_callable_rejects_inconsistent_checked_generic_ownership() {
    fixture(SIMPLE, |_, _, receiver, prepared, _| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["answer"];
        receiver.checker.functions[ordinal]
            .as_mut()
            .unwrap()
            .signature
            .rigids
            .push(9999);
        let error = receiver.view().callable(ordinal, at).err().unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, prepared.source);
    });
}

#[test]
fn receiving_slot_dispatches_distinct_rows_with_equal_function_ordinals() {
    fixture(SIMPLE, |store, family, receiver, prepared, _| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["answer"];
        install_for_test(&mut receiver.checker, store, family, ordinal, at);
        let slot = receiver.view().imported_function(ordinal).unwrap();
        let members = store.members(slot.family(), at).unwrap();
        assert_eq!(members.len(), 2);
        let left = store.function(&members[0], at).unwrap();
        let right = store.function(&members[1], at).unwrap();
        assert_eq!(left.ordinal(), right.ordinal());
        assert!(left != right);
        assert_ne!(left.origin().source.file, right.origin().source.file);
        assert_eq!(slot.origin().source, left.origin().source);
        assert!(receiver.checker.functions[ordinal].is_none());
        assert_eq!(
            receiver
                .view()
                .callable(ordinal, at)
                .unwrap()
                .signature
                .result,
            Ty::Int
        );
    });
}

#[test]
fn fresh_receiving_rigids_preserve_original_order_and_signature_spans() {
    fixture(GENERIC, |store, family, receiver, prepared, _| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["identity"];
        install_for_test(&mut receiver.checker, store, family, ordinal, at);
        let receiving = 900;
        let signature = receiver.checker.signatures[ordinal].as_mut().unwrap();
        assert_ne!(signature.rigids, [receiving]);
        signature.rigids = vec![receiving];
        signature.parameters[0].1 = Ty::Rigid {
            id: receiving,
            name: "T".into(),
        };
        signature.result = Ty::Rigid {
            id: receiving,
            name: "T".into(),
        };
        receiver.checker.imported_functions.entries[0].origin.rigids = vec![receiving];
        receiver
            .checker
            .imported_functions
            .validate_families(&receiver.checker, store, at)
            .unwrap();
        let callable = receiver.view().callable(ordinal, at).unwrap();
        assert_eq!(callable.signature.rigids, [receiving]);
        assert_eq!(callable.origin.rigids, [receiving]);
        assert!(
            prepared
                .source
                .slice(callable.signature.origins.parameters["value"])
                .is_ok()
        );
        assert!(
            prepared
                .source
                .slice(callable.signature.origins.result.unwrap())
                .is_ok()
        );
    });
}

#[test]
fn receiving_slot_rejects_missing_colliding_reordered_and_substituted_authority() {
    fixture(GENERIC, |store, family, receiver, prepared, _| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["identity"];
        let body = receiver.checker.functions[ordinal].clone();
        install_for_test(&mut receiver.checker, store, family, ordinal, at);
        let baseline = receiver.checker.clone();
        for mutation in 0..10 {
            let mut checker = baseline.clone();
            match mutation {
                0 => checker.functions[ordinal] = body.clone(),
                1 => checker.signatures.clear(),
                2 => checker
                    .imported_functions
                    .entries
                    .push(checker.imported_functions.entries[0].clone()),
                3 => checker.imported_functions.entries[0].origin.rigids.clear(),
                4 => checker.imported_functions.entries[0]
                    .origin
                    .source
                    .content_digest
                    .push('0'),
                5 => checker.imported_functions.entries[0]
                    .origin
                    .declaration
                    .name[0]
                    .push('x'),
                6 => {
                    checker.imported_functions.entries[0].origin.derivation =
                        SourceDerivation::Lambda { ordinal: 1 }
                }
                7 => checker.imported_functions.entries[0].ordinal = rava_core::MAX_FUNCTIONS,
                8 => checker.signatures[ordinal].as_mut().unwrap().generic_names[0].push('x'),
                9 => {
                    checker.signatures[ordinal].as_mut().unwrap().origins =
                        Arc::new(SignatureOrigins::default())
                }
                _ => unreachable!(),
            }
            rejects(
                checker
                    .imported_functions
                    .validate_families(&checker, store, at),
                prepared.source,
            );
        }
        let foreign = CheckedRowStore::new(4096, at).unwrap();
        rejects(
            baseline
                .imported_functions
                .validate_families(&baseline, &foreign, at),
            prepared.source,
        );
    });
}

#[test]
fn imported_header_cannot_replace_an_original_local_body() {
    fixture(SIMPLE, |store, family, receiver, prepared, originals| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["answer"];
        install_for_test(&mut receiver.checker, store, family, ordinal, at);
        let error = CheckedRowIndex::new(receiver, originals, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert!(error.message.contains("original function"));
        validate(&error, prepared.source);
    });
}

#[test]
fn detached_clone_preserves_slots_and_exact_owned_storage_without_store_token_recharge() {
    fixture(GENERIC, |store, family, receiver, prepared, _| {
        let at = prepared.source.span(0..0).unwrap();
        let ordinal = receiver.checker.names["identity"];
        install_for_test(&mut receiver.checker, store, family, ordinal, at);
        let module = Box::new((*receiver.checker.module).clone());
        let checker = receiver
            .checker
            .clone()
            .detach_module()
            .attach_module(module);
        checker
            .imported_functions
            .validate_families(&checker, store, at)
            .unwrap();
        let slot = CheckedRowView::new(&checker)
            .imported_function(ordinal)
            .unwrap();
        assert_eq!(
            slot.origin().source,
            receiver
                .view()
                .imported_function(ordinal)
                .unwrap()
                .origin()
                .source
        );
        let mut slots = checker.imported_functions.clone();
        slots.entries.reserve_exact(4);
        slots.entries[0].origin.declaration.name[0].reserve_exact(30);
        slots.entries[0].origin.rigids.reserve_exact(3);
        let origin = &slots.entries[0].origin;
        let ModuleIdentity::Local { instance, domain } = &origin.declaration.module else {
            panic!()
        };
        let expected = size_of::<ImportedFunctionSlots>()
            + slots.entries.capacity() * size_of::<ImportedFunctionSlot>()
            + instance.capacity()
            + domain.capacity()
            + origin.declaration.name.capacity() * size_of::<String>()
            + origin
                .declaration
                .name
                .iter()
                .map(String::capacity)
                .sum::<usize>()
            + origin.source.content_digest.capacity()
            + origin.rigids.capacity() * size_of::<usize>();
        let fragments = |_: &rava_source::SourceFragment| true;
        let measure = |limit| {
            let mut size = RetainedSize::new(limit, at, &fragments);
            size.add(4096 + size_of::<ImportedFunctionSlots>())?;
            slots.add_storage(&mut size)?;
            Ok::<_, Diagnostic>((size.bytes(), size.peak_bytes()))
        };
        assert_eq!(
            measure(4096 + expected).unwrap(),
            (4096 + expected, 4096 + expected)
        );
        let error = measure(4096 + expected - 1).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
        for _ in 0..3 {
            assert_eq!(measure(4096 + expected).unwrap().0, 4096 + expected);
        }
        let mut measured_checker = checker.clone();
        measured_checker.imported_functions = slots;
        let complete = |value: &Checker<'_>, limit| {
            let mut size = RetainedSize::new(limit, at, &fragments);
            size.add(4096 + size_of::<Checker<'_>>())?;
            super::super::super::typed_storage::add_checker(value, &mut size, &|_| Ok(()))?;
            Ok::<_, Diagnostic>((size.bytes(), size.peak_bytes()))
        };
        let (bytes, peak) = complete(&measured_checker, MAXIMUM).unwrap();
        assert_eq!(complete(&measured_checker, peak).unwrap(), (bytes, peak));
        let error = complete(&measured_checker, peak - 1).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
        measured_checker.imported_functions = Default::default();
        assert_eq!(
            bytes - complete(&measured_checker, MAXIMUM).unwrap().0,
            expected - size_of::<ImportedFunctionSlots>()
        );
    });
}
