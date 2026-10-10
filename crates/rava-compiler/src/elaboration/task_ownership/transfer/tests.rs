//! Ordinary source behavior is the oracle for the shared borrowed producer.
use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
mod growth;
mod imported;
const EFFECTS: &str = "FileRead,FileWrite,Network,Clock,Random,Console,State,Task";
const TYPES: &str = "alias JobResult to Outcome of Int because String\nalias Job to Function () ret (JobResult) requires [State]\n";
const SETUP: &str = "let payload be call new cell(value:42,using:state)\nlet safe be function() ret JobResult requires [State] =\n  return perfect with 7\nlet local be function() ret JobResult requires [State] =\n  return perfect with call read cell(from:payload)\n";
pub(super) fn input(text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add("transfer-λ.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
pub(super) fn checked(module: &ast::Module) -> Checker<'_> {
    let mut checker = Checker::new(module).unwrap();
    checker.check_declarations().unwrap();
    checker.prepare_concepts().unwrap();
    checker.check_rules().unwrap();
    for index in 0..module.functions.len() {
        checker.check_function(index).unwrap();
    }
    checker.initialize_constants().unwrap();
    checker.check_requirements().unwrap();
    for function in checker.functions.iter().flatten() {
        checker.check_determined_stmts(&function.body).unwrap();
    }
    checker
}
pub(super) fn local_roots<'a, 'm>(checker: &'a Checker<'m>) -> Vec<TaskFunction<'a, 'm>> {
    checker
        .functions
        .iter()
        .enumerate()
        .filter_map(|(ordinal, function)| {
            function.as_ref().map(|function| {
                TaskFunction::new(CheckedRowView::new(checker), ordinal, function.span).unwrap()
            })
        })
        .collect()
}
fn program(prefix: &str, body: &str) -> String {
    format!(
        "{TYPES}{prefix}\ndef main(using workers of TaskAuthority, state state of State) ret Bool requires [{EFFECTS}] =\n{}\n",
        body.lines()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}
fn submit(jobs: &str) -> String {
    format!(
        "return when call run tasks(in:{jobs},maximum:1,using:workers)\n  is perfect with values then\n    yield true\n  is imperfect with issue then\n    yield false"
    )
}
fn legacy(checker: &Checker<'_>) -> Result<(), Diagnostic> {
    let mut pass = Analysis {
        view: CheckedRowView::new(checker),
        work: 0,
        active: BTreeSet::new(),
        cells: CellStore::new(),
        calls: Vec::new(),
        origins: BTreeMap::new(),
    };
    for (ordinal, function) in checker.functions.iter().enumerate() {
        if let Some(function) = function {
            pass.cells.clear();
            pass.function(
                TaskFunction::new(pass.view, ordinal, function.span)?,
                &Environment::new(),
                &[],
                function.span,
            )?;
        }
    }
    Ok(())
}
pub(super) fn parity(text: &str, reject: bool) {
    let source = input(text);
    let module = ast::parse(&source).unwrap_or_else(|error| panic!("{error:?}\n{text}"));
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots.last().unwrap().body().span;
    let oracle = legacy(&checker);
    assert_eq!(oracle.is_err(), reject, "ordinary oracle\n{text}");
    let result = check(&roots, None, 4096, at);
    if reject {
        let error = result
            .err()
            .unwrap_or_else(|| panic!("task-local facts crossed boundary\n{text}"));
        let original = oracle.err().unwrap();
        assert_eq!(
            (error.code, error.rule),
            (original.code, original.rule),
            "{error:?}\n{text}"
        );
        let evidence = error.explanation.as_ref().unwrap();
        evidence.validate().unwrap();
        assert!(
            error
                .labels
                .iter()
                .all(|label| source.slice(label.span).is_ok())
        );
    } else {
        let result = result.unwrap_or_else(|error| panic!("{error:?}\n{text}"));
        assert!(result.declarations().obligations().is_empty());
        assert!(result.concrete().unwrap().validates(&roots, None));
        assert!(result.work() > 0 && result.work() <= MAX_WORK);
        assert!(result.peak_metadata_bytes() >= 4096 + result.metadata_bytes());
    }
}
#[test]
fn ordinary_none_store_capture_result_and_private_worker_cells_keep_diagnostic_parity() {
    for (body,reject) in [
        ("let work be function() ret JobResult requires [State] =\n  return perfect with 42\n".to_owned()+&submit("[work]"),false),
        ("let work be function() ret JobResult requires [State] =\n  let cell be call new cell(value:42,using:state)\n  return perfect with call read cell(from:cell)\n".to_owned()+&submit("[work]"),false),
        (SETUP.to_owned()+&submit("[local]"),true),
        (SETUP.to_owned()+"let jobs be [local]\n"+&submit("jobs"),true),
    ] {parity(&program("",&body),reject);}
    let source = "def main(using workers of TaskAuthority) ret Bool requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  let work be function() ret Outcome of (Cell of (Int)) because String requires [State] =\n    return perfect with call new cell(value:42)\n  return when call run tasks(in:[work],maximum:1,using:workers)\n    is perfect with values then\n      yield true\n    is imperfect with issue then\n      yield false\n";
    // Explicit worker State is supplied by the ambient task effect contract.
    let source = source
        .replace(
            "def main(using workers of TaskAuthority)",
            "def main(using workers of TaskAuthority, state state of State)",
        )
        .replace("new cell(value:42)", "new cell(value:42,using:state)");
    // The callback allocates with its captured State authority; State itself is
    // immutable authority and the returned Cell is the refusal's result fact.
    let source = input(&source);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let error = check(&roots, None, 4096, roots[0].body().span)
        .err()
        .unwrap();
    let evidence = error.explanation.as_ref().unwrap();
    assert_eq!(evidence.reason, Reason::TaskResult);
    evidence.validate().unwrap();
    assert!(evidence.facts.iter().any(|fact|matches!(&fact.value,FactValue::ActualType(name) if name=="Outcome of (Cell of (Int)) because String")));
    assert!(
        evidence.facts.iter().any(
            |fact| matches!(&fact.value,FactValue::Signature{name,..} if name=="task callback")
        )
    );
}
#[test]
fn ordinary_none_store_strong_clear_snapshot_and_distinct_factory_contexts_keep_parity() {
    let replace = "def replace(in target of Cell of (Job), with value of Job) ret Unit requires [State] =\n  return call write cell(to:target,value:value)\n";
    for (prefix, body, reject) in [
        (
            "",
            SETUP.to_owned()
                + "let holder be call new cell(value:local,using:state)\nperform call write cell(value:safe,to:holder)\nlet selected be call read cell(from:holder)\n"
                + &submit("[selected]"),
            false,
        ),
        (
            replace,
            SETUP.to_owned()
                + "let holder be call new cell(value:local,using:state)\nperform call replace(with:safe,in:holder)\nlet selected be call read cell(from:holder)\n"
                + &submit("[selected]"),
            false,
        ),
        (
            replace,
            SETUP.to_owned()
                + "let holder be call new cell(value:safe,using:state)\nperform call replace(with:local,in:holder)\nlet selected be call read cell(from:holder)\n"
                + &submit("[selected]"),
            true,
        ),
        (
            "",
            SETUP.to_owned()
                + "let holder be call new cell(value:safe,using:state)\nlet selected be call read cell(from:holder)\nperform call write cell(to:holder,value:local)\n"
                + &submit("[selected]"),
            false,
        ),
    ] {
        parity(&program(prefix, &body), reject);
    }
    let factory = "def holder(value of Job, using state of State) ret Cell of (Job) requires [State] =\n  return call new cell(value:value,using:state)\ndef wrapped(value of Job, using state of State) ret Cell of (Job) requires [State] =\n  return call holder(value:value,using:state)\n";
    for operation in ["holder", "wrapped"] {
        let body = format!(
            "{SETUP}let first be call {operation}(value:local,using:state)\nlet second be call {operation}(using:state,value:safe)\nperform call write cell(to:first,value:local)\nlet selected be call read cell(from:second)\n{}",
            submit("[selected]")
        );
        parity(&program(factory, &body), false);
    }
}
#[test]
fn ordinary_none_store_generic_forwarding_and_outer_capture_paths_keep_parity() {
    let generic = "def identity with any T(value of T) ret T =\n  return value\n";
    for (value, reject) in [("safe", false), ("local", true)] {
        let body = format!(
            "{SETUP}let carried be call identity(value:{value})\n{}",
            submit("[carried]")
        );
        parity(&program(generic, &body), reject);
    }
    let body = "let cell be call new cell(value:42,using:state)\nlet reader be function() ret Int requires [State] =\n  return call read cell(from:cell)\nlet work be function() ret JobResult requires [State] =\n  return perfect with call reader()\n";
    parity(&program("", &(body.to_owned() + &submit("[work]"))), true);
}
pub(super) fn transfer<'roots, 'a, 'm>(
    roots: &'roots [TaskFunction<'a, 'm>],
    at: Span,
) -> Transfer<'roots, 'a, 'm, 'a> {
    let baseline = 4096;
    let fixed = fixed_workspace();
    let worklist = TaskWorklist::new(baseline + fixed, at).unwrap();
    let arena = TransferScratch::new(baseline + fixed + worklist.metadata_bytes(), at).unwrap();
    Transfer {
        roots,
        store: None,
        worklist,
        arena,
        baseline,
        fixed,
        dynamic: 0,
        observations: Vec::new(),
        memo: Vec::new(),
        empty_types: Vec::new(),
        literal_runs: Vec::new(),
        repeats: Vec::new(),
        aggregate_orders: Vec::new(),
        ordinary_repeats: false,
        key: None,
        function: None,
        generic: None,
        replay: false,
    }
}
#[test]
fn unpublished_dependency_scalar_return_and_divergence_have_distinct_normal_exit() {
    for (helper, normal) in [
        ("def helper() ret Int =\n  return 42\n", true),
        ("def helper() ret Int =\n  return call helper()\n", false),
    ] {
        let source = input(
            &(helper.to_owned()
                + "def main() ret Int requires [Task] =\n  let value be call helper()\n  return value\n"),
        );
        let module = ast::parse(&source).unwrap();
        let checker = checked(&module);
        let roots = local_roots(&checker);
        let at = roots.last().unwrap().body().span;
        let mut pass = transfer(&roots, at);
        pass.seed(at).unwrap();
        let scratch = pass.scratch();
        let key = pass.worklist.next(scratch, at).unwrap().unwrap();
        pass.visit(key, at).unwrap();
        assert!(
            !pass
                .worklist
                .view(key)
                .unwrap()
                .result()
                .unwrap()
                .normal_exit
        );
        pass.settle(at).unwrap();
        assert!(pass.worklist.settled());
        let result = pass.worklist.view(key).unwrap().result().unwrap();
        assert_eq!(result.normal_exit, normal);
        assert!(result.returned.empty());
        assert!(result.cells.is_empty());
    }
}
#[test]
fn authored_callback_items_keep_separate_contexts_and_private_cells() {
    let body = "let work be function() ret JobResult requires [State] =\n  let cell be call new cell(value:42,using:state)\n  return perfect with call read cell(from:cell)\n";
    let source = input(&program("", &(body.to_owned() + &submit("[work,work]"))));
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut pass = transfer(&roots, at);
    pass.seed(at).unwrap();
    pass.settle(at).unwrap();
    let mut callbacks = Vec::new();
    let mut main_cells = None;
    for key in pass.worklist.discovery_keys() {
        let view = pass.worklist.view(key).unwrap();
        if view.function().body().lambda {
            callbacks.push(key);
            assert!(view.incoming_cells().is_empty());
            assert_eq!(view.result().unwrap().cells.len(), 1);
        } else {
            main_cells = Some(view.result().unwrap().cells.len());
        }
    }
    assert_eq!(callbacks.len(), 2);
    assert!(callbacks[0].invocation != callbacks[1].invocation);
    assert_eq!(main_cells, Some(0));
    let declarations = pass.conclusions(at).unwrap();
    assert!(declarations.obligations().is_empty());
}
#[test]
fn unused_generic_template_keeps_declaration_obligations_without_an_actual_witness() {
    let generic = "public def batch with any T(from value of T, using workers of TaskAuthority) ret Unit requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  let work be function() ret Outcome of T because String =\n    return perfect with value\n  let report be call run tasks(in:[work],maximum:1,using:workers)\n  return ()\n";
    let source = input(generic);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let result = check(&roots, None, 4096, at).unwrap();
    assert!(result.concrete().is_none());
    assert!(result.require_concrete(at).is_err());
    assert!(!result.declarations().obligations().is_empty());
    for obligation in result.declarations().obligations() {
        assert!(!obligation.dependencies.is_empty());
        assert!(source.slice(obligation.source.span).is_ok());
        for atom in &obligation.dependencies {
            assert_eq!(
                atom.function.body().signature.rigids[atom.ordinal],
                atom.rigid
            );
        }
    }
    let source = input(
        &(generic.to_owned()
            + "def main(using workers of TaskAuthority) ret Unit requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  return call batch(from:42,using:workers)\n"),
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let result = check(&roots, None, 4096, at).unwrap();
    assert!(result.concrete().unwrap().validates(&roots, None));
    assert!(!result.declarations().obligations().is_empty());
}
#[test]
fn completed_report_is_independent_and_nonzero_exact_peak_refusal_is_original() {
    let source = input("def main() ret Int requires [Task] =\n  return 42\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let report = check(&roots, None, 4096, at).unwrap();
    let delta = report.peak_metadata_bytes() - 4096;
    let exact = check(&roots, None, MAXIMUM - delta, at).unwrap();
    assert_eq!(exact.peak_metadata_bytes(), MAXIMUM);
    assert_eq!(exact.work(), report.work());
    let other_roots = roots.to_vec();
    assert!(!report.concrete().unwrap().validates(&other_roots, None));
    let error = check(&roots, None, MAXIMUM - delta + 1, at).err().unwrap();
    assert_eq!(error.code, "E_LIMIT");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}

#[test]
fn aggregate_orders_reuse_syntax_while_refreshing_inputs_and_exact_occurrences() {
    let source = input(
        "def main(value of Int) ret Int requires [Task] =\n  let values be [value]\n  return 42\n",
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let Statement::Let(_, expression) = &roots[0].body().body[0] else {
        panic!("aggregate fixture")
    };
    let Kind::List(children) = &expression.kind else {
        panic!("list fixture")
    };
    let Kind::Binding(binding) = &children[0].kind else {
        panic!("binding fixture")
    };
    let duplicate = expression.clone();
    let mut unsupported = expression.clone();
    unsupported.kind = Kind::Coerce(Box::new(expression.clone()));
    let at = expression.span;
    let mut pass = transfer(&roots, at);
    let environment = pass.empty_environment(at).unwrap();
    let empty = pass.unit(at).unwrap();
    pass.bind(environment, binding.id, empty, at).unwrap();
    let first = pass
        .pure_aggregate(environment, expression, 2)
        .unwrap()
        .unwrap();
    assert_eq!(pass.aggregate_orders.len(), 1);
    assert!(!pass.arena.value(first, at).unwrap().items[0].local);
    let external = pass.external();
    let local = pass
        .arena
        .insert_value(
            &Value {
                local: true,
                ..Value::default()
            },
            external,
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
    pass.bind(environment, binding.id, local, at).unwrap();
    let second = pass
        .pure_aggregate(environment, expression, 2)
        .unwrap()
        .unwrap();
    assert_eq!(pass.aggregate_orders.len(), 1);
    assert!(first != second);
    assert!(!pass.arena.value(first, at).unwrap().items[0].local);
    assert!(pass.arena.value(second, at).unwrap().items[0].local);
    assert!(
        pass.pure_aggregate(environment, &duplicate, 2)
            .unwrap()
            .is_some()
    );
    assert_eq!(pass.aggregate_orders.len(), 2);
    assert!(
        pass.pure_aggregate(environment, &unsupported, 2)
            .unwrap()
            .is_none()
    );
    assert_eq!(pass.aggregate_orders.len(), 3);
    assert!(
        pass.pure_aggregate(environment, &unsupported, 2)
            .unwrap()
            .is_none()
    );
    assert_eq!(pass.aggregate_orders.len(), 3);

    let dynamic = pass.dynamic;
    *pass.worklist.storage_session().work = MAX_WORK;
    let error = pass
        .pure_aggregate(environment, expression, 2)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert_eq!(pass.aggregate_orders.len(), 3);
    assert_eq!(pass.dynamic, dynamic);
    assert!(pass.arena.value(second, at).unwrap().items[0].local);
    assert!(error.labels.iter().all(|label| label.span == at));
}

#[test]
fn aggregate_order_publication_admits_exact_work_and_preserves_prior_entries_on_refusal() {
    let source = input("def main() ret Int requires [Task] =\n  let values be [42]\n  return 42\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let Statement::Let(_, expression) = &roots[0].body().body[0] else {
        panic!("aggregate fixture")
    };
    let copies: Vec<_> = (0..5).map(|_| expression.clone()).collect();
    let at = expression.span;
    let mut measured = transfer(&roots, at);
    for copy in &copies[..4] {
        measured.aggregate_order(copy).unwrap();
    }
    assert_eq!(measured.aggregate_orders.capacity(), 4);
    let before = measured.worklist.work();
    measured.aggregate_order(&copies[4]).unwrap();
    let needed = measured.worklist.work() - before;
    assert!(needed > 4);
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        for copy in &copies[..4] {
            pass.aggregate_order(copy).unwrap();
        }
        let before_dynamic = pass.dynamic;
        let old_capacity = pass.aggregate_orders.capacity();
        *pass.worklist.storage_session().work = MAX_WORK - needed + usize::from(short);
        let result = pass.aggregate_order(&copies[4]);
        if short {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(pass.worklist.work(), MAX_WORK + 1);
            assert_eq!(pass.aggregate_orders.len(), 4);
            assert_eq!(pass.aggregate_orders.capacity(), 8);
            assert_eq!(
                pass.dynamic,
                before_dynamic + (8 - old_capacity) * size_of::<AdmittedTask<AggregateOrder<'_>>>()
            );
            assert!(error.labels.iter().all(|label| label.span == at));
        } else {
            assert_eq!(result.unwrap(), 4);
            assert_eq!(pass.worklist.work(), MAX_WORK);
            assert_eq!(pass.aggregate_orders.len(), 5);
        }
        for (index, copy) in copies[..4].iter().enumerate() {
            assert!(std::ptr::eq(
                pass.aggregate_orders[index].value().expression(),
                copy
            ));
            assert!(pass.aggregate_orders[index].value().eligible());
        }
    }
}

#[test]
fn aggregate_order_publication_accounts_for_live_padding_at_exact_and_short_metadata() {
    let source =
        input("def main() ret Int requires [Task] =\n  let values be [42,7]\n  return 42\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let Statement::Let(_, expression) = &roots[0].body().body[0] else {
        panic!("aggregate fixture")
    };
    let copies: Vec<_> = (0..5).map(|_| expression.clone()).collect();
    let at = expression.span;
    let mut measured = transfer(&roots, at);
    for copy in &copies[..4] {
        measured.aggregate_order(copy).unwrap();
    }
    *measured.worklist.storage_session().peak = measured.all_live();
    measured.aggregate_order(&copies[4]).unwrap();
    let peak = measured.worklist.peak_metadata_bytes();
    assert!(peak < MAXIMUM);
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        for copy in &copies[..4] {
            pass.aggregate_order(copy).unwrap();
        }
        let padding = vec![0u8; MAXIMUM - peak + usize::from(short)];
        pass.reserve(padding.capacity(), at).unwrap();
        *pass.worklist.storage_session().peak = pass.all_live();
        let result = pass.aggregate_order(&copies[4]);
        if short {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(pass.aggregate_orders.len(), 4);
            assert!(
                error
                    .labels
                    .iter()
                    .all(|label| source.slice(label.span).is_ok())
            );
        } else {
            assert_eq!(result.unwrap(), 4);
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
            assert_eq!(pass.aggregate_orders.len(), 5);
        }
        for (index, copy) in copies[..4].iter().enumerate() {
            assert!(std::ptr::eq(
                pass.aggregate_orders[index].value().expression(),
                copy
            ));
        }
        assert_eq!(
            pass.dynamic,
            padding.capacity()
                + pass.aggregate_orders.capacity() * size_of::<AdmittedTask<AggregateOrder<'_>>>()
                + pass
                    .aggregate_orders
                    .iter()
                    .map(AdmittedTask::backing_bytes)
                    .sum::<usize>()
        );
        std::hint::black_box(&padding);
    }
}
