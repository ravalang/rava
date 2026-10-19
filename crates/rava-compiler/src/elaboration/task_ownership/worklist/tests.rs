use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};

const PROGRAM: &str = "def first(from item of Int) ret Int =\n  let ignored1 be call second()\n  let ignored2 be call second()\n  return item\ndef second() ret Int =\n  let ignored3 be call third()\n  return 2\ndef third() ret Int =\n  let ignored4 be call first(from: 3)\n  return 3\n";
fn fixture(test: impl FnOnce(&Checker<'_>, &Checker<'_>, &SourceSnapshot)) {
    let input = SourceStore::default()
        .add(
            "worklist-λ.rava",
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
fn at(input: &SourceSnapshot) -> Span {
    input.span(0..3).unwrap()
}
fn local<'a, 'm>() -> Value<'a, 'm> {
    Value {
        local: true,
        ..Value::default()
    }
}
fn cell(input: &SourceSnapshot) -> CellSite {
    CellSite {
        allocation: site(at(input)),
        calls: Vec::new(),
        owner: 1,
        context: None,
    }
}
fn request<'a, 'm>(
    list: &mut TaskWorklist<'a, 'm>,
    function: TaskFunction<'a, 'm>,
    caller: Option<TransferKey>,
    at: Span,
) -> TransferKey {
    let caller = caller.map(|key| caller_site(list, key, 0));
    let at = caller.map_or(at, |site| site.role.span);
    list.request(
        function,
        &Environment::new(),
        &CellStore::new(),
        caller,
        at,
        false,
        4096,
    )
    .unwrap()
}
fn call_expression<'a>(function: TaskFunction<'a, '_>, index: usize) -> &'a Expr {
    let expression = match &function.body().body[index] {
        Statement::Let(_, expression) | Statement::Perform(expression) => expression,
        _ => panic!("checked call statement"),
    };
    assert!(matches!(expression.kind, Kind::Call { .. }));
    expression
}
fn caller_site(list: &mut TaskWorklist<'_, '_>, key: TransferKey, index: usize) -> CallSite {
    let function = list.view(key).unwrap().function();
    list.call_site(key, call_expression(function, index), 4096)
        .unwrap()
}
fn drain(list: &mut TaskWorklist<'_, '_>, at: Span) -> Vec<TransferKey> {
    let mut out = Vec::new();
    while let Some(key) = list.next(4096, at).unwrap() {
        out.push(key);
    }
    out
}
fn validate(error: &Diagnostic, input: &SourceSnapshot) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| input.slice(label.span).is_ok())
    );
}
#[test]
fn requests_keep_checked_row_identity_discovery_order_and_stable_storage() {
    fixture(|a, b, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let first = function(a, "first");
        let foreign = function(b, "first");
        let env = Environment::from([(first.body().parameters[0].binding.id, local())]);
        let key = list
            .request(
                first,
                &env,
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .unwrap();
        let retained = list.metadata_bytes();
        list.request(
            first,
            &env,
            &CellStore::new(),
            None,
            at(source),
            false,
            4096,
        )
        .unwrap();
        assert_eq!(list.metadata_bytes(), retained);
        let other = request(&mut list, foreign, None, at(source));
        assert!(key != other);
        let view = list.view(key).unwrap();
        assert!(view.function() == first && view.incoming() == &env);
        assert!(view.incoming_cells().is_empty() && view.result().is_none() && !view.repeated());
        assert!(drain(&mut list, at(source)) == [key, other]);
    });
}
#[test]
fn growing_inputs_requeue_once_and_preserve_original_arguments() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let target = function(a, "first");
        let key = request(&mut list, target, None, at(source));
        drain(&mut list, at(source));
        let env = Environment::from([(7, local())]);
        let contents = CellStore::from([(
            cell(source),
            CellState {
                contents: local(),
                multiple: true,
            },
        )]);
        list.request(target, &env, &contents, None, at(source), false, 4096)
            .unwrap();
        list.request(target, &env, &contents, None, at(source), false, 4096)
            .unwrap();
        let view = list.view(key).unwrap();
        assert!(view.incoming() == &env && view.incoming_cells() == &contents);
        assert!(env[&7].local && contents.values().next().unwrap().multiple);
        assert!(drain(&mut list, at(source)) == [key]);
    });
}

fn recursive_callback_context<'a, 'm>(
    checker: &'a Checker<'m>,
    source: &SourceSnapshot,
    mixed: bool,
) -> (TaskWorklist<'a, 'm>, TransferKey, CallSite) {
    let mut list = TaskWorklist::new(4096, at(source)).unwrap();
    let target = function(checker, "first");
    let root = request(&mut list, target, None, at(source));
    let direct = caller_site(&mut list, root, 0);
    let callback = list
        .callback_site(direct, call_expression(target, 0), None, 4096)
        .unwrap();
    let folded = list
        .request(
            target,
            &Environment::new(),
            &CellStore::new(),
            Some(callback),
            callback.role.span,
            false,
            4096,
        )
        .unwrap();
    assert!(folded == root);
    if mixed {
        let ordinary = list
            .request(
                target,
                &Environment::new(),
                &CellStore::new(),
                Some(direct),
                direct.role.span,
                false,
                4096,
            )
            .unwrap();
        assert!(ordinary == root);
    }
    drain(&mut list, at(source));
    (list, root, callback)
}

#[test]
fn callback_publication_keeps_graph_edges_and_only_notifies_ordinary_consumers() {
    fixture(|a, _, source| {
        for mixed in [false, true] {
            let (mut list, key, callback) = recursive_callback_context(a, source, mixed);
            let changed = CellStore::from([(
                cell(source),
                CellState {
                    contents: local(),
                    multiple: true,
                },
            )]);
            list.publish(key, true, &local(), &changed, 4096, at(source))
                .unwrap();
            let entry = &list.entries[list.index[&key]];
            assert!(entry.callers == [key] && entry.callees == [key] && entry.repeated);
            assert_eq!(entry.sites.len(), if mixed { 3 } else { 2 });
            let result = list.view(key).unwrap().result().unwrap();
            assert!(result.returned.local && result.cells[&cell(source)].contents.local);
            let queued = drain(&mut list, at(source));
            assert!(queued == if mixed { vec![key] } else { Vec::new() });

            // Callback-only edges still grow their worker inputs and therefore
            // retain the worker's own fixed-point and Cell safety checks.
            let incoming = Environment::from([(7, local())]);
            let grown = list
                .request(
                    function(a, "first"),
                    &incoming,
                    &changed,
                    Some(callback),
                    callback.role.span,
                    false,
                    4096,
                )
                .unwrap();
            assert!(grown == key);
            assert!(drain(&mut list, at(source)) == [key]);
            assert!(list.view(key).unwrap().incoming()[&7].local);
            assert!(
                list.view(key).unwrap().incoming_cells()[&cell(source)]
                    .contents
                    .local
            );
            assert_eq!(list.metadata_bytes(), measured_backing(&list));
        }
    });
}

#[test]
fn filtered_publication_keeps_exact_short_work_and_metadata_rollback() {
    fixture(|a, _, source| {
        for mixed in [false, true] {
            let make = || {
                let (mut list, key, _) = recursive_callback_context(a, source, mixed);
                list.publish(
                    key,
                    true,
                    &Value::default(),
                    &CellStore::new(),
                    4096,
                    at(source),
                )
                .unwrap();
                drain(&mut list, at(source));
                (list, key)
            };
            let output = Value {
                fields: BTreeMap::from([("captured-λ".into(), local())]),
                ..Value::default()
            };
            let (mut probe, key) = make();
            probe.peak = probe.baseline + probe.retained;
            let before_work = probe.work();
            probe
                .publish(key, true, &output, &CellStore::new(), 4096, at(source))
                .unwrap();
            let work = probe.work() - before_work;
            let additional = probe.peak_metadata_bytes() - probe.baseline;
            assert!(work > 0 && work < MAX_WORK && additional > 0 && additional < MAXIMUM);
            for metadata in [false, true] {
                for short in [false, true] {
                    let (mut list, key) = make();
                    let retained = list.metadata_bytes();
                    let queue = list.queue.clone();
                    let index = list.index[&key];
                    let callers = list.entries[index].callers.clone();
                    let callees = list.entries[index].callees.clone();
                    let sites = list.entries[index].sites.clone();
                    if metadata {
                        list.baseline = MAXIMUM - additional + usize::from(short);
                        list.peak = list.baseline + list.retained;
                    } else {
                        list.work = MAX_WORK - work + usize::from(short);
                    }
                    let before_work = list.work();
                    let result =
                        list.publish(key, true, &output, &CellStore::new(), 4096, at(source));
                    if short {
                        let error = result.err().unwrap();
                        validate(&error, source);
                        assert_eq!(error.code, "E_LIMIT");
                        assert_eq!(list.metadata_bytes(), retained);
                        assert!(list.queue == queue);
                        assert!(list.view(key).unwrap().result().unwrap().returned.empty());
                        assert!(list.work() >= before_work);
                        if !metadata {
                            assert_eq!(list.work(), MAX_WORK + 1);
                        }
                    } else {
                        result.unwrap();
                        assert!(list.view(key).unwrap().result().unwrap().returned == &output);
                        if metadata {
                            assert_eq!(list.peak_metadata_bytes(), MAXIMUM);
                        } else {
                            assert_eq!(list.work(), MAX_WORK);
                        }
                    }
                    assert!(list.entries[index].callers == callers);
                    assert!(list.entries[index].callees == callees);
                    assert!(list.entries[index].sites == sites);
                    assert_eq!(list.metadata_bytes(), measured_backing(&list));
                }
            }
        }
    });
}
#[test]
fn first_publication_preserves_a_strong_write_and_later_results_join() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let caller = request(&mut list, function(a, "first"), None, at(source));
        let incoming = CellStore::from([(
            cell(source),
            CellState {
                contents: local(),
                multiple: false,
            },
        )]);
        let call = caller_site(&mut list, caller, 0);
        let key = list
            .request(
                function(a, "second"),
                &Environment::new(),
                &incoming,
                Some(call),
                call.role.span,
                false,
                4096,
            )
            .unwrap();
        drain(&mut list, at(source));
        let replaced = CellStore::from([(cell(source), CellState::default())]);
        list.publish(key, true, &Value::default(), &replaced, 4096, at(source))
            .unwrap();
        let view = list.view(key).unwrap();
        assert!(view.incoming_cells()[&cell(source)].contents.local);
        assert!(!view.result().unwrap().cells[&cell(source)].contents.local);
        assert!(drain(&mut list, at(source)) == [caller]);
        let retained = list.metadata_bytes();
        list.publish(key, true, &Value::default(), &replaced, 4096, at(source))
            .unwrap();
        assert_eq!(list.metadata_bytes(), retained);
        assert!(drain(&mut list, at(source)).is_empty());
        list.publish(key, true, &local(), &incoming, 4096, at(source))
            .unwrap();
        let result = list.view(key).unwrap().result().unwrap();
        assert!(
            result.normal_exit
                && result.returned.local
                && result.cells[&cell(source)].contents.local
        );
        assert!(drain(&mut list, at(source)) == [caller]);
    });
}
#[test]
fn diamond_results_reschedule_callers_in_discovery_order() {
    fixture(|a, b, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let left = request(&mut list, function(a, "second"), Some(root), at(source));
        let right = request(&mut list, function(b, "second"), Some(root), at(source));
        let target = function(a, "third");
        let shared = request(&mut list, target, Some(left), at(source));
        request(&mut list, target, Some(right), at(source));
        assert!(!list.view(shared).unwrap().repeated());
        drain(&mut list, at(source));
        list.publish(shared, true, &local(), &CellStore::new(), 4096, at(source))
            .unwrap();
        assert!(drain(&mut list, at(source)) == [left, right]);
        list.publish(left, true, &local(), &CellStore::new(), 4096, at(source))
            .unwrap();
        list.publish(
            right,
            true,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        assert!(drain(&mut list, at(source)) == [root]);
        let expected = local();
        assert!(list.view(shared).unwrap().result().unwrap().returned == &expected);
    });
}
#[test]
fn cycles_and_loops_propagate_repeated_execution_to_every_reached_descendant() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let first = function(a, "first");
        let root = request(&mut list, first, None, at(source));
        let second = request(&mut list, function(a, "second"), Some(root), at(source));
        drain(&mut list, at(source));
        request(&mut list, first, Some(second), at(source));
        assert!(list.view(root).unwrap().repeated());
        assert!(list.view(second).unwrap().repeated());
        assert!(drain(&mut list, at(source)) == [root, second]);
        request(&mut list, function(a, "second"), Some(root), at(source));
        assert!(list.view(second).unwrap().repeated());
        list.publish(
            root,
            true,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        assert!(drain(&mut list, at(source)) == [second]);
        let third = function(a, "third");
        let third_key = list
            .request(
                third,
                &Environment::new(),
                &CellStore::new(),
                None,
                at(source),
                true,
                4096,
            )
            .unwrap();
        assert!(list.view(third_key).unwrap().repeated());
        request(&mut list, third, Some(third_key), at(source));
        list.publish(
            third_key,
            true,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        assert!(list.view(third_key).unwrap().repeated());
    });
}
#[test]
fn unknown_keys_and_failed_publication_leave_state_and_dependencies_intact() {
    fixture(|a, b, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let key = request(&mut list, function(a, "first"), None, at(source));
        let mut unknown = caller_site(&mut list, key, 0);
        unknown.key.function = function(b, "first").key();
        let before = list.metadata_bytes();
        let failure = list
            .request(
                function(a, "second"),
                &Environment::new(),
                &CellStore::new(),
                Some(unknown),
                unknown.role.span,
                false,
                4096,
            )
            .err()
            .unwrap();
        validate(&failure, source);
        let failure = list
            .publish(
                unknown.key,
                true,
                &local(),
                &CellStore::new(),
                4096,
                at(source),
            )
            .err()
            .unwrap();
        validate(&failure, source);
        assert_eq!(list.metadata_bytes(), before);
        assert!(list.view(key).unwrap().result().is_none());
        assert!(drain(&mut list, at(source)) == [key]);
    });
}
#[test]
fn complete_peak_is_repeatable_at_exact_and_one_byte_short_baselines() {
    fixture(|a, _, source| {
        let target = function(a, "first");
        let env = Environment::from([(
            7,
            Value {
                fields: BTreeMap::from([("original field".into(), local())]),
                ..Value::default()
            },
        )]);
        let mut probe = TaskWorklist::new(4096, at(source)).unwrap();
        probe
            .request(
                target,
                &env,
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .unwrap();
        let extra_peak = probe.peak_metadata_bytes() - 4096;
        let mut exact = TaskWorklist::new(MAXIMUM - extra_peak, at(source)).unwrap();
        exact
            .request(
                target,
                &env,
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .unwrap();
        assert_eq!(exact.peak_metadata_bytes(), MAXIMUM);
        let mut short = TaskWorklist::new(MAXIMUM - extra_peak + 1, at(source)).unwrap();
        let retained = short.metadata_bytes();
        let failure = short
            .request(
                target,
                &env,
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .err()
            .unwrap();
        assert_eq!(failure.code, "E_LIMIT");
        validate(&failure, source);
        assert!(short.entries.is_empty() && short.index.is_empty() && short.queue.is_empty());
        assert!(
            short.contexts.is_empty() && short.context_index.is_empty() && short.owners.is_empty()
        );
        assert_eq!(short.metadata_bytes(), retained);
    });
}
#[test]
fn late_failure_preserves_previous_inputs_result_and_graph() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let target = function(a, "first");
        let key = request(&mut list, target, None, at(source));
        list.publish(key, true, &local(), &CellStore::new(), 4096, at(source))
            .unwrap();
        drain(&mut list, at(source));
        let original = list.metadata_bytes();
        let old_work = list.work();
        list.baseline = MAXIMUM - original - admission::workspace() - 1;
        let env = Environment::from([(7, local())]);
        let failure = list
            .request(target, &env, &CellStore::new(), None, at(source), false, 0)
            .err()
            .unwrap();
        assert_eq!(failure.code, "E_LIMIT");
        validate(&failure, source);
        assert_eq!(list.metadata_bytes(), original);
        assert!(list.work() > old_work);
        let view = list.view(key).unwrap();
        assert!(view.incoming().is_empty() && view.result().unwrap().returned.local);
        assert!(
            list.queue.is_empty()
                && list.entries[0].callers.is_empty()
                && list.entries[0].callees.is_empty()
        );
    });
}
#[test]
fn shared_work_exhaustion_is_retained_and_anchored_in_the_callers_source() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        list.charge_transfer(MAX_WORK, 4096, at(source)).unwrap();
        let failure = list
            .request(
                function(a, "first"),
                &Environment::new(),
                &CellStore::new(),
                None,
                at(source),
                false,
                4096,
            )
            .err()
            .unwrap();
        assert_eq!(failure.code, "E_LIMIT");
        validate(&failure, source);
        assert!(list.work() > MAX_WORK && list.entries.is_empty());
        assert!(list.next(4096, at(source)).is_err());
    });
}
#[test]
fn depth_64_is_admitted_and_the_65th_context_is_rejected_atomically() {
    let input = SourceStore::default()
        .add("depth.rava", PROGRAM.as_bytes(), SourceLimit::default())
        .unwrap();
    let module = ast::parse(&input).unwrap();
    let checkers = (0..65)
        .map(|_| {
            let mut checker = Checker::new(&module).unwrap();
            checker.check_all().unwrap();
            checker
        })
        .collect::<Vec<_>>();
    let mut list = TaskWorklist::new(4096, at(&input)).unwrap();
    let mut previous = None;
    let mut keys = Vec::new();
    for checker in &checkers[..64] {
        let key = request(&mut list, function(checker, "first"), previous, at(&input));
        keys.push(key);
        previous = Some(key);
    }
    assert!(list.work() <= MAX_WORK);
    let call = caller_site(&mut list, keys[63], 0);
    let retained = list.metadata_bytes();
    let queue = list.queue.clone();
    let contexts = list.contexts.len();
    let failure = list
        .request(
            function(&checkers[64], "first"),
            &Environment::new(),
            &CellStore::new(),
            Some(call),
            call.role.span,
            false,
            4096,
        )
        .err()
        .unwrap();
    assert_eq!(failure.code, "E_LIMIT");
    validate(&failure, &input);
    let evidence = failure.explanation.as_ref().unwrap();
    assert!(
        evidence.facts.iter().any(|f| matches!(&f.value, FactValue::Budget { name, maximum: Some(64), observed: Some(65) } if name == "task capture call depth")),
        "unexpected call-path refusal: {evidence:?}"
    );
    assert_eq!(list.metadata_bytes(), retained);
    assert!(list.queue == queue && list.entries[0].callers.is_empty());
    assert_eq!(list.contexts.len(), contexts);
    assert_eq!(list.entries.len(), 64);
}

#[test]
fn bottom_publication_and_empty_scalar_returns_have_distinct_normal_exit() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let child = request(&mut list, function(a, "second"), Some(root), at(source));
        drain(&mut list, at(source));
        assert!(list.view(child).unwrap().result().is_none());
        list.publish(
            child,
            false,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        let bottom = list.view(child).unwrap().result().unwrap();
        assert!(!bottom.normal_exit && bottom.returned.empty() && bottom.cells.is_empty());
        assert!(drain(&mut list, at(source)) == [root]);
        let retained = list.metadata_bytes();
        list.publish(
            child,
            false,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        assert!(drain(&mut list, at(source)).is_empty());
        assert_eq!(list.metadata_bytes(), retained);
        list.publish(
            child,
            true,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        let scalar = list.view(child).unwrap().result().unwrap();
        assert!(scalar.normal_exit && scalar.returned.empty() && scalar.cells.is_empty());
        assert!(drain(&mut list, at(source)) == [root]);
        list.publish(
            child,
            false,
            &Value::default(),
            &CellStore::new(),
            4096,
            at(source),
        )
        .unwrap();
        assert!(list.view(child).unwrap().result().unwrap().normal_exit);
        assert!(drain(&mut list, at(source)).is_empty());
        let error = list
            .publish(child, false, &local(), &CellStore::new(), 4096, at(source))
            .err()
            .unwrap();
        validate(&error, source);
        assert!(list.view(child).unwrap().result().unwrap().returned.empty());
        assert_eq!(list.metadata_bytes(), retained);
    });
}

#[test]
fn distinct_direct_and_wrapper_roles_preserve_inputs_and_synthetic_root_isolation() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let call0 = caller_site(&mut list, root, 0);
        let call1 = caller_site(&mut list, root, 1);
        assert_eq!((call0.role.ordinal, call1.role.ordinal), (1, 2));
        let safe = Environment::from([(7, Value::default())]);
        let unsafe_value = Environment::from([(7, local())]);
        let wrapper = function(a, "second");
        let left = list
            .request(
                wrapper,
                &safe,
                &CellStore::new(),
                Some(call0),
                call0.role.span,
                false,
                4096,
            )
            .unwrap();
        let right = list
            .request(
                wrapper,
                &unsafe_value,
                &CellStore::new(),
                Some(call1),
                call1.role.span,
                false,
                4096,
            )
            .unwrap();
        assert!(left.function == right.function && left.invocation != right.invocation);
        let factory = function(a, "third");
        let left_child = request(&mut list, factory, Some(left), at(source));
        let right_child = request(&mut list, factory, Some(right), at(source));
        let synthetic = request(&mut list, factory, None, at(source));
        assert!(
            left_child.function == right_child.function
                && left_child.invocation != right_child.invocation
        );
        assert!(
            synthetic.invocation != left_child.invocation
                && synthetic.invocation != right_child.invocation
        );
        assert!(
            !list
                .view(left)
                .unwrap()
                .incoming()
                .values()
                .any(|value| value.local)
        );
        assert!(list.view(right).unwrap().incoming()[&7].local);
        for key in [left, right, left_child, right_child, synthetic] {
            let view = list.view(key).unwrap();
            assert!(view.key() == key && !view.repeated());
        }
        assert!(
            list.view(synthetic)
                .unwrap()
                .sites()
                .all(|(caller, _)| caller.is_none())
        );
    });
}

#[test]
fn aligned_alternative_roles_join_complete_inputs_and_preserve_original_provenance() {
    fixture(|a, b, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let left = request(&mut list, function(a, "second"), Some(root), at(source));
        let right = request(&mut list, function(b, "second"), Some(root), at(source));
        assert!(left.function != right.function && left.invocation == right.invocation);
        let first = caller_site(&mut list, left, 0);
        let second = caller_site(&mut list, right, 0);
        let target = function(a, "third");
        let shared = list
            .request(
                target,
                &Environment::from([(7, local())]),
                &CellStore::new(),
                Some(first),
                first.role.span,
                false,
                4096,
            )
            .unwrap();
        let contents = CellStore::from([(
            cell(source),
            CellState {
                contents: local(),
                multiple: true,
            },
        )]);
        let same = list
            .request(
                target,
                &Environment::from([(8, local())]),
                &contents,
                Some(second),
                second.role.span,
                false,
                4096,
            )
            .unwrap();
        assert!(shared == same);
        let view = list.view(shared).unwrap();
        assert!(view.incoming()[&7].local && view.incoming()[&8].local);
        assert!(view.incoming_cells() == &contents && !view.repeated());
        assert!(
            view.sites().collect::<Vec<_>>()
                == [
                    (Some(left), first.role.span),
                    (Some(right), second.role.span)
                ]
        );
        // The exact owner in a shared ancestor supplies recursive authority.
        let recursive = request(&mut list, function(b, "second"), Some(shared), at(source));
        assert!(recursive == right);
        assert!(list.view(left).unwrap().repeated() && list.view(right).unwrap().repeated());
        assert!(list.view(shared).unwrap().repeated());
    });
}

#[test]
fn late_recursive_growth_reschedules_off_cycle_helpers() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let cycle = request(&mut list, function(a, "second"), Some(root), at(source));
        let helper = request(&mut list, function(a, "third"), Some(cycle), at(source));
        drain(&mut list, at(source));
        let folded = request(&mut list, function(a, "first"), Some(cycle), at(source));
        assert!(folded == root);
        assert!(drain(&mut list, at(source)) == [root, cycle, helper]);
        for key in [root, cycle, helper] {
            assert!(list.view(key).unwrap().repeated());
        }
    });
}

// These graph fixtures borrow physically distinct checked rows and real Call
// expressions. Family dispatch/body transfer is qualified in its later unit.
fn graph_fixture(
    rows: usize,
    test: impl FnOnce(&[Checker<'_>], &[std::sync::Arc<SourceSnapshot>]),
) {
    let mut store = SourceStore::default();
    let sources = (0..rows)
        .map(|row| {
            store
                .add(
                    format!("family-{row}-λ.rava"),
                    format!("{}{}", "\n".repeat(row), PROGRAM).as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap()
        })
        .collect::<Vec<_>>();
    let modules = sources
        .iter()
        .map(|source| ast::parse(source).unwrap())
        .collect::<Vec<_>>();
    let checkers = modules
        .iter()
        .map(|module| {
            let mut checker = Checker::new(module).unwrap();
            checker.check_all().unwrap();
            checker
        })
        .collect::<Vec<_>>();
    test(&checkers, &sources);
}
fn graph_evidence(label: &str, rows: usize, list: &TaskWorklist<'_, '_>) {
    eprintln!(
        "{label} rows={rows} contexts={} entries={} edges={} work={} retained={} peak={}",
        list.contexts.len(),
        list.entries.len(),
        list.entries
            .iter()
            .map(|entry| entry.callers.len())
            .sum::<usize>(),
        list.work(),
        list.metadata_bytes(),
        list.peak_metadata_bytes()
    );
}
#[test]
fn six_aligned_family_levels_keep_linear_context_and_entry_counts() {
    for rows in [2, 3] {
        graph_fixture(1 + 6 * rows, |checkers, sources| {
            let mut list = TaskWorklist::new(4096, at(&sources[0])).unwrap();
            let root = request(
                &mut list,
                function(&checkers[0], "first"),
                None,
                at(&sources[0]),
            );
            let mut parents = vec![root];
            for level in 0..6 {
                let mut children = Vec::new();
                for &parent in &parents {
                    let call = caller_site(&mut list, parent, 0);
                    for row in 0..rows {
                        let target = function(&checkers[1 + level * rows + row], "first");
                        let result = list.request(
                            target,
                            &Environment::new(),
                            &CellStore::new(),
                            Some(call),
                            call.role.span,
                            false,
                            4096,
                        );
                        if let Err(error) = &result {
                            graph_evidence("aligned-chain refusal", rows, &list);
                            error.explanation.as_ref().unwrap().validate().unwrap();
                            assert!(
                                sources
                                    .iter()
                                    .any(|source| source.slice(call.role.span).is_ok())
                            );
                            eprintln!("refusal={:?}", error.explanation);
                        }
                        let key = result.unwrap();
                        if !children.contains(&key) {
                            children.push(key);
                        }
                    }
                }
                parents = children;
            }
            graph_evidence("aligned-chain", rows, &list);
            assert_eq!(list.contexts.len(), 7);
            assert_eq!(list.entries.len(), 1 + 6 * rows);
            assert_eq!(
                list.entries
                    .iter()
                    .map(|entry| entry.callers.len())
                    .sum::<usize>(),
                rows + 5 * rows * rows
            );
            assert!(list.entries.iter().all(|entry| !entry.repeated));
            assert_eq!(list.metadata_bytes(), measured_backing(&list));
        });
    }
}
#[test]
fn diamond_roles_preserve_two_leaf_invocations_without_row_products() {
    for rows in [2, 3] {
        graph_fixture(1 + 2 * rows, |checkers, sources| {
            let mut list = TaskWorklist::new(4096, at(&sources[0])).unwrap();
            let root = request(
                &mut list,
                function(&checkers[0], "first"),
                None,
                at(&sources[0]),
            );
            for role in [0, 1] {
                let call = caller_site(&mut list, root, role);
                for row in 0..rows {
                    let parent = list
                        .request(
                            function(&checkers[1 + row], "second"),
                            &Environment::new(),
                            &CellStore::new(),
                            Some(call),
                            call.role.span,
                            false,
                            4096,
                        )
                        .unwrap();
                    let leaf_call = caller_site(&mut list, parent, 0);
                    for leaf in 0..rows {
                        list.request(
                            function(&checkers[1 + rows + leaf], "third"),
                            &Environment::new(),
                            &CellStore::new(),
                            Some(leaf_call),
                            leaf_call.role.span,
                            false,
                            4096,
                        )
                        .unwrap();
                    }
                }
            }
            graph_evidence("aligned-diamond", rows, &list);
            assert_eq!(list.contexts.len(), 5);
            assert_eq!(list.entries.len(), 1 + 4 * rows);
            assert!(list.entries.iter().all(|entry| !entry.repeated));
            assert_eq!(list.metadata_bytes(), measured_backing(&list));
        });
    }
}

fn measured_tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let alignment = std::mem::align_of::<K>()
        .max(std::mem::align_of::<V>())
        .max(std::mem::align_of::<usize>());
    (1 + (count - 1) / 5)
        * (13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment)
}

fn measured_value(value: &Value<'_, '_>) -> usize {
    measured_tree::<FormalKey, ()>(value.formals.membership.len())
        + value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
        + measured_tree::<CellSite, ()>(value.cells.len())
        + value
            .cells
            .iter()
            .map(|site| site.calls.capacity() * size_of::<Site>())
            .sum::<usize>()
        + measured_tree::<String, Value<'_, '_>>(value.fields.len())
        + value
            .fields
            .iter()
            .map(|(name, child)| name.capacity() + measured_value(child))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(measured_value).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                measured_environment(&closure.captures) + measured_generics(&closure.generic_facts)
            })
            .sum::<usize>()
}
fn measured_environment(value: &Environment<'_, '_>) -> usize {
    measured_tree::<usize, Value<'_, '_>>(value.len())
        + value.values().map(measured_value).sum::<usize>()
}
fn measured_generics(value: &GenericFacts<'_, '_>) -> usize {
    value.capacity() * size_of::<Value<'_, '_>>() + value.iter().map(measured_value).sum::<usize>()
}
fn measured_cells(value: &CellStore<'_, '_>) -> usize {
    measured_tree::<CellSite, CellState<'_, '_>>(value.len())
        + value
            .iter()
            .map(|(site, state)| {
                site.calls.capacity() * size_of::<Site>() + measured_value(&state.contents)
            })
            .sum::<usize>()
}
fn measured_backing(list: &TaskWorklist<'_, '_>) -> usize {
    // Independent inline/capacity inventory includes admitted inputs and
    // published descendants. Their receipt headers are inline in Entry.
    let mut bytes = size_of::<TaskWorklist<'_, '_>>()
        + list.entries.capacity() * size_of::<Entry<'_, '_>>()
        + list.role_indexes.capacity() * size_of::<Option<roles::RoleIndex<'_>>>()
        + list.contexts.capacity() * size_of::<ContextKey>()
        + list.queue.capacity() * size_of::<usize>()
        + measured_tree::<TransferKey, usize>(list.index.len())
        + measured_tree::<FunctionKey, usize>(list.owners.len())
        + measured_tree::<ContextKey, InvocationId>(list.context_index.len());
    for cache in list.role_indexes.iter().flatten() {
        bytes += cache.calls.capacity() * size_of::<roles::BorrowedCall<'_>>()
            + measured_tree::<usize, usize>(cache.index.len());
    }
    for entry in &list.entries {
        bytes += measured_environment(entry.incoming.value())
            + measured_generics(entry.incoming_generics.value())
            + measured_cells(entry.incoming_cells.value())
            + entry.result.as_ref().map_or(0, |result| {
                measured_value(result.returned.value()) + measured_cells(result.cells.value())
            })
            + (entry.callers.capacity() + entry.callees.capacity()) * size_of::<TransferKey>()
            + entry.sites.capacity() * size_of::<CallerSite>();
    }
    bytes
}

#[test]
fn a_recursive_backedge_checks_long_paths_through_sibling_contexts() {
    graph_fixture(65, |checkers, sources| {
        let mut list = TaskWorklist::new(4096, at(&sources[0])).unwrap();
        let root = request(
            &mut list,
            function(&checkers[0], "first"),
            None,
            at(&sources[0]),
        );
        let mut parent = root;
        for checker in &checkers[1..64] {
            parent = request(
                &mut list,
                function(checker, "first"),
                Some(parent),
                at(&sources[0]),
            );
        }
        let sibling_call = caller_site(&mut list, root, 1);
        let sibling = list
            .request(
                function(&checkers[64], "first"),
                &Environment::new(),
                &CellStore::new(),
                Some(sibling_call),
                sibling_call.role.span,
                false,
                4096,
            )
            .unwrap();
        let backedge = caller_site(&mut list, sibling, 0);
        let before = list.metadata_bytes();
        let contexts = list.contexts.len();
        let queue = list.queue.clone();
        let error = list
            .request(
                function(&checkers[0], "first"),
                &Environment::new(),
                &CellStore::new(),
                Some(backedge),
                backedge.role.span,
                false,
                4096,
            )
            .err()
            .unwrap();
        graph_evidence("late sibling depth refusal", 1, &list);
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(&fact.value,
            FactValue::Budget { name, maximum: Some(64), observed: Some(65) } if name == "task capture call depth")));
        assert!(sources[64].slice(backedge.role.span).is_ok());
        assert_eq!(list.metadata_bytes(), before);
        assert_eq!(list.contexts.len(), contexts);
        assert!(list.queue == queue && list.entries.iter().all(|entry| !entry.repeated));
        assert!(
            list.view(root)
                .unwrap()
                .sites()
                .all(|(caller, _)| caller.is_none())
        );
    });
}

#[test]
fn static_roles_include_unreached_alternatives_and_reject_a_foreign_expression() {
    let source = SourceStore::default().add("roles-λ.rava", b"def main() ret Int =\n  return when false then call second() otherwise call third()\ndef second() ret Int =\n  return 2\ndef third() ret Int =\n  return 3\n", SourceLimit::default()).unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let main = function(&checker, "main");
    let Statement::Return(expression) = &main.body().body[0] else {
        panic!("return");
    };
    let Kind::Conditional(_, yes, no) = &expression.kind else {
        panic!("conditional");
    };
    let mut list = TaskWorklist::new(4096, main.body().span).unwrap();
    let root = request(&mut list, main, None, main.body().span);
    let no_first = list.call_site(root, no, 4096).unwrap();
    let yes_later = list.call_site(root, yes, 4096).unwrap();
    assert_eq!((yes_later.role.ordinal, no_first.role.ordinal), (1, 2));
    let retained = list.metadata_bytes();
    let Statement::Return(foreign) = &function(&checker, "second").body().body[0] else {
        panic!("return");
    };
    let error = list.call_site(root, foreign, 4096).err().unwrap();
    validate(&error, &source);
    assert_eq!(list.metadata_bytes(), retained);
    assert_eq!(list.contexts.len(), 1);
}

#[test]
fn maximum_authored_mixed_statement_and_expression_nesting_keeps_static_roles() {
    // The compiler runs on the main thread of rava, rava-lsp and the tests' child processes
    // (8 MiB on macOS and Linux). A test harness thread has 2 MiB, less than an unoptimized build
    // needs at the deepest nesting a program may write, so the check runs on a thread of its own.
    std::thread::Builder::new()
        .stack_size(4 << 20)
        .spawn(maximum_nesting)
        .unwrap()
        .join()
        .unwrap();
}

fn maximum_nesting() {
    let mut text = String::from("def main() ret Int =\n");
    for level in 0..63 {
        text.push_str(&format!(
            "{}for each item{level} in [1]\n",
            " ".repeat(2 + 2 * level)
        ));
    }
    text.push_str(&format!(
        "{}let ignored be call second(){}\n  return 1\ndef second() ret Int =\n  return 2\n",
        " ".repeat(128),
        " plus 1".repeat(126)
    ));
    let source = SourceStore::default()
        .add(
            "mixed-nesting.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let main = function(&checker, "main");
    let mut body = main.body().body.as_slice();
    for _ in 0..63 {
        let Statement::ForEach { body: nested, .. } = &body[0] else {
            panic!("loop");
        };
        body = nested;
    }
    let Statement::Let(_, expression) = &body[0] else {
        panic!("let");
    };
    let mut expression = expression;
    for _ in 0..126 {
        let Kind::Binary(_, left, _) = &expression.kind else {
            panic!("binary");
        };
        expression = left;
    }
    assert!(matches!(expression.kind, Kind::Call { .. }));
    let mut list = TaskWorklist::new(4096, main.body().span).unwrap();
    let root = request(&mut list, main, None, main.body().span);
    let role = list.call_site(root, expression, 4096).unwrap();
    assert_eq!(role.role.ordinal, 1);
    graph_evidence("authored mixed nesting", 1, &list);
}

#[test]
fn malformed_later_checked_structure_refuses_after_finding_an_earlier_call() {
    let source = SourceStore::default()
        .add(
            "malformed-checked.rava",
            PROGRAM.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let ordinal = checker.names["first"];
    let body = &mut checker.functions[ordinal].as_mut().unwrap().body;
    let Statement::Return(mut malformed) = body.pop().unwrap() else {
        panic!("return");
    };
    for _ in 0..511 {
        malformed = Expr {
            ty: malformed.ty.clone(),
            span: malformed.span,
            exits: malformed.exits.clone(),
            kind: Kind::Coerce(Box::new(malformed)),
        };
    }
    body.push(Statement::Return(malformed));
    let target = function(&checker, "first");
    let mut list = TaskWorklist::new(4096, target.body().span).unwrap();
    let root = request(&mut list, target, None, target.body().span);
    let before = list.metadata_bytes();
    let error = list
        .call_site(root, call_expression(target, 0), 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &source);
    assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(&fact.value,
        FactValue::Budget { name, maximum: Some(512), observed: Some(513) } if name == "task capture checked body levels")));
    assert_eq!(list.metadata_bytes(), before);
    assert_eq!(list.contexts.len(), 1);
}

#[test]
fn static_role_workspace_has_an_exact_and_one_byte_short_live_baseline() {
    fixture(|a, _, source| {
        let target = function(a, "first");
        let mut probe = TaskWorklist::new(4096, at(source)).unwrap();
        let key = request(&mut probe, target, None, at(source));
        let role = caller_site(&mut probe, key, 0);
        let extra = probe.peak_metadata_bytes() - 4096;
        let mut exact = TaskWorklist::new(MAXIMUM - extra, at(source)).unwrap();
        let key = request(&mut exact, target, None, at(source));
        exact
            .call_site(key, call_expression(target, 0), 4096)
            .unwrap();
        assert_eq!(exact.peak_metadata_bytes(), MAXIMUM);
        let mut short = TaskWorklist::new(MAXIMUM - extra + 1, at(source)).unwrap();
        let key = request(&mut short, target, None, at(source));
        let before = short.metadata_bytes();
        let error = short
            .call_site(key, call_expression(target, 0), 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, source);
        assert!(
            error
                .labels
                .iter()
                .any(|label| label.span == role.role.span)
        );
        assert_eq!(short.metadata_bytes(), before);
        assert_eq!(short.contexts.len(), 1);
    });
}

#[test]
fn repeated_static_lookup_qualifies_an_ordinary_many_call_body() {
    let text = format!(
        "def main() ret Int =\n{}  return 1\ndef second() ret Int =\n  return 2\n",
        (0..200)
            .map(|index| format!("  let ignored{index} be call second()\n"))
            .collect::<String>()
    );
    let source = SourceStore::default()
        .add("many-calls.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    super::super::check_all(&checker).unwrap();
    let main = function(&checker, "main");
    let mut list = TaskWorklist::new(4096, main.body().span).unwrap();
    let root = request(&mut list, main, None, main.body().span);
    let mut lookups = 0;
    for index in 0..200 {
        let expression = call_expression(main, index);
        let result = list.call_site(root, expression, 4096);
        if let Err(error) = result {
            validate(&error, &source);
            graph_evidence("many-call lookup refusal", 1, &list);
            eprintln!(
                "completed_role_lookups={lookups} refusal={:?}",
                error.explanation
            );
            break;
        }
        lookups += 1;
    }
    graph_evidence("many-call lookup", 1, &list);
    eprintln!(
        "static_role_indexes={}",
        list.role_indexes.iter().flatten().count()
    );
    assert_eq!(list.role_indexes.iter().flatten().count(), 1);
    assert_eq!(
        lookups, 200,
        "ordinary accepted calls need a reviewed factoring refinement if repeated role scans exhaust shared work"
    );
}

#[test]
fn static_roles_share_one_exact_body_index_across_contexts_and_keep_row_authority() {
    fixture(|a, b, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let first = caller_site(&mut list, root, 0);
        let second = caller_site(&mut list, root, 1);
        let wrapper = function(a, "second");
        let left = list
            .request(
                wrapper,
                &Environment::new(),
                &CellStore::new(),
                Some(first),
                first.role.span,
                false,
                4096,
            )
            .unwrap();
        let right = list
            .request(
                wrapper,
                &Environment::new(),
                &CellStore::new(),
                Some(second),
                second.role.span,
                false,
                4096,
            )
            .unwrap();
        assert!(left.invocation != right.invocation);
        let foreign = call_expression(function(b, "second"), 0);
        let before = list.metadata_bytes();
        let error = list.call_site(left, foreign, 4096).err().unwrap();
        validate(&error, source);
        assert_eq!(list.metadata_bytes(), before);
        let owner = list.entries[list.index[&left]].owner;
        assert!(list.role_indexes[owner].is_none());
        let left_call = caller_site(&mut list, left, 0);
        let retained = list.metadata_bytes();
        let before_work = list.work();
        let right_call = caller_site(&mut list, right, 0);
        assert_eq!(list.metadata_bytes(), retained);
        assert!(list.work() > before_work);
        assert_eq!(left_call.role.ordinal, right_call.role.ordinal);
        assert_eq!(left_call.role.span, right_call.role.span);
        let cache = list.role_indexes[owner].as_ref().unwrap();
        assert!(std::ptr::eq(
            cache.calls[0].expression,
            call_expression(wrapper, 0)
        ));
        let alternative = request(&mut list, function(b, "second"), Some(root), at(source));
        caller_site(&mut list, alternative, 0);
        assert_eq!(list.role_indexes.iter().flatten().count(), 3);
        assert_eq!(list.metadata_bytes(), measured_backing(&list));
    });
}

#[test]
fn static_role_build_and_cached_query_work_refusals_preserve_existing_owners() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let function = function(a, "first");
        let root = request(&mut list, function, None, at(source));
        let owner = list.entries[list.index[&root]].owner;
        let retained = list.metadata_bytes();
        let queued = list.queue.clone();
        let mut probe = TaskWorklist::new(4096, at(source)).unwrap();
        let probe_root = request(&mut probe, function, None, at(source));
        let before = probe.work();
        caller_site(&mut probe, probe_root, 0);
        let cost = probe.work() - before;
        let mut exact = TaskWorklist::new(4096, at(source)).unwrap();
        let exact_root = request(&mut exact, function, None, at(source));
        exact.work = MAX_WORK - cost;
        exact
            .call_site(exact_root, call_expression(function, 0), 4096)
            .unwrap();
        assert_eq!(exact.work(), MAX_WORK);
        list.work = MAX_WORK - cost + 1;
        let error = list
            .call_site(root, call_expression(function, 0), 4096)
            .err()
            .unwrap();
        validate(&error, source);
        assert!(list.work() > MAX_WORK);
        assert_eq!(list.metadata_bytes(), retained);
        assert!(list.role_indexes[owner].is_none() && list.queue == queued);
        assert_eq!((list.entries.len(), list.contexts.len()), (1, 1));
        // A fresh operation qualifies the cached-query boundary separately.
        let mut cached = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut cached, function, None, at(source));
        caller_site(&mut cached, root, 0);
        let retained = cached.metadata_bytes();
        let queued = cached.queue.clone();
        let owner = cached.entries[cached.index[&root]].owner;
        let pointer =
            std::ptr::from_ref(cached.role_indexes[owner].as_ref().unwrap().calls[0].expression);
        cached.work = MAX_WORK - 1;
        let error = cached
            .call_site(root, call_expression(function, 1), 4096)
            .err()
            .unwrap();
        validate(&error, source);
        assert!(cached.work() > MAX_WORK);
        assert_eq!(cached.metadata_bytes(), retained);
        assert!(cached.queue == queued);
        assert_eq!(
            std::ptr::from_ref(cached.role_indexes[owner].as_ref().unwrap().calls[0].expression),
            pointer
        );
        assert_eq!(cached.metadata_bytes(), measured_backing(&cached));
    });
}

#[test]
fn cached_role_queries_keep_exact_metadata_boundaries_and_the_original_index() {
    fixture(|a, _, source| {
        let target = function(a, "first");
        let mut probe = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut probe, target, None, at(source));
        caller_site(&mut probe, root, 0);
        probe.peak = probe.baseline + probe.retained;
        caller_site(&mut probe, root, 1);
        let extra = probe.peak_metadata_bytes() - probe.baseline;
        for short in [false, true] {
            let mut list = TaskWorklist::new(4096, at(source)).unwrap();
            let root = request(&mut list, target, None, at(source));
            caller_site(&mut list, root, 0);
            let retained = list.metadata_bytes();
            let queued = list.queue.clone();
            list.baseline = MAXIMUM - extra + usize::from(short);
            list.peak = list.baseline + retained;
            let result = list.call_site(root, call_expression(target, 1), 4096);
            if short {
                let error = result.err().unwrap();
                validate(&error, source);
                assert!(error.explanation.as_ref().unwrap().facts.iter().any(
                    |fact| matches!(&fact.value,
                    FactValue::Budget { name, maximum: Some(maximum), observed: Some(observed) }
                        if name == "task summary metadata bytes"
                            && *maximum == MAXIMUM as u64
                            && *observed == MAXIMUM as u64 + 1)
                ));
            } else {
                assert_eq!(result.unwrap().role.ordinal, 2);
                assert_eq!(list.peak_metadata_bytes(), MAXIMUM);
            }
            assert_eq!(list.metadata_bytes(), retained);
            assert!(list.queue == queued);
            assert_eq!(list.role_indexes.iter().flatten().count(), 1);
            assert_eq!(list.metadata_bytes(), measured_backing(&list));
        }
    });
}

#[test]
fn prospective_acyclic_depth_matches_exact_paths_without_changing_the_graph() {
    graph_fixture(4, |checkers, sources| {
        let mut list = TaskWorklist::new(4096, at(&sources[0])).unwrap();
        let root = request(
            &mut list,
            function(&checkers[0], "first"),
            None,
            at(&sources[0]),
        );
        let left = request(
            &mut list,
            function(&checkers[1], "first"),
            Some(root),
            at(&sources[0]),
        );
        let right = request(
            &mut list,
            function(&checkers[2], "first"),
            Some(root),
            at(&sources[0]),
        );
        let leaf = request(
            &mut list,
            function(&checkers[3], "first"),
            Some(left),
            at(&sources[0]),
        );
        let target = list.index[&leaf];
        let owner = list.entries[target].owner;
        let caller = list.index[&right];
        let role = caller_site(&mut list, right, 0);
        let retained = list.metadata_bytes();
        let queue = list.queue.clone();
        list.transact(4096, role.role.span, |this, tx| {
            assert!(depth::try_acyclic(this, Some(target), owner, caller, tx)?);
            assert!(!this.validate_edge_paths(Some(target), owner, caller, tx)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(list.metadata_bytes(), retained);
        assert!(list.queue == queue && list.entries[target].callers == [left]);
        request(
            &mut list,
            function(&checkers[3], "first"),
            Some(right),
            role.role.span,
        );
        assert_eq!(list.entries[target].callers.len(), 2);
        assert!(list.entries.iter().all(|entry| !entry.repeated));
        assert_eq!(list.metadata_bytes(), measured_backing(&list));
    });
}

#[test]
fn acyclic_gate_requires_unique_body_owners_and_complete_cycle_detection() {
    fixture(|a, _, source| {
        let mut list = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut list, function(a, "first"), None, at(source));
        let child = request(&mut list, function(a, "second"), Some(root), at(source));
        let root_index = list.index[&root];
        let child_index = list.index[&child];
        let root_owner = list.entries[root_index].owner;
        let child_call = caller_site(&mut list, child, 0);
        list.transact(4096, child_call.role.span, |this, tx| {
            // Root→child plus proposed child→root is cyclic although each body
            // currently has one entry. The gate must finish its proof and defer.
            assert!(!depth::try_acyclic(
                this,
                Some(root_index),
                root_owner,
                child_index,
                tx
            )?);
            assert!(this.validate_edge_paths(Some(root_index), root_owner, child_index, tx)?);
            Ok(())
        })
        .unwrap();
        let separate = caller_site(&mut list, root, 1);
        let other = list
            .request(
                function(a, "second"),
                &Environment::new(),
                &CellStore::new(),
                Some(separate),
                separate.role.span,
                false,
                4096,
            )
            .unwrap();
        assert!(other.invocation != child.invocation);
        let target = list.index[&other];
        let owner = list.entries[target].owner;
        let retained = list.metadata_bytes();
        list.transact(4096, separate.role.span, |this, tx| {
            assert!(!depth::try_acyclic(
                this,
                Some(target),
                owner,
                root_index,
                tx
            )?);
            Ok(())
        })
        .unwrap();
        assert_eq!(list.metadata_bytes(), retained);
        assert!(list.entries.iter().all(|entry| !entry.repeated));
    });
}

#[test]
fn acyclic_gate_detects_a_cycle_outside_the_proposed_target_before_depth_acceptance() {
    graph_fixture(4, |checkers, sources| {
        let mut list = TaskWorklist::new(4096, at(&sources[0])).unwrap();
        let root = request(
            &mut list,
            function(&checkers[0], "first"),
            None,
            at(&sources[0]),
        );
        let child = request(
            &mut list,
            function(&checkers[1], "first"),
            Some(root),
            at(&sources[0]),
        );
        let recursive = request(
            &mut list,
            function(&checkers[0], "first"),
            Some(child),
            at(&sources[0]),
        );
        assert!(recursive == root);
        let isolated = request(
            &mut list,
            function(&checkers[2], "first"),
            None,
            at(&sources[2]),
        );
        assert_eq!(list.entries.len(), list.owners.len());
        let caller = list.index[&isolated];
        let role = caller_site(&mut list, isolated, 1);
        let retained = list.metadata_bytes();
        list.transact(4096, role.role.span, |this, tx| {
            assert!(!depth::try_acyclic(
                this,
                None,
                this.owners.len(),
                caller,
                tx
            )?);
            assert!(!this.validate_edge_paths(None, this.owners.len(), caller, tx)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(list.metadata_bytes(), retained);
        let target = function(&checkers[3], "first");
        let joined = list
            .request(
                target,
                &Environment::new(),
                &CellStore::new(),
                Some(role),
                role.role.span,
                false,
                4096,
            )
            .unwrap();
        assert!(!list.view(joined).unwrap().repeated());
    });
}

#[test]
fn prospective_acyclic_gate_work_and_metadata_refusals_preserve_the_old_graph() {
    fixture(|a, _, source| {
        let target_function = function(a, "second");
        let mut probe = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut probe, function(a, "first"), None, at(source));
        let role = caller_site(&mut probe, root, 0);
        probe.peak = probe.baseline + probe.retained;
        probe
            .request(
                target_function,
                &Environment::new(),
                &CellStore::new(),
                Some(role),
                role.role.span,
                false,
                4096,
            )
            .unwrap();
        let extra = probe.peak_metadata_bytes() - probe.baseline;
        for short in [false, true] {
            let mut list = TaskWorklist::new(4096, at(source)).unwrap();
            let root = request(&mut list, function(a, "first"), None, at(source));
            let role = caller_site(&mut list, root, 0);
            let retained = list.metadata_bytes();
            let queue = list.queue.clone();
            list.baseline = MAXIMUM - extra + usize::from(short);
            list.peak = list.baseline + retained;
            let result = list.request(
                target_function,
                &Environment::new(),
                &CellStore::new(),
                Some(role),
                role.role.span,
                false,
                4096,
            );
            if short {
                let error = result.err().unwrap();
                validate(&error, source);
                assert_eq!(list.metadata_bytes(), retained);
                assert!(list.queue == queue && list.entries.len() == 1 && list.contexts.len() == 1);
            } else {
                assert!(result.is_ok());
                assert_eq!(list.peak_metadata_bytes(), MAXIMUM);
                assert_eq!(list.entries.len(), 2);
            }
            assert_eq!(list.metadata_bytes(), measured_backing(&list));
        }
        let mut refused = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut refused, function(a, "first"), None, at(source));
        let role = caller_site(&mut refused, root, 0);
        let retained = refused.metadata_bytes();
        let queue = refused.queue.clone();
        // Directly qualify a partial prospective gate so earlier request
        // lookups cannot substitute for this specific work refusal.
        refused.work = MAX_WORK - 8;
        let caller = refused.index[&root];
        let error = refused
            .transact(4096, role.role.span, |this, tx| {
                depth::try_acyclic(this, None, this.owners.len(), caller, tx)
            })
            .err()
            .unwrap();
        validate(&error, source);
        assert!(refused.work() > MAX_WORK);
        assert_eq!(refused.metadata_bytes(), retained);
        assert!(
            refused.queue == queue && refused.entries.len() == 1 && refused.contexts.len() == 1
        );
        assert!(refused.entries[0].callers.is_empty() && refused.entries[0].callees.is_empty());
    });
}

#[test]
fn acyclic_graph_scratch_has_an_exact_and_one_byte_short_complete_baseline() {
    fixture(|a, _, source| {
        let mut probe = TaskWorklist::new(4096, at(source)).unwrap();
        let root = request(&mut probe, function(a, "first"), None, at(source));
        let role = caller_site(&mut probe, root, 0);
        let caller = probe.index[&root];
        probe.peak = probe.baseline + probe.retained;
        probe
            .transact(4096, role.role.span, |this, tx| {
                assert!(depth::try_acyclic(
                    this,
                    None,
                    this.owners.len(),
                    caller,
                    tx
                )?);
                Ok(())
            })
            .unwrap();
        let extra = probe.peak_metadata_bytes() - probe.baseline;
        for short in [false, true] {
            let mut list = TaskWorklist::new(4096, at(source)).unwrap();
            let root = request(&mut list, function(a, "first"), None, at(source));
            let role = caller_site(&mut list, root, 0);
            let caller = list.index[&root];
            let retained = list.metadata_bytes();
            let queue = list.queue.clone();
            list.baseline = MAXIMUM - extra + usize::from(short);
            list.peak = list.baseline + retained;
            let result = list.transact(4096, role.role.span, |this, tx| {
                depth::try_acyclic(this, None, this.owners.len(), caller, tx)
            });
            if short {
                let error = result.err().unwrap();
                validate(&error, source);
                assert!(error.explanation.as_ref().unwrap().facts.iter().any(
                    |fact| matches!(&fact.value,
                    FactValue::Budget { name, maximum: Some(maximum), observed: Some(observed) }
                        if name == "task summary metadata bytes"
                            && *maximum == MAXIMUM as u64
                            && *observed == MAXIMUM as u64 + 1)
                ));
            } else {
                assert!(result.unwrap());
                assert_eq!(list.peak_metadata_bytes(), MAXIMUM);
            }
            assert_eq!(list.metadata_bytes(), retained);
            assert!(list.queue == queue && list.entries[0].callees.is_empty());
            assert_eq!(list.metadata_bytes(), measured_backing(&list));
        }
    });
}
