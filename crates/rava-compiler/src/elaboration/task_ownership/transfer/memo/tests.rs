use super::super::tests::{checked, input, local_roots, transfer};
use super::*;
use rava_source::SourceSnapshot;
fn fixture(operation: impl FnOnce(&Checker<'_>, &[TaskFunction<'_, '_>], Span)) {
    let source =
        input("def identity with any T(value of T) ret T requires [Task] =\n  return value\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    operation(&checker, &roots, at);
}
#[test]
fn complete_equal_input_hit_copies_facts_and_changed_generic_input_keeps_both_versions() {
    fixture(|_, roots, at| {
        let mut pass = transfer(roots, at);
        let function = roots[0];
        pass.function = Some(function);
        let formal = types::formal_facts(
            function,
            pass.all_live(),
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
        let formal = pass.adopt_generics(formal, at).unwrap();
        pass.generic = Some(formal);
        let ty = &function.body().signature.result;
        let first = pass.typed(ty, at).unwrap();
        let first_work = pass.worklist.work();
        let cached = pass.memo[0].value;
        let second = pass.typed(ty, at).unwrap();
        let hit_work = pass.worklist.work() - first_work;
        assert!(hit_work < first_work);
        assert_eq!(pass.memo.len(), 1);
        assert!(pass.same(first, second, 0, at).unwrap());
        assert!(first != second && first != cached);
        let external = pass.external();
        let input = vec![Value {
            local: true,
            ..Value::default()
        }];
        let local = pass
            .arena
            .insert_generics(&input, external, at, &mut pass.worklist.storage_session())
            .unwrap();
        pass.generic = Some(local);
        let changed = pass.typed(ty, at).unwrap();
        assert_eq!(pass.memo.len(), 2);
        assert!(pass.arena.value(changed, at).unwrap().local);
        assert!(!pass.arena.value(first, at).unwrap().local);
        assert!(!pass.same(first, changed, 0, at).unwrap());
        pass.generic = Some(formal);
        let again = pass.typed(ty, at).unwrap();
        assert_eq!(pass.memo.len(), 2);
        assert!(pass.same(first, again, 0, at).unwrap());
    });
}
#[test]
fn cache_hit_work_refusal_preserves_completed_input_and_output_pointers() {
    fixture(|_, roots, at| {
        let mut pass = transfer(roots, at);
        let function = roots[0];
        pass.function = Some(function);
        let formal = types::formal_facts(
            function,
            pass.all_live(),
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
        let formal = pass.adopt_generics(formal, at).unwrap();
        pass.generic = Some(formal);
        let ty = &function.body().signature.result;
        pass.typed(ty, at).unwrap();
        let value = pass.memo[0].value;
        let facts = pass.memo[0].facts;
        let pointer = std::ptr::from_ref(pass.arena.value(value, at).unwrap());
        let input = pass.arena.generics(facts, at).unwrap().as_ptr();
        *pass.worklist.storage_session().work = MAX_WORK - 1;
        let error = pass.typed(ty, at).err().unwrap();
        assert_eq!(error.code, "E_LIMIT");
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(pass.memo.len(), 1);
        assert_eq!(
            pointer,
            std::ptr::from_ref(pass.arena.value(value, at).unwrap())
        );
        assert_eq!(input, pass.arena.generics(facts, at).unwrap().as_ptr());
        assert!(pass.worklist.work() > MAX_WORK);
    });
}
#[test]
fn corrupted_generic_arity_misses_and_preserves_previous_complete_entry() {
    fixture(|_, roots, at| {
        let mut pass = transfer(roots, at);
        let function = roots[0];
        pass.function = Some(function);
        let formal = types::formal_facts(
            function,
            pass.all_live(),
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
        let formal = pass.adopt_generics(formal, at).unwrap();
        pass.generic = Some(formal);
        let ty = &function.body().signature.result;
        let first = pass.typed(ty, at).unwrap();
        let value = pass.memo[0].value;
        let external = pass.external();
        let invalid = vec![Value::default(), Value::default()];
        let invalid = pass
            .arena
            .insert_generics(&invalid, external, at, &mut pass.worklist.storage_session())
            .unwrap();
        pass.generic = Some(invalid);
        let pointer = std::ptr::from_ref(pass.arena.value(value, at).unwrap());
        let error = pass.typed(ty, at).err().unwrap();
        assert_eq!(error.code, "E_METADATA");
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(pass.memo.len(), 1);
        assert_eq!(
            pointer,
            std::ptr::from_ref(pass.arena.value(value, at).unwrap())
        );
        pass.generic = Some(formal);
        let recovered = pass.typed(ty, at).unwrap();
        assert!(pass.same(first, recovered, 0, at).unwrap());
    });
}
#[test]
fn equal_formal_names_from_distinct_checked_owners_never_reuse_a_memo_entry() {
    let source =
        input("def identity with any T(value of T) ret T requires [Task] =\n  return value\n");
    let module = ast::parse(&source).unwrap();
    let left = checked(&module);
    let right = checked(&module);
    let left_roots = local_roots(&left);
    let right_roots = local_roots(&right);
    let roots = [left_roots[0], right_roots[0]];
    let at = roots[0].body().span;
    let mut pass = transfer(&roots, at);
    let mut values = Vec::new();
    for function in roots {
        pass.function = Some(function);
        let formal = types::formal_facts(
            function,
            pass.all_live(),
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
        let formal = pass.adopt_generics(formal, at).unwrap();
        pass.generic = Some(formal);
        values.push(pass.typed(&function.body().signature.result, at).unwrap());
    }
    assert_eq!(pass.memo.len(), 2);
    assert!(pass.memo[0].function != pass.memo[1].function);
    assert!(!pass.same(values[0], values[1], 0, at).unwrap());
}

fn stage_miss<'roots, 'a, 'm>(
    roots: &'roots [TaskFunction<'a, 'm>],
    at: Span,
) -> (Transfer<'roots, 'a, 'm, 'a>, TypeMemo<'a, 'm>, ScratchId) {
    let mut pass = transfer(roots, at);
    let formal = types::formal_facts(
        roots[0],
        pass.all_live(),
        at,
        &mut pass.worklist.storage_session(),
    )
    .unwrap();
    let generic = pass.adopt_generics(formal, at).unwrap();
    pass.generic = Some(generic);
    for function in roots.iter().copied().take(4) {
        pass.function = Some(function);
        pass.typed(&function.body().signature.result, at).unwrap();
    }
    assert_eq!((pass.memo.len(), pass.memo.capacity()), (4, 4));
    let function = roots[4];
    pass.function = Some(function);
    let ty = &function.body().signature.result;
    let result = types::type_value(
        function,
        pass.arena.generics(generic, at).unwrap(),
        ty,
        pass.all_live(),
        at,
        &mut pass.worklist.storage_session(),
    )
    .unwrap();
    let value = pass.adopt_value(result, at).unwrap();
    let facts = pass.copy(generic, at).unwrap();
    let output = pass.copy(value, at).unwrap();
    (
        pass,
        TypeMemo {
            function,
            ty,
            kind: QueryKind::Type,
            facts,
            value,
            template: false,
        },
        output,
    )
}
fn five_functions() -> SourceSnapshot {
    input(
        "def first() ret Int requires [Task] =\n  return 1\n\
         def second() ret Int requires [Task] =\n  return 2\n\
         def third() ret Int requires [Task] =\n  return 3\n\
         def fourth() ret Int requires [Task] =\n  return 4\n\
         def fifth() ret Int requires [Task] =\n  return 5\n",
    )
}
#[test]
fn final_miss_control_work_exact_and_short_preserve_prior_members_after_vector_growth() {
    let source = five_functions();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[4].body().span;
    let cost = 4 * size_of::<TypeMemo<'_, '_>>().div_ceil(size_of::<usize>()) + 2 + 6;
    for short in [0, 1] {
        let (mut pass, entry, _output) = stage_miss(&roots, at);
        let value = pass.memo[0].value;
        let facts = pass.memo[0].facts;
        let value_pointer = std::ptr::from_ref(pass.arena.value(value, at).unwrap());
        let facts_pointer = pass.arena.generics(facts, at).unwrap().as_ptr();
        *pass.worklist.storage_session().work = MAX_WORK - cost + short;
        let result = pass.retain_type(entry, at);
        assert_eq!(pass.memo.capacity(), 8);
        assert_eq!(pass.worklist.work(), MAX_WORK + short);
        if short == 0 {
            result.unwrap();
            assert_eq!(pass.memo.len(), 5);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert_eq!(pass.memo.len(), 4);
        }
        assert!(value == pass.memo[0].value);
        assert!(facts == pass.memo[0].facts);
        assert_eq!(
            value_pointer,
            std::ptr::from_ref(pass.arena.value(value, at).unwrap())
        );
        assert_eq!(
            facts_pointer,
            pass.arena.generics(facts, at).unwrap().as_ptr()
        );
    }
}
#[test]
fn equal_allocation_locations_with_distinct_call_contexts_keep_distinct_inputs() {
    let source = input(
        "def identity with any T(value of T) ret T requires [Task] =\n  return value\n\
         def main() ret Int requires [Task] =\n  return 0\n",
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let function = roots[0];
    let at = function.body().span;
    let mut pass = transfer(&roots, at);
    pass.seed(at).unwrap();
    let initial = pass.memo.len();
    let contexts = [
        pass.worklist.discovery_key(0).unwrap(),
        pass.worklist.discovery_key(1).unwrap(),
    ];
    assert!(contexts[0] != contexts[1]);
    pass.function = Some(function);
    let mut owners = [None, None];
    for (index, context) in contexts.into_iter().enumerate() {
        let cell = CellSite {
            allocation: site(at),
            calls: vec![site(at)],
            owner: 0,
            context: Some(context),
        };
        let input = vec![Value {
            local: true,
            cells: BTreeSet::from([cell.clone()]),
            ..Value::default()
        }];
        let external = pass.external();
        let facts = pass
            .arena
            .insert_generics(&input, external, at, &mut pass.worklist.storage_session())
            .unwrap();
        pass.generic = Some(facts);
        let value = pass.typed(&function.body().signature.result, at).unwrap();
        assert!(pass.arena.value(value, at).unwrap().cells.contains(&cell));
        owners[index] = Some((facts, value));
    }
    assert_eq!(pass.memo.len(), initial + 2);
    let (left, left_value) = owners[0].unwrap();
    let (right, right_value) = owners[1].unwrap();
    assert!(!pass.same(left_value, right_value, 0, at).unwrap());
    pass.generic = Some(left);
    let left_again = pass.typed(&function.body().signature.result, at).unwrap();
    assert!(pass.same(left_value, left_again, 0, at).unwrap());
    pass.generic = Some(right);
    let right_again = pass.typed(&function.body().signature.result, at).unwrap();
    assert!(pass.same(right_value, right_again, 0, at).unwrap());
    assert_eq!(pass.memo.len(), initial + 2);
}
#[test]
fn late_miss_vector_memory_exact_and_short_preserve_prior_members_and_staged_owners() {
    let source = five_functions();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[4].body().span;
    for short in [0, 1] {
        let (mut pass, entry, output) = stage_miss(&roots, at);
        let value = pass.memo[0].value;
        let facts = pass.memo[0].facts;
        let value_pointer = std::ptr::from_ref(pass.arena.value(value, at).unwrap());
        let facts_pointer = pass.arena.generics(facts, at).unwrap().as_ptr();
        let output_pointer = std::ptr::from_ref(pass.arena.value(output, at).unwrap());
        let overlap = 8 * size_of::<TypeMemo<'_, '_>>();
        *pass.worklist.storage_session().peak = 0;
        pass.charge(0, at).unwrap();
        let control = pass.worklist.peak_metadata_bytes() - pass.all_live();
        let retained = MAXIMUM - pass.all_live() - control - overlap + short;
        assert!(retained > 0);
        pass.reserve(retained, at).unwrap();
        let result = pass.retain_type(entry, at);
        if short == 0 {
            result.unwrap();
            assert_eq!((pass.memo.len(), pass.memo.capacity()), (5, 8));
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert_eq!((pass.memo.len(), pass.memo.capacity()), (4, 4));
        }
        assert_eq!(
            value_pointer,
            std::ptr::from_ref(pass.arena.value(value, at).unwrap())
        );
        assert_eq!(
            facts_pointer,
            pass.arena.generics(facts, at).unwrap().as_ptr()
        );
        assert_eq!(
            output_pointer,
            std::ptr::from_ref(pass.arena.value(output, at).unwrap())
        );
    }
}
#[test]
fn type_and_task_result_queries_at_one_checked_occurrence_never_cross_entries() {
    let source = input(
        "alias Job to Function () ret (Cell of (Int)) requires []\n\
         def inspect(jobs of List of Job) ret Int requires [Task] =\n  return 0\n",
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let function = roots[0];
    let at = function.body().span;
    let ty = &function.body().parameters[0].binding.ty;
    let mut pass = transfer(&roots, at);
    pass.function = Some(function);
    let formal = types::formal_facts(
        function,
        pass.all_live(),
        at,
        &mut pass.worklist.storage_session(),
    )
    .unwrap();
    pass.generic = Some(pass.adopt_generics(formal, at).unwrap());
    let complete = pass.typed(ty, at).unwrap();
    let result = pass.task_result(ty, at).unwrap();
    assert!(pass.arena.value(complete, at).unwrap().empty());
    assert!(pass.arena.value(result, at).unwrap().local);
    assert_eq!(pass.memo.len(), 2);
    assert!(std::ptr::eq(pass.memo[0].ty, pass.memo[1].ty));
    assert!(pass.memo[0].kind != pass.memo[1].kind);
    for _ in 0..2 {
        let full_again = pass.typed(ty, at).unwrap();
        let result_again = pass.task_result(ty, at).unwrap();
        assert!(pass.same(complete, full_again, 0, at).unwrap());
        assert!(pass.same(result, result_again, 0, at).unwrap());
        assert!(!pass.same(complete, result_again, 0, at).unwrap());
    }
    assert_eq!(pass.memo.len(), 2);
}

#[test]
fn actual_first_retains_full_fallback_then_declaration_template_serves_later_contexts() {
    fixture(|_, roots, at| {
        let function = roots[0];
        let mut pass = transfer(roots, at);
        pass.function = Some(function);
        let external = pass.external();
        let local = pass
            .arena
            .insert_generics(
                &vec![Value {
                    local: true,
                    ..Value::default()
                }],
                external,
                at,
                &mut pass.worklist.storage_session(),
            )
            .unwrap();
        pass.generic = Some(local);
        let ty = &function.body().signature.result;
        let first = pass.typed(ty, at).unwrap();
        assert!(pass.arena.value(first, at).unwrap().local);
        assert_eq!(pass.memo.len(), 1);
        assert!(!pass.memo[0].template);
        let formal = types::formal_facts(
            function,
            pass.all_live(),
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
        let formal = pass.adopt_generics(formal, at).unwrap();
        pass.generic = Some(formal);
        let declared = pass.typed(ty, at).unwrap();
        assert_eq!(pass.memo.len(), 2);
        assert!(pass.memo[1].template);
        assert!(!pass.arena.value(declared, at).unwrap().formals.empty());
        let external = pass.external();
        let scalar = pass
            .arena
            .insert_generics(
                &vec![Value::default()],
                external,
                at,
                &mut pass.worklist.storage_session(),
            )
            .unwrap();
        pass.generic = Some(scalar);
        let actual = pass.typed(ty, at).unwrap();
        assert_eq!(pass.memo.len(), 3);
        assert!(!pass.memo[2].template);
        assert!(pass.arena.value(actual, at).unwrap().empty());
        pass.generic = Some(local);
        let repeated = pass.typed(ty, at).unwrap();
        assert!(pass.same(first, repeated, 0, at).unwrap());
        assert_eq!(pass.memo.len(), 3);
    });
}

#[test]
fn equivalent_checked_occurrences_qualify_separately_and_actual_outputs_keep_exact_keys() {
    fixture(|_, roots, at| {
        let function = roots[0];
        let mut pass = transfer(roots, at);
        pass.function = Some(function);
        let formal = types::formal_facts(
            function,
            pass.all_live(),
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
        let formal = pass.adopt_generics(formal, at).unwrap();
        pass.generic = Some(formal);
        let result = &function.body().signature.result;
        let parameter = &function.body().parameters[0].binding.ty;
        assert!(!std::ptr::eq(result, parameter));
        let left = pass.typed(result, at).unwrap();
        let right = pass.typed(parameter, at).unwrap();
        assert!(pass.same(left, right, 0, at).unwrap());
        assert_eq!(pass.memo.len(), 2);
        assert!(pass.memo.iter().all(|entry| entry.template));
        assert!(!std::ptr::eq(pass.memo[0].ty, pass.memo[1].ty));
        let external = pass.external();
        let local = pass
            .arena
            .insert_generics(
                &vec![Value {
                    local: true,
                    ..Value::default()
                }],
                external,
                at,
                &mut pass.worklist.storage_session(),
            )
            .unwrap();
        pass.generic = Some(local);
        let left = pass.typed(result, at).unwrap();
        let right = pass.typed(parameter, at).unwrap();
        assert!(pass.same(left, right, 0, at).unwrap());
        assert_eq!(pass.memo.len(), 4);
        assert!(pass.memo[2].ty == result && pass.memo[3].ty == parameter);
    });
}
