use super::super::tests::{checked, input, local_roots, parity, transfer};
use super::*;

const SIMPLE: &str = "# ação😸\r\ndef main() ret Int =\r\n  let value be 42\r\n  return value\r\n";

const RUN: &str = "def main() ret Int =\n  let first be 42\n  let second be \"ação😸\"\n  let third be true\n  return first\n";

const BOUNDARIES: &str = "def main() ret Int =\n  let first be 42\n  let ordinary be first\n  let second be 43\n  return second\n";

#[test]
fn literal_run_reuses_immutable_eligibility_and_qualifies_each_environment() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let at = Node::Statement(&body[0]).span();
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    let before = pass.worklist.work();
    assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 3);
    let run_work = pass.worklist.work() - before;
    let before = pass.worklist.work();
    for statement in &body[..3] {
        assert!(pass.literal_binding(environment, statement, 1).unwrap());
        pass.charge(1, Node::Statement(statement).span()).unwrap();
    }
    assert!(!pass.literal_binding(environment, &body[3], 1).unwrap());
    let separate_work = pass.worklist.work() - before;
    let uncached_run_work = separate_work - 8;
    let repeated_depth_work = 2 * (3 - 1);
    assert!(run_work >= uncached_run_work - repeated_depth_work);
    assert_eq!(pass.literal_runs.len(), 1);
    assert!(std::ptr::eq(pass.literal_runs[0].body, body.as_slice()));
    assert_eq!(pass.literal_runs[0].start, 0);
    assert_eq!(pass.literal_runs[0].end, 3);
    let before = pass.worklist.work();
    assert_eq!(pass.literal_run(body, 0, at).unwrap().end, Some(3));
    let lookup_work = pass.worklist.work() - before;
    for _ in 0..3 {
        let before = pass.worklist.work();
        assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 3);
        assert_eq!(
            pass.worklist.work() - before,
            uncached_run_work - 3 * 3 - repeated_depth_work + lookup_work
        );
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
    }

    let Statement::Let(second, _) = &body[1] else {
        unreachable!()
    };
    let local = Value {
        local: true,
        ..Value::default()
    };
    let external = pass.external() + size_of::<Value<'_, '_>>();
    let assigned = pass
        .arena
        .insert_value(&local, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    pass.bind(environment, second.id, assigned, at).unwrap();
    let retained = pass.arena.metadata_bytes();
    // A fresh run requalifies the now populated owner and inspects each binding.
    assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 1);
    assert_eq!(pass.literal_bindings(environment, body, 2, 1).unwrap(), 3);
    assert!(pass.arena.environment(environment, at).unwrap()[&second.id].local);
    assert_eq!(pass.arena.metadata_bytes(), retained);
}

#[test]
fn literal_run_keeps_each_original_visit_in_the_shared_work_limit() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let at = Node::Statement(&body[0]).span();
    let final_span = Node::Statement(&body[3]).span();
    let mut baseline = transfer(&roots, at);
    let environment = baseline.empty_environment(at).unwrap();
    assert_eq!(
        baseline.literal_bindings(environment, body, 0, 1).unwrap(),
        3
    );
    let before = baseline.worklist.work();
    assert_eq!(
        baseline.literal_bindings(environment, body, 0, 1).unwrap(),
        3
    );
    let work = baseline.worklist.work() - before;
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 3);
        let retained = pass.arena.metadata_bytes();
        pass.charge(
            MAX_WORK - pass.worklist.work() - work + usize::from(short),
            at,
        )
        .unwrap();
        let result = pass.literal_bindings(environment, body, 0, 1);
        assert_eq!(result.is_err(), short);
        assert_eq!(pass.worklist.work(), MAX_WORK + usize::from(short));
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, final_span);
            assert!(source.slice(final_span).is_ok());
        }
    }
}

#[test]
fn literal_range_keys_include_the_whole_slice_identity_and_start() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let separate = body.clone();
    let at = Node::Statement(&body[0]).span();
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    for (slice, start, end) in [
        (body.as_slice(), 0, 3),
        (separate.as_slice(), 0, 3),
        (&body[..2], 0, 2),
        (body.as_slice(), 1, 3),
    ] {
        assert_eq!(
            pass.literal_bindings(environment, slice, start, 1).unwrap(),
            end
        );
    }
    assert_eq!(pass.literal_runs.len(), 4);
    assert!(
        pass.literal_runs
            .windows(2)
            .all(|runs| runs[0].key() < runs[1].key())
    );
    let full = pass
        .literal_runs
        .iter()
        .find(|run| std::ptr::eq(run.body, body.as_slice()) && run.start == 0)
        .unwrap();
    let prefix = pass
        .literal_runs
        .iter()
        .find(|run| std::ptr::eq(run.body, &body[..2]))
        .unwrap();
    let copied = pass
        .literal_runs
        .iter()
        .find(|run| std::ptr::eq(run.body, separate.as_slice()))
        .unwrap();
    assert_eq!(full.body.as_ptr(), prefix.body.as_ptr());
    assert_ne!(full.body.len(), prefix.body.len());
    assert_ne!(full.body.as_ptr(), copied.body.as_ptr());
    assert_eq!(
        Node::Statement(&full.body[0]).span(),
        Node::Statement(&copied.body[0]).span()
    );
    for (slice, start, end) in [
        (body.as_slice(), 0, 3),
        (separate.as_slice(), 0, 3),
        (&body[..2], 0, 2),
        (body.as_slice(), 1, 3),
    ] {
        assert_eq!(pass.literal_run(slice, start, at).unwrap().end, Some(end));
    }
    let bytes = pass.dynamic;
    assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 3);
    assert_eq!(pass.literal_runs.len(), 4);
    assert_eq!(pass.dynamic, bytes);
}

#[test]
fn positive_range_end_resumes_classification_after_an_owned_binding_stop() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let Statement::Let(second, _) = &body[1] else {
        unreachable!()
    };
    let at = Node::Statement(&body[0]).span();
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    let local = Value {
        local: true,
        ..Value::default()
    };
    let external = pass.external() + size_of::<Value<'_, '_>>();
    let assigned = pass
        .arena
        .insert_value(&local, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    pass.bind(environment, second.id, assigned, at).unwrap();
    assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 1);
    assert_eq!(pass.literal_runs.len(), 1);
    assert_eq!(pass.literal_runs[0].end, 1);
    let retained = pass.arena.metadata_bytes();
    assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 1);
    assert_eq!(pass.arena.metadata_bytes(), retained);
    assert!(pass.arena.environment(environment, at).unwrap()[&second.id].local);

    let empty = pass.unit(at).unwrap();
    pass.bind(environment, second.id, empty, at).unwrap();
    let retained = pass.arena.metadata_bytes();
    assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 3);
    assert_eq!(pass.literal_runs[0].end, 1);
    let environment = pass.arena.environment(environment, at).unwrap();
    assert_eq!(environment.len(), 1);
    assert!(environment[&second.id].empty());
    assert_eq!(pass.arena.metadata_bytes(), retained);
}

#[test]
fn warm_range_depth_guards_keep_original_spans_before_owner_lookup() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let Statement::Let(binding, expression) = &body[0] else {
        unreachable!()
    };
    for (depth, expected) in [(513, binding.span), (512, expression.span)] {
        let mut pass = transfer(&roots, binding.span);
        let environment = pass.empty_environment(binding.span).unwrap();
        assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 1);
        pass.remove(environment, binding.span).unwrap();
        let error = pass
            .literal_bindings(environment, body, 0, depth)
            .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(error.rule, Some("R058"));
        assert_eq!(error.labels[0].span, expected);
        assert!(source.slice(expected).is_ok());
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(pass.literal_runs.len(), 1);
    }
}

#[test]
fn depth_proof_restarts_at_nonzero_runs_after_an_ineligible_statement() {
    let source = input(BOUNDARIES);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let Statement::Let(binding, expression) = &body[2] else {
        unreachable!()
    };
    let at = Node::Statement(&body[0]).span();
    for warm in [false, true] {
        for depth in [511, 512, 513, usize::MAX] {
            let mut pass = transfer(&roots, at);
            let environment = pass.empty_environment(at).unwrap();
            assert_eq!(pass.literal_bindings(environment, body, 0, 511).unwrap(), 1);
            // Immutable ineligibility ends the run before either depth guard.
            assert_eq!(
                pass.literal_bindings(environment, body, 1, usize::MAX)
                    .unwrap(),
                1
            );
            if warm {
                assert_eq!(pass.literal_bindings(environment, body, 2, 511).unwrap(), 3);
            }
            if depth > 511 {
                pass.remove(environment, at).unwrap();
            }
            let result = pass.literal_bindings(environment, body, 2, depth);
            if depth == 511 {
                assert_eq!(result.unwrap(), 3);
                assert!(pass.arena.environment(environment, at).unwrap().is_empty());
            } else {
                let error = result.unwrap_err();
                let expected = if depth == 512 {
                    expression.span
                } else {
                    binding.span
                };
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.rule, Some("R058"));
                assert_eq!(error.labels[0].span, expected);
                assert!(error.message.contains("task checked IR levels"));
                assert!(source.slice(expected).is_ok());
                error.explanation.as_ref().unwrap().validate().unwrap();
                assert_eq!(pass.literal_runs.len(), 1 + usize::from(warm));
            }
        }
    }
}

#[test]
fn populated_owner_stops_a_warm_run_and_next_call_rechecks_depth() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let Statement::Let(binding, expression) = &body[1] else {
        unreachable!()
    };
    let at = Node::Statement(&body[0]).span();
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    assert_eq!(pass.literal_bindings(environment, body, 0, 511).unwrap(), 3);
    assert_eq!(pass.literal_bindings(environment, body, 1, 511).unwrap(), 3);
    let local = Value {
        local: true,
        ..Value::default()
    };
    let external = pass.external() + size_of::<Value<'_, '_>>();
    let assigned = pass
        .arena
        .insert_value(&local, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    pass.bind(environment, binding.id, assigned, at).unwrap();
    let retained = pass.arena.metadata_bytes();
    // Both a later owned binding and an owned first binding stop the scan.
    assert_eq!(pass.literal_bindings(environment, body, 0, 511).unwrap(), 1);
    assert_eq!(pass.literal_bindings(environment, body, 1, 511).unwrap(), 1);
    for (depth, expected) in [(513, binding.span), (512, expression.span)] {
        let error = pass
            .literal_bindings(environment, body, 1, depth)
            .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(error.labels[0].span, expected);
        assert!(source.slice(expected).is_ok());
        assert!(pass.arena.environment(environment, at).unwrap()[&binding.id].local);
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert_eq!(pass.literal_runs.len(), 2);
    }
}

#[test]
fn later_literal_statement_and_expression_visits_keep_their_work_spans() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let at = Node::Statement(&body[0]).span();
    let Statement::Let(binding, expression) = &body[1] else {
        unreachable!()
    };
    let mut baseline = transfer(&roots, at);
    let environment = baseline.empty_environment(at).unwrap();
    assert_eq!(
        baseline
            .literal_bindings(environment, body, 0, 511)
            .unwrap(),
        3
    );
    let before = baseline.worklist.work();
    assert_eq!(baseline.literal_run(body, 0, at).unwrap().end, Some(3));
    let lookup_work = baseline.worklist.work() - before;
    let mut count = None;
    let mut depth_proved = false;
    let before = baseline.worklist.work();
    assert!(
        baseline
            .literal_binding_in_run::<true>(
                environment,
                &body[0],
                511,
                &mut count,
                &mut depth_proved,
            )
            .unwrap()
    );
    baseline.charge(1, at).unwrap();
    let first_work = baseline.worklist.work() - before;
    for (before_visit, expected) in [(1, binding.span), (2, expression.span)] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        assert_eq!(pass.literal_bindings(environment, body, 0, 511).unwrap(), 3);
        let retained = pass.arena.metadata_bytes();
        let bytes = pass.dynamic;
        pass.charge(
            MAX_WORK - pass.worklist.work() - lookup_work - first_work - before_visit,
            at,
        )
        .unwrap();
        let error = pass
            .literal_bindings(environment, body, 0, 511)
            .unwrap_err();
        assert_eq!(pass.worklist.work(), MAX_WORK + 1);
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(error.rule, Some("R058"));
        assert_eq!(error.labels[0].span, expected);
        assert!(source.slice(expected).is_ok());
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert_eq!(pass.dynamic, bytes);
        assert_eq!(pass.literal_runs.len(), 1);
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
    }
}

#[test]
fn first_depth_guards_keep_exact_and_short_combined_work_precedence() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let Statement::Let(binding, expression) = &body[0] else {
        unreachable!()
    };
    let at = binding.span;
    for warm in [false, true] {
        for (depth, guard_work, expected) in [(513, 2, binding.span), (512, 4, expression.span)] {
            let mut baseline = transfer(&roots, at);
            let environment = baseline.empty_environment(at).unwrap();
            if warm {
                assert_eq!(
                    baseline
                        .literal_bindings(environment, body, 0, 511)
                        .unwrap(),
                    1
                );
            }
            let before = baseline.worklist.work();
            baseline.literal_run(body, 0, at).unwrap();
            let lookup_work = baseline.worklist.work() - before;
            let through_guard = lookup_work + 1 + if warm { 0 } else { 3 } + guard_work;
            for short in [false, true] {
                let mut pass = transfer(&roots, at);
                let environment = pass.empty_environment(at).unwrap();
                if warm {
                    assert_eq!(pass.literal_bindings(environment, body, 0, 511).unwrap(), 1);
                }
                pass.remove(environment, at).unwrap();
                pass.charge(
                    MAX_WORK - pass.worklist.work() - through_guard + usize::from(short),
                    at,
                )
                .unwrap();
                let error = pass
                    .literal_bindings(environment, body, 0, depth)
                    .unwrap_err();
                assert_eq!(pass.worklist.work(), MAX_WORK + usize::from(short));
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.rule, Some("R058"));
                assert_eq!(error.labels[0].span, expected);
                assert!(error.message.contains(if short {
                    "task capture analysis steps"
                } else {
                    "task checked IR levels"
                }));
                assert!(source.slice(expected).is_ok());
                assert_eq!(pass.literal_runs.len(), usize::from(warm));
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
        }
    }
}

#[test]
fn cold_range_publication_keeps_prior_ranges_on_exact_and_short_work() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let at = Node::Statement(&body[0]).span();
    let mut baseline = transfer(&roots, at);
    let environment = baseline.empty_environment(at).unwrap();
    assert_eq!(
        baseline.literal_bindings(environment, body, 1, 1).unwrap(),
        3
    );
    let before = baseline.worklist.work();
    assert_eq!(
        baseline.literal_bindings(environment, body, 0, 1).unwrap(),
        3
    );
    let work = baseline.worklist.work() - before;
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        assert_eq!(pass.literal_bindings(environment, body, 1, 1).unwrap(), 3);
        let retained = pass.arena.metadata_bytes();
        let bytes = pass.dynamic;
        let pointer = pass.arena.environment(environment, at).unwrap() as *const _;
        pass.charge(
            MAX_WORK - pass.worklist.work() - work + usize::from(short),
            at,
        )
        .unwrap();
        let result = pass.literal_bindings(environment, body, 0, 1);
        assert_eq!(result.is_err(), short);
        assert_eq!(pass.worklist.work(), MAX_WORK + usize::from(short));
        assert_eq!(pass.literal_runs.len(), 2 - usize::from(short));
        let prior = pass.literal_runs.iter().find(|run| run.start == 1).unwrap();
        assert!(std::ptr::eq(prior.body, body.as_slice()));
        assert_eq!(prior.end, 3);
        assert!(
            pass.literal_runs
                .windows(2)
                .all(|runs| runs[0].key() < runs[1].key())
        );
        assert_eq!(pass.dynamic, bytes);
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert_eq!(
            pass.arena.environment(environment, at).unwrap() as *const _,
            pointer
        );
        if let Err(error) = result {
            assert_eq!(error.labels[0].span, at);
            assert_eq!(error.rule, Some("R058"));
        }
    }
}

#[test]
fn range_growth_admits_old_and_new_capacity_beside_the_live_owner() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let at = Node::Statement(&body[0]).span();
    let mut query = TaskWorklist::new(0, at).unwrap();
    query.charge_transfer(0, 0, at).unwrap();
    let query_workspace = query.peak_metadata_bytes() - query.metadata_bytes();
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        for (slice, start) in [
            (body.as_slice(), 0),
            (body.as_slice(), 1),
            (body.as_slice(), 2),
            (&body[..2], 0),
        ] {
            pass.literal_bindings(environment, slice, start, 1).unwrap();
        }
        assert_eq!(pass.literal_runs.len(), 4);
        assert_eq!(pass.literal_runs.capacity(), 4);
        let retained = pass.arena.metadata_bytes();
        let pointer = pass.arena.environment(environment, at).unwrap() as *const _;
        let old_backing = pass.literal_runs.capacity() * size_of::<LiteralRun<'_>>();
        let new_backing = 8 * size_of::<LiteralRun<'_>>();
        let bytes = MAXIMUM - pass.all_live() - query_workspace - new_backing + usize::from(short);
        let padding = vec![0u8; bytes];
        assert_eq!(padding.capacity(), bytes);
        pass.dynamic += padding.capacity();
        let before = pass.dynamic;
        let result = pass.literal_bindings(environment, &body[..1], 0, 1);
        assert_eq!(result.is_err(), short);
        assert_eq!(pass.literal_runs.len(), 5 - usize::from(short));
        assert_eq!(pass.literal_runs.capacity(), if short { 4 } else { 8 });
        assert_eq!(
            pass.dynamic,
            before + if short { 0 } else { new_backing - old_backing }
        );
        let prior = pass
            .literal_runs
            .iter()
            .find(|run| std::ptr::eq(run.body, body.as_slice()) && run.start == 0)
            .unwrap();
        assert_eq!(prior.end, 3);
        assert!(
            pass.literal_runs
                .windows(2)
                .all(|runs| runs[0].key() < runs[1].key())
        );
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert_eq!(
            pass.arena.environment(environment, at).unwrap() as *const _,
            pointer
        );
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
            assert_eq!(error.rule, Some("R058"));
        }
        assert_eq!(padding.len(), bytes);
    }
}

#[test]
fn unrelated_ranges_keep_hit_and_miss_work_logarithmic_at_the_entry_cap() {
    let source = input(RUN);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let body = &roots[0].body().body;
    let unrelated = vec![body[0].clone(); MAX_MATERIALIZED_TYPE_NODES - 1];
    let target = &body[..1];
    let at = Node::Statement(&body[0]).span();
    for count in [0, 31, 511, MAX_MATERIALIZED_TYPE_NODES - 1] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        let mut runs = Vec::with_capacity(count + 1);
        for statement in unrelated.iter().take(count) {
            runs.push(LiteralRun {
                body: std::slice::from_ref(statement),
                start: 0,
                end: 1,
            });
        }
        runs.push(LiteralRun {
            body: target,
            start: 0,
            end: 1,
        });
        runs.sort_unstable_by_key(LiteralRun::key);
        pass.reserve(runs.capacity() * size_of::<LiteralRun<'_>>(), at)
            .unwrap();
        pass.literal_runs = runs;
        let bytes = pass.dynamic;
        let capacity = pass.literal_runs.capacity();
        let pointer = pass.literal_runs.as_ptr();
        let logarithm = usize::BITS as usize - pass.literal_runs.len().leading_zeros() as usize;
        let before = pass.worklist.work();
        assert_eq!(pass.literal_bindings(environment, target, 0, 1).unwrap(), 1);
        assert!(pass.worklist.work() - before <= 32 + 16 * logarithm);
        let before = pass.worklist.work();
        let missing = pass.literal_run(body, 0, at).unwrap();
        assert!(missing.end.is_none());
        assert!(missing.index <= pass.literal_runs.len());
        assert!(pass.worklist.work() - before <= 16 + 16 * logarithm);
        if count + 1 == MAX_MATERIALIZED_TYPE_NODES {
            // A full optional index still performs the original cold scan.
            assert_eq!(pass.literal_bindings(environment, body, 0, 1).unwrap(), 3);
        }
        assert_eq!(pass.literal_runs.len(), count + 1);
        assert_eq!(pass.literal_runs.capacity(), capacity);
        assert_eq!(pass.literal_runs.as_ptr(), pointer);
        assert_eq!(pass.dynamic, bytes);
        assert!(pass.literal_runs.iter().all(|run| run.end == 1));
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
    }
}

#[test]
fn sorted_range_insertion_admits_the_full_suffix_before_exact_or_short_commit() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let statement = &roots[0].body().body[0];
    let unrelated = vec![statement.clone(); 33];
    let target = &unrelated[..1];
    let at = Node::Statement(statement).span();
    let prepared = || {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        let mut runs = Vec::with_capacity(64);
        for statement in &unrelated[1..] {
            runs.push(LiteralRun {
                body: std::slice::from_ref(statement),
                start: 0,
                end: 1,
            });
        }
        runs.sort_unstable_by_key(LiteralRun::key);
        pass.reserve(runs.capacity() * size_of::<LiteralRun<'_>>(), at)
            .unwrap();
        pass.literal_runs = runs;
        (pass, environment)
    };
    let (mut baseline, _) = prepared();
    let before = baseline.worklist.work();
    baseline.retain_literal_run(target, 0, 1, 0, at).unwrap();
    let work = baseline.worklist.work() - before;
    assert!(work >= 32 * size_of::<LiteralRun<'_>>().div_ceil(size_of::<usize>()));
    for short in [false, true] {
        let (mut pass, environment) = prepared();
        let previous: Vec<_> = pass
            .literal_runs
            .iter()
            .map(|run| (run.key(), run.end))
            .collect();
        let bytes = pass.dynamic;
        let capacity = pass.literal_runs.capacity();
        let pointer = pass.literal_runs.as_ptr();
        let retained = pass.arena.metadata_bytes();
        let owner = pass.arena.environment(environment, at).unwrap() as *const _;
        pass.charge(
            MAX_WORK - pass.worklist.work() - work + usize::from(short),
            at,
        )
        .unwrap();
        let result = pass.retain_literal_run(target, 0, 1, 0, at);
        assert_eq!(result.is_err(), short);
        assert_eq!(pass.worklist.work(), MAX_WORK + usize::from(short));
        assert_eq!(pass.literal_runs.len(), 33 - usize::from(short));
        assert_eq!(pass.literal_runs.capacity(), capacity);
        assert_eq!(pass.literal_runs.as_ptr(), pointer);
        assert_eq!(pass.dynamic, bytes);
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert_eq!(
            pass.arena.environment(environment, at).unwrap() as *const _,
            owner
        );
        let suffix = &pass.literal_runs[usize::from(!short)..];
        let after: Vec<_> = suffix.iter().map(|run| (run.key(), run.end)).collect();
        assert_eq!(after, previous);
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.rule, Some("R058"));
            assert_eq!(error.labels[0].span, at);
        } else {
            assert!(std::ptr::eq(pass.literal_runs[0].body, target));
            assert_eq!(pass.literal_runs[0].end, 1);
        }
    }
}

#[test]
fn omission_requires_a_literal_and_both_closed_primitive_types() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let original = &roots[0].body().body[0];
    let at = Node::Statement(original).span();
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    for ty in [Ty::Int, Ty::Number, Ty::String, Ty::Bool, Ty::Unit] {
        let mut statement = original.clone();
        let Statement::Let(binding, expression) = &mut statement else {
            unreachable!()
        };
        binding.ty = ty.clone();
        expression.ty = ty;
        assert!(pass.literal_binding(environment, &statement, 1).unwrap());
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
    }
    for ty in [
        Ty::Var(0),
        Ty::rigid(0, "T"),
        Ty::named("Account", Vec::new()),
        Ty::Function(Vec::new(), Box::new(Ty::Int), 0),
        Ty::Never,
    ] {
        for binding_type in [true, false] {
            let mut statement = original.clone();
            let Statement::Let(binding, expression) = &mut statement else {
                unreachable!()
            };
            if binding_type {
                binding.ty = ty.clone();
            } else {
                expression.ty = ty.clone();
            }
            assert!(!pass.literal_binding(environment, &statement, 1).unwrap());
        }
    }
    let mut statement = original.clone();
    let Statement::Let(binding, expression) = &mut statement else {
        unreachable!()
    };
    expression.kind = Kind::Binding(binding.clone());
    assert!(!pass.literal_binding(environment, &statement, 1).unwrap());
    assert!(pass.arena.environment(environment, at).unwrap().is_empty());
}

#[test]
fn reused_bindings_preserve_empty_entries_and_fall_back_for_owned_facts() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let statement = &roots[0].body().body[0];
    let Statement::Let(binding, _) = statement else {
        unreachable!()
    };
    let at = binding.span;
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    for _ in 0..100 {
        assert!(pass.literal_binding(environment, statement, 1).unwrap());
    }
    assert!(pass.arena.environment(environment, at).unwrap().is_empty());
    let local = Value {
        local: true,
        ..Value::default()
    };
    let external = pass.external() + size_of::<Value<'_, '_>>();
    let assigned = pass
        .arena
        .insert_value(&local, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    pass.bind(environment, binding.id, assigned, at).unwrap();
    assert!(!pass.literal_binding(environment, statement, 1).unwrap());
    assert!(pass.arena.environment(environment, at).unwrap()[&binding.id].local);
    let empty = pass.unit(at).unwrap();
    pass.bind(environment, binding.id, empty, at).unwrap();
    let retained = pass.arena.metadata_bytes();
    for _ in 0..100 {
        assert!(pass.literal_binding(environment, statement, 1).unwrap());
    }
    assert_eq!(pass.arena.metadata_bytes(), retained);
    let entries = pass.arena.environment(environment, at).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[&binding.id].empty());
}

#[test]
fn checked_depth_keeps_statement_and_expression_original_spans() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let statement = &roots[0].body().body[0];
    let Statement::Let(binding, expression) = statement else {
        unreachable!()
    };
    for (depth, expected) in [(513, binding.span), (512, expression.span)] {
        let mut pass = transfer(&roots, binding.span);
        let environment = pass.empty_environment(binding.span).unwrap();
        // An expired owner would fail metadata lookup. Depth takes precedence,
        // as it does when the ordinary interpreter enters either authored node.
        pass.remove(environment, binding.span).unwrap();
        let error = pass
            .literal_binding(environment, statement, depth)
            .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(error.rule, Some("R058"));
        assert_eq!(error.labels[0].span, expected);
        assert!(source.slice(expected).is_ok());
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn literal_visits_share_exact_work_and_metadata_limits_without_mutation() {
    let source = input(SIMPLE);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let statement = &roots[0].body().body[0];
    let at = Node::Statement(statement).span();
    let mut baseline = transfer(&roots, at);
    let environment = baseline.empty_environment(at).unwrap();
    let before = baseline.worklist.work();
    assert!(baseline.literal_binding(environment, statement, 1).unwrap());
    let operation_work = baseline.worklist.work() - before;
    assert!(operation_work > 0);
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        let retained = pass.arena.metadata_bytes();
        pass.charge(
            MAX_WORK - pass.worklist.work() - operation_work + usize::from(short),
            at,
        )
        .unwrap();
        let result = pass.literal_binding(environment, statement, 1);
        assert_eq!(result.is_err(), short);
        assert_eq!(pass.worklist.work(), MAX_WORK + usize::from(short));
        assert_eq!(pass.arena.metadata_bytes(), retained);
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
        }
    }
    let mut query = TaskWorklist::new(0, at).unwrap();
    query.charge_transfer(0, 0, at).unwrap();
    let query_workspace = query.peak_metadata_bytes() - query.metadata_bytes();
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let environment = pass.empty_environment(at).unwrap();
        let bytes = MAXIMUM - pass.all_live() - query_workspace + usize::from(short);
        let padding = vec![0u8; bytes];
        assert_eq!(padding.capacity(), bytes);
        // This fixture owns real caller backing across the entire operation;
        // the first admission observes either the exact limit or one byte over.
        pass.dynamic += padding.capacity();
        let result = pass.literal_binding(environment, statement, 1);
        assert_eq!(result.is_err(), short);
        assert!(pass.arena.environment(environment, at).unwrap().is_empty());
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
        }
        assert_eq!(padding.len(), bytes);
    }
}

#[test]
fn captured_scalars_and_aggregate_members_keep_ordinary_safety_results() {
    let prefix = "def main(using workers of TaskAuthority, state state of State) ret Bool requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  let number be 42\n  let text be \"ação\"\n  let flag be true\n  let unit be ()\n  let values be [number]\n  let cell be call new cell(value:number,using:state)\n";
    for (body, reject) in [
        (
            "  let work be function() ret Outcome of (List of Int) because String =\n    return perfect with values\n",
            false,
        ),
        (
            "  let work be function() ret Outcome of String because String =\n    return perfect with text\n",
            false,
        ),
        (
            "  let work be function() ret Outcome of Int because String requires [State] =\n    return perfect with call read cell(from:cell)\n",
            true,
        ),
    ] {
        parity(
            &format!(
                "{prefix}{body}  return when call run tasks(in:[work],maximum:1,using:workers)\n    is perfect with values then\n      yield true\n    is imperfect with issue then\n      yield false\n"
            ),
            reject,
        );
    }
}
