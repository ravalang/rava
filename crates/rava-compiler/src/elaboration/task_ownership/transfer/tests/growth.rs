use super::*;

type Entry = [u64; 4];

fn entries(pass: &mut Transfer<'_, '_, '_, '_>, at: Span) -> Vec<Entry> {
    let mut values = Vec::with_capacity(4);
    for index in 0..4 {
        values.push([index; 4]);
    }
    assert_eq!(values.len(), values.capacity());
    pass.reserve(values.capacity() * size_of::<Entry>(), at)
        .unwrap();
    values
}

#[test]
fn vector_growth_preserves_backing_and_receipt_after_work_refusal() {
    let source = input("def main() ret Unit requires [Task] =\n  return ()\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let needed = 4 * size_of::<Entry>().div_ceil(size_of::<usize>()) + 2;
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let mut values = entries(&mut pass, at);
        let pointer = values.as_ptr();
        let capacity = values.capacity();
        let receipt = pass.dynamic;
        *pass.worklist.storage_session().work = MAX_WORK - needed + usize::from(short);
        let result = pass.grow(&mut values, at);
        assert_eq!(values, vec![[0; 4], [1; 4], [2; 4], [3; 4]]);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().all(|label| label.span == at));
            assert_eq!(pass.worklist.work(), MAX_WORK + 1);
            assert_eq!(values.as_ptr(), pointer);
            assert_eq!(values.capacity(), capacity);
            assert_eq!(pass.dynamic, receipt);
        } else {
            result.unwrap();
            assert_eq!(pass.worklist.work(), MAX_WORK);
            assert_eq!(values.capacity(), capacity * 2);
            assert_eq!(pass.dynamic, values.capacity() * size_of::<Entry>());
        }
        pass.drop_vector(values);
        assert_eq!(pass.dynamic, 0);
    }
}

#[test]
fn vector_growth_admits_old_and_new_backing_at_exact_metadata_boundary() {
    let source = input("def main() ret Unit requires [Task] =\n  return ()\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut measured = transfer(&roots, at);
    let mut values = entries(&mut measured, at);
    let original_live = measured.all_live();
    *measured.worklist.storage_session().peak = original_live;
    measured.charge(0, at).unwrap();
    let transaction_live = measured.worklist.peak_metadata_bytes();
    measured.grow(&mut values, at).unwrap();
    let peak = measured.worklist.peak_metadata_bytes();
    assert_eq!(
        peak,
        transaction_live + values.capacity() * size_of::<Entry>()
    );
    measured.drop_vector(values);
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let mut values = entries(&mut pass, at);
        let pointer = values.as_ptr();
        let capacity = values.capacity();
        let padding = vec![0u8; MAXIMUM - peak + usize::from(short)];
        pass.reserve(padding.capacity(), at).unwrap();
        let receipt = pass.dynamic;
        let result = pass.grow(&mut values, at);
        assert_eq!(values, vec![[0; 4], [1; 4], [2; 4], [3; 4]]);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().all(|label| label.span == at));
            assert_eq!(values.as_ptr(), pointer);
            assert_eq!(values.capacity(), capacity);
            assert_eq!(pass.dynamic, receipt);
        } else {
            result.unwrap();
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
            assert_eq!(values.capacity(), capacity * 2);
            assert_eq!(
                pass.dynamic,
                padding.capacity() + values.capacity() * size_of::<Entry>()
            );
        }
        pass.drop_vector(values);
        let bytes = padding.capacity();
        drop(padding);
        pass.release(bytes);
        assert_eq!(pass.dynamic, 0);
    }
}

#[test]
fn vector_growth_with_spare_capacity_keeps_identity_and_work() {
    let source = input("def main() ret Unit requires [Task] =\n  return ()\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut pass = transfer(&roots, at);
    let mut values = entries(&mut pass, at);
    values.pop();
    let pointer = values.as_ptr();
    let capacity = values.capacity();
    let receipt = pass.dynamic;
    *pass.worklist.storage_session().work = MAX_WORK;
    pass.grow(&mut values, at).unwrap();
    assert_eq!(values.as_ptr(), pointer);
    assert_eq!(values.capacity(), capacity);
    assert_eq!(pass.dynamic, receipt);
    assert_eq!(pass.worklist.work(), MAX_WORK);
    pass.drop_vector(values);
    assert_eq!(pass.dynamic, 0);
}

const EMPTY_SOURCE: &str = "def main() ret Unit requires [Task] =\n  return ()\n";

fn seed_empty<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    function: TaskFunction<'a, 'm>,
    at: Span,
) {
    pass.prepare_empty_types(at).unwrap();
    let retained = pass.all_live();
    let result = types::type_value_cached(
        function,
        &GenericFacts::new(),
        &Ty::named("Index", vec![]),
        retained,
        at,
        &mut pass.worklist.storage_session(),
        &mut pass.empty_types,
    )
    .unwrap();
    assert!(result.value().empty());
    assert_eq!(pass.empty_types.len(), 1);
    assert_eq!(pass.empty_types.capacity(), 32);
}

#[test]
fn retained_proof_growth_restores_prior_cache_on_late_work_refusal() {
    let source = input(EMPTY_SOURCE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut measured = transfer(&roots, at);
    seed_empty(&mut measured, roots[0], at);
    let before = measured.worklist.work();
    measured.prepare_empty_types(at).unwrap();
    let needed = measured.worklist.work() - before;
    assert_eq!(measured.empty_types.capacity(), 64);
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        seed_empty(&mut pass, roots[0], at);
        let pointer = pass.empty_types.as_ptr();
        let receipt = pass.dynamic;
        *pass.worklist.storage_session().work = MAX_WORK - needed + usize::from(short);
        let result = pass.prepare_empty_types(at);
        assert_eq!(pass.empty_types.len(), 1);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().all(|label| label.span == at));
            assert_eq!(pass.empty_types.as_ptr(), pointer);
            assert_eq!(pass.empty_types.capacity(), 32);
            assert_eq!(pass.dynamic, receipt);
            assert_eq!(pass.worklist.work(), MAX_WORK + 1);
        } else {
            result.unwrap();
            assert_eq!(pass.empty_types.capacity(), 64);
            assert_eq!(pass.worklist.work(), MAX_WORK);
            assert_eq!(
                pass.dynamic,
                receipt + 32 * size_of::<types::RetainedEmpty<'_, '_>>()
            );
        }
    }
}

#[test]
fn retained_proof_growth_admits_old_and_new_cache_at_metadata_boundary() {
    let source = input(EMPTY_SOURCE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut measured = transfer(&roots, at);
    seed_empty(&mut measured, roots[0], at);
    let before = measured.all_live();
    *measured.worklist.storage_session().peak = before;
    measured.charge(0, at).unwrap();
    let transaction_live = measured.worklist.peak_metadata_bytes();
    measured.prepare_empty_types(at).unwrap();
    let peak = measured.worklist.peak_metadata_bytes();
    assert_eq!(
        peak,
        transaction_live + 64 * size_of::<types::RetainedEmpty<'_, '_>>()
    );
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        seed_empty(&mut pass, roots[0], at);
        let pointer = pass.empty_types.as_ptr();
        let padding = vec![0u8; MAXIMUM - peak + usize::from(short)];
        pass.reserve(padding.capacity(), at).unwrap();
        let receipt = pass.dynamic;
        let result = pass.prepare_empty_types(at);
        assert_eq!(pass.empty_types.len(), 1);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().all(|label| label.span == at));
            assert_eq!(pass.empty_types.as_ptr(), pointer);
            assert_eq!(pass.empty_types.capacity(), 32);
            assert_eq!(pass.dynamic, receipt);
        } else {
            result.unwrap();
            assert_eq!(pass.empty_types.capacity(), 64);
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
        }
        let bytes = padding.capacity();
        drop(padding);
        pass.release(bytes);
        assert_eq!(
            pass.dynamic,
            pass.empty_types.capacity() * size_of::<types::RetainedEmpty<'_, '_>>()
        );
    }
}
