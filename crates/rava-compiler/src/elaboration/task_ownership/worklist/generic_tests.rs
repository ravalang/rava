use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};

const PROGRAM: &str = "def pair with any T, U(first of T, second of U) ret T =\r\n  return first\r\ndef wrapper(from item of Int) ret Int =\r\n  let first be call pair(first: item, second: 1)\r\n  let second be call pair(first: item, second: 2)\r\n  return item\r\n";
fn fixture(test: impl FnOnce(&Checker<'_>, &Checker<'_>, &SourceSnapshot)) {
    let input = SourceStore::default()
        .add(
            "task-generic-worklist-λ.rava",
            PROGRAM.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ast::parse(&input).unwrap();
    let mut a = Checker::new(&module).unwrap();
    a.check_all().unwrap();
    let mut b = Checker::new(&module).unwrap();
    b.check_all().unwrap();
    test(&a, &b, &input);
}
fn function<'a, 'm>(checker: &'a Checker<'m>, name: &str) -> TaskFunction<'a, 'm> {
    TaskFunction::new(
        CheckedRowView::new(checker),
        checker.names[name],
        checker.functions[checker.names[name]]
            .as_ref()
            .unwrap()
            .span,
    )
    .unwrap()
}
fn at(source: &SourceSnapshot) -> Span {
    source.span(0..3).unwrap()
}
fn local<'a, 'm>() -> Value<'a, 'm> {
    Value {
        local: true,
        ..Value::default()
    }
}
fn cell(source: &SourceSnapshot) -> CellSite {
    CellSite {
        allocation: site(at(source)),
        calls: Vec::new(),
        owner: 7,
        context: None,
    }
}
fn call_site(list: &mut TaskWorklist<'_, '_>, key: TransferKey, index: usize) -> CallSite {
    let function = list.view(key).unwrap().function();
    let Statement::Let(_, expression) = &function.body().body[index] else {
        panic!("checked call")
    };
    list.call_site(key, expression, 4096).unwrap()
}
fn request<'a, 'm>(
    list: &mut TaskWorklist<'a, 'm>,
    function: TaskFunction<'a, 'm>,
    generics: &GenericFacts<'a, 'm>,
    caller: Option<CallSite>,
    at: Span,
) -> TransferKey {
    list.request_with_generics(
        function,
        &Environment::new(),
        generics,
        &CellStore::new(),
        caller,
        at,
        false,
        4096,
    )
    .unwrap()
}
fn drain(list: &mut TaskWorklist<'_, '_>, at: Span) -> Vec<TransferKey> {
    let mut keys = Vec::new();
    while let Some(key) = list.next(4096, at).unwrap() {
        keys.push(key);
    }
    keys
}
fn validate(error: &Diagnostic, source: &SourceSnapshot) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}
fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let alignment = std::mem::align_of::<K>()
        .max(std::mem::align_of::<V>())
        .max(std::mem::align_of::<usize>());
    (1 + (count - 1) / 5)
        * (13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment)
}
fn value_backing(value: &Value<'_, '_>) -> usize {
    assert!(value.closures.is_empty());
    tree::<FormalKey, ()>(value.formals.membership.len())
        + value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
        + tree::<CellSite, ()>(value.cells.len())
        + value
            .cells
            .iter()
            .map(|site| site.calls.capacity() * size_of::<Site>())
            .sum::<usize>()
        + tree::<String, Value<'_, '_>>(value.fields.len())
        + value
            .fields
            .iter()
            .map(|(name, value)| name.capacity() + value_backing(value))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(value_backing).sum::<usize>()
}
fn generic_backing(value: &GenericFacts<'_, '_>) -> usize {
    value.capacity() * size_of::<Value<'_, '_>>() + value.iter().map(value_backing).sum::<usize>()
}
fn env_backing(value: &Environment<'_, '_>) -> usize {
    tree::<usize, Value<'_, '_>>(value.len()) + value.values().map(value_backing).sum::<usize>()
}
fn store_backing(value: &CellStore<'_, '_>) -> usize {
    tree::<CellSite, CellState<'_, '_>>(value.len())
        + value
            .iter()
            .map(|(site, state)| {
                site.calls.capacity() * size_of::<Site>() + value_backing(&state.contents)
            })
            .sum::<usize>()
}
fn measured(list: &TaskWorklist<'_, '_>) -> usize {
    let mut bytes = size_of::<TaskWorklist<'_, '_>>()
        + list.entries.capacity() * size_of::<Entry<'_, '_>>()
        + list.role_indexes.capacity() * size_of::<Option<roles::RoleIndex<'_>>>()
        + list.contexts.capacity() * size_of::<ContextKey>()
        + list.queue.capacity() * size_of::<usize>()
        + tree::<TransferKey, usize>(list.index.len())
        + tree::<FunctionKey, usize>(list.owners.len())
        + tree::<ContextKey, InvocationId>(list.context_index.len());
    for cache in list.role_indexes.iter().flatten() {
        bytes += cache.calls.capacity() * size_of::<roles::BorrowedCall<'_>>()
            + tree::<usize, usize>(cache.index.len());
    }
    for entry in &list.entries {
        bytes += env_backing(entry.incoming.value())
            + generic_backing(entry.incoming_generics.value())
            + store_backing(entry.incoming_cells.value())
            + (entry.callers.capacity() + entry.callees.capacity()) * size_of::<TransferKey>()
            + entry.sites.capacity() * size_of::<CallerSite>();
        if let Some(result) = &entry.result {
            bytes += value_backing(result.returned.value()) + store_backing(result.cells.value());
        }
    }
    bytes
}

#[test]
fn generic_growth_joins_exact_ordinals_and_requeues_with_unchanged_runtime_inputs() {
    fixture(|a, b, source| {
        let target = function(a, "pair");
        let foreign = function(b, "pair");
        let a0 = storage::formal(target, 0, 8192, at(source)).unwrap();
        let b1 = storage::formal(foreign, 1, 8192, at(source)).unwrap();
        let left = vec![a0.value().clone(), Value::default()];
        let right = vec![local(), b1.value().clone()];
        let mut list = TaskWorklist::new(8192, at(source)).unwrap();
        let key = request(&mut list, target, &left, None, at(source));
        assert!(drain(&mut list, at(source)) == [key]);
        let same = request(&mut list, target, &right, None, at(source));
        assert!(same == key);
        let facts = list.view(key).unwrap().incoming_generics();
        assert_eq!(facts.len(), 2);
        assert!(facts[0].local && facts[0].formals == a0.value().formals);
        assert!(facts[1].formals.encounter[0].function == foreign);
        assert_eq!(facts[1].formals.encounter[0].ordinal, 1);
        assert!(list.view(key).unwrap().incoming().is_empty());
        assert!(list.view(key).unwrap().incoming_cells().is_empty());
        assert_eq!(list.metadata_bytes(), measured(&list));
        assert!(drain(&mut list, at(source)) == [key]);
        let bytes = list.metadata_bytes();
        request(&mut list, target, &right, None, at(source));
        assert!(drain(&mut list, at(source)).is_empty());
        assert_eq!(list.metadata_bytes(), bytes);
        assert!(list.discovery_keys().collect::<Vec<_>>() == [key]);
    });
}

#[test]
fn static_role_alternatives_join_inputs_without_merging_exact_rows_or_distinct_sites() {
    fixture(|a, b, source| {
        let pair_a = function(a, "pair");
        let pair_b = function(b, "pair");
        let mut list = TaskWorklist::new(8192, at(source)).unwrap();
        let root = list
            .request(
                function(a, "wrapper"),
                &Environment::new(),
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .unwrap();
        let first = call_site(&mut list, root, 0);
        let left = request(
            &mut list,
            pair_a,
            &vec![local(), Value::default()],
            Some(first),
            first.role.span,
        );
        let alternative = request(
            &mut list,
            pair_b,
            &vec![Value::default(), local()],
            Some(first),
            first.role.span,
        );
        assert!(left.function != alternative.function && left.invocation == alternative.invocation);
        let second = call_site(&mut list, root, 1);
        let separate = request(
            &mut list,
            pair_a,
            &vec![Value::default(), local()],
            Some(second),
            second.role.span,
        );
        assert!(left.invocation != separate.invocation);
        let a0 = storage::formal(pair_a, 0, 8192, at(source)).unwrap();
        let a1 = storage::formal(pair_a, 1, 8192, at(source)).unwrap();
        let synthetic = request(
            &mut list,
            pair_a,
            &vec![a0.value().clone(), a1.value().clone()],
            None,
            at(source),
        );
        assert!(
            synthetic.invocation != left.invocation && synthetic.invocation != separate.invocation
        );
        assert!(list.view(left).unwrap().incoming_generics()[0].local);
        assert!(list.view(left).unwrap().incoming_generics()[1].empty());
        assert!(list.view(alternative).unwrap().incoming_generics()[0].empty());
        assert!(list.view(alternative).unwrap().incoming_generics()[1].local);
        assert!(list.view(separate).unwrap().incoming_generics()[0].empty());
        assert_eq!((list.contexts.len(), list.entries.len()), (4, 5));
        assert_eq!(
            list.entries
                .iter()
                .map(|entry| entry.callees.len())
                .sum::<usize>(),
            3
        );
        assert!(
            list.discovery_keys().collect::<Vec<_>>()
                == [root, left, alternative, separate, synthetic]
        );
        assert_eq!(list.metadata_bytes(), measured(&list));
    });
}

#[test]
fn missing_wrong_arity_and_malformed_formals_leave_graph_and_inputs_unchanged() {
    fixture(|a, _, source| {
        let target = function(a, "pair");
        let mut list = TaskWorklist::new(8192, at(source)).unwrap();
        let root = list
            .request(
                function(a, "wrapper"),
                &Environment::new(),
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .unwrap();
        let caller = call_site(&mut list, root, 0);
        let before = (
            list.metadata_bytes(),
            list.contexts.len(),
            list.entries.len(),
            list.queue.len(),
            list.entries[0].callees.len(),
        );
        for facts in [
            Vec::new(),
            vec![Value::default()],
            vec![Value::default(); 3],
        ] {
            let work = list.work();
            let error = list
                .request_with_generics(
                    target,
                    &Environment::new(),
                    &facts,
                    &CellStore::new(),
                    Some(caller),
                    caller.role.span,
                    false,
                    4096,
                )
                .err()
                .unwrap();
            validate(&error, source);
            assert!(
                error
                    .labels
                    .iter()
                    .any(|label| label.span == caller.role.span)
            );
            assert_eq!(list.work(), work + 3);
            assert_eq!(
                before,
                (
                    list.metadata_bytes(),
                    list.contexts.len(),
                    list.entries.len(),
                    list.queue.len(),
                    list.entries[0].callees.len()
                )
            );
        }
        let error = list
            .request(
                target,
                &Environment::new(),
                &CellStore::new(),
                Some(caller),
                caller.role.span,
                false,
                4096,
            )
            .err()
            .unwrap();
        validate(&error, source);
        let formal = storage::formal(target, 0, 8192, at(source)).unwrap();
        let mut malformed = formal.value().clone();
        malformed.formals.encounter[0].rigid = usize::MAX;
        let error = list
            .request_with_generics(
                target,
                &Environment::new(),
                &vec![malformed, Value::default()],
                &CellStore::new(),
                Some(caller),
                caller.role.span,
                false,
                4096,
            )
            .err()
            .unwrap();
        validate(&error, source);
        assert_eq!(
            before,
            (
                list.metadata_bytes(),
                list.contexts.len(),
                list.entries.len(),
                list.queue.len(),
                list.entries[0].callees.len()
            )
        );
        assert_eq!(list.metadata_bytes(), measured(&list));
        assert!(list.view(root).unwrap().incoming_generics().is_empty());
        assert!(list.peak_metadata_bytes() > list.baseline + list.metadata_bytes());
    });
}

#[test]
fn generic_request_exact_short_metadata_and_work_preserve_all_input_owners() {
    fixture(|a, _, source| {
        let target = function(a, "pair");
        let large = Value {
            fields: (0..20)
                .map(|i| (format!("{}-λ-{i}", "field".repeat(8)), local()))
                .collect(),
            ..Value::default()
        };
        let facts = vec![large, Value::default()];
        let mut probe = TaskWorklist::new(8192, at(source)).unwrap();
        request(&mut probe, target, &facts, None, at(source));
        let peak = probe.peak_metadata_bytes() - probe.baseline;
        let bytes = probe.metadata_bytes();
        let work = probe.work();
        assert_eq!(bytes, measured(&probe));
        drop(probe);
        for _ in 0..3 {
            let exact = MAXIMUM - peak;
            let mut list = TaskWorklist::new(exact, at(source)).unwrap();
            let key = request(&mut list, target, &facts, None, at(source));
            assert_eq!(
                (
                    list.metadata_bytes(),
                    list.peak_metadata_bytes(),
                    list.work()
                ),
                (bytes, MAXIMUM, work)
            );
            assert!(list.view(key).unwrap().incoming_generics() == &facts);
            let mut list = TaskWorklist::new(exact + 1, at(source)).unwrap();
            let before = (
                list.metadata_bytes(),
                list.entries.capacity(),
                list.contexts.capacity(),
                list.queue.capacity(),
            );
            let error = list
                .request_with_generics(
                    target,
                    &Environment::new(),
                    &facts,
                    &CellStore::new(),
                    None,
                    at(source),
                    false,
                    4096,
                )
                .err()
                .unwrap();
            validate(&error, source);
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(
                before,
                (
                    list.metadata_bytes(),
                    list.entries.capacity(),
                    list.contexts.capacity(),
                    list.queue.capacity()
                )
            );
            assert!(
                list.index.is_empty() && list.owners.is_empty() && list.context_index.is_empty()
            );
            assert!(list.work() > 0);
        }
        let mut list = TaskWorklist::new(8192, at(source)).unwrap();
        let key = request(
            &mut list,
            target,
            &vec![Value::default(); 2],
            None,
            at(source),
        );
        drain(&mut list, at(source));
        let before_work = list.work();
        request(&mut list, target, &facts, None, at(source));
        let cost = list.work() - before_work;
        let mut list = TaskWorklist::new(8192, at(source)).unwrap();
        let old = request(
            &mut list,
            target,
            &vec![Value::default(); 2],
            None,
            at(source),
        );
        drain(&mut list, at(source));
        assert!(key.function == old.function);
        let before = (
            list.metadata_bytes(),
            list.entries.capacity(),
            list.contexts.capacity(),
            list.queue.capacity(),
        );
        list.work = MAX_WORK - (cost - 1);
        let error = list
            .request_with_generics(
                target,
                &Environment::new(),
                &facts,
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .err()
            .unwrap();
        validate(&error, source);
        assert_eq!(list.work(), MAX_WORK + 1);
        assert_eq!(
            before,
            (
                list.metadata_bytes(),
                list.entries.capacity(),
                list.contexts.capacity(),
                list.queue.capacity()
            )
        );
        assert!(
            list.view(old)
                .unwrap()
                .incoming_generics()
                .iter()
                .all(Value::empty)
        );
        assert!(list.queue.is_empty());
        assert_eq!(list.metadata_bytes(), measured(&list));
    });
}

#[test]
fn immutable_body_input_and_normal_exit_copies_share_the_arena_cursor() {
    fixture(|a, _, source| {
        use storage::working::TransferScratch;
        let target = function(a, "pair");
        let formal = storage::formal(target, 0, 8192, at(source)).unwrap();
        let facts = vec![formal.value().clone(), Value::default()];
        let incoming = Environment::from([(target.body().parameters[0].binding.id, local())]);
        let cells = CellStore::from([(
            cell(source),
            CellState {
                contents: local(),
                multiple: false,
            },
        )]);
        let mut list = TaskWorklist::new(8192, at(source)).unwrap();
        let key = list
            .request_with_generics(
                target,
                &incoming,
                &facts,
                &cells,
                None,
                at(source),
                false,
                4096,
            )
            .unwrap();
        let mut arena =
            TransferScratch::new(list.baseline + list.metadata_bytes() + 4096, at(source)).unwrap();
        let mut environment = Some(
            list.copy_incoming(key, 4096 + arena.metadata_bytes(), at(source))
                .unwrap(),
        );
        let live = list.baseline
            + list.metadata_bytes()
            + 4096
            + environment.as_ref().unwrap().metadata_bytes();
        let e = arena
            .adopt_environment(
                &mut environment,
                live,
                at(source),
                &mut list.storage_session(),
            )
            .unwrap();
        let mut generics = Some(
            list.copy_incoming_generics(key, 4096 + arena.metadata_bytes(), at(source))
                .unwrap(),
        );
        let buffer = generics.as_ref().unwrap().value().as_ptr();
        let live = list.baseline
            + list.metadata_bytes()
            + 4096
            + generics.as_ref().unwrap().metadata_bytes();
        let g = arena
            .adopt_generics(&mut generics, live, at(source), &mut list.storage_session())
            .unwrap();
        assert_eq!(arena.generics(g, at(source)).unwrap().as_ptr(), buffer);
        let mut state = Some(
            list.copy_incoming_cells(key, 4096 + arena.metadata_bytes(), at(source))
                .unwrap(),
        );
        let live =
            list.baseline + list.metadata_bytes() + 4096 + state.as_ref().unwrap().metadata_bytes();
        let s = arena
            .adopt_store(&mut state, live, at(source), &mut list.storage_session())
            .unwrap();
        assert!(environment.is_none() && generics.is_none() && state.is_none());
        assert!(arena.environment(e, at(source)).unwrap() == &incoming);
        assert!(arena.generics(g, at(source)).unwrap() == &facts);
        assert!(arena.store(s, at(source)).unwrap() == &cells);
        let scratch = 4096 + arena.metadata_bytes();
        assert!(
            list.copy_returned(key, scratch, at(source))
                .unwrap()
                .is_none()
        );
        assert!(
            list.copy_outgoing_cells(key, scratch, at(source))
                .unwrap()
                .is_none()
        );
        list.publish(
            key,
            false,
            &Value::default(),
            &CellStore::new(),
            scratch,
            at(source),
        )
        .unwrap();
        assert!(
            list.copy_returned(key, scratch, at(source))
                .unwrap()
                .is_none()
        );
        assert!(
            list.copy_outgoing_cells(key, scratch, at(source))
                .unwrap()
                .is_none()
        );
        list.publish(
            key,
            true,
            &Value::default(),
            &CellStore::new(),
            scratch,
            at(source),
        )
        .unwrap();
        let before = list.work();
        let returned = list
            .copy_returned(key, scratch, at(source))
            .unwrap()
            .unwrap();
        assert!(returned.value().empty());
        let outgoing = list
            .copy_outgoing_cells(key, scratch + returned.metadata_bytes(), at(source))
            .unwrap()
            .unwrap();
        assert!(outgoing.value().is_empty());
        assert!(list.work() > before);
        assert!(list.view(key).unwrap().incoming_cells() == &cells);
        assert!(list.view(key).unwrap().incoming_generics() == &facts);
        assert_eq!(list.metadata_bytes(), measured(&list));
        assert!(
            list.peak_metadata_bytes()
                >= list.baseline + list.metadata_bytes() + arena.metadata_bytes()
        );
    });
}
