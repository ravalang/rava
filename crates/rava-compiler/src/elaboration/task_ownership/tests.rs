use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};

fn source(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
fn checked(module: &ast::Module) -> Checker<'_> {
    let mut checker = Checker::new(module).unwrap();
    checker.check_all().unwrap();
    checker
}
fn function<'a, 'm>(checker: &'a Checker<'m>, name: &str) -> TaskFunction<'a, 'm> {
    let ordinal = checker.names[name];
    TaskFunction::new(
        CheckedRowView::new(checker),
        ordinal,
        checker.functions[ordinal].as_ref().unwrap().span,
    )
    .unwrap()
}
fn analysis<'a, 'm>(checker: &'a Checker<'m>) -> Analysis<'a, 'm> {
    Analysis {
        view: CheckedRowView::new(checker),
        work: 0,
        active: BTreeSet::new(),
        cells: CellStore::new(),
        calls: Vec::new(),
        origins: BTreeMap::new(),
    }
}
const SIMPLE: &str = "def identity(from item of Int) ret Int =\n  return item\n";
const FACTORY: &str = "alias Job to Function () ret (Cell of (Int)) requires []\ndef make(using state of State) ret Job requires [State] =\n  let cell be call new cell(value: 42, using: state)\n  return function() ret Cell of (Int) =\n    return cell\n";

#[test]
fn equal_function_and_binding_ordinals_keep_distinct_checked_owners() {
    let input = source("task-rows.rava", SIMPLE);
    let module = ast::parse(&input).unwrap();
    let left = checked(&module);
    let right = checked(&module);
    let a = function(&left, "identity");
    let b = function(&right, "identity");
    assert_eq!(left.names["identity"], right.names["identity"]);
    assert_eq!(
        a.body().parameters[0].binding.id,
        b.body().parameters[0].binding.id
    );
    assert!(a != b);
    assert!(a == function(&left, "identity"));
    let mut merged = Value::default();
    for target in [a, b, a] {
        merged.join(Value {
            closures: vec![Closure {
                function: target,
                captures: Environment::new(),
                generic_facts: Vec::new(),
            }],
            ..Value::default()
        });
    }
    assert_eq!(merged.closures.len(), 2);
}

#[test]
fn returned_foreign_closure_calls_its_original_body_and_capture_bindings() {
    let root_source = source(
        "task-caller.rava",
        "alias Job to Function () ret (Cell of (Int)) requires []\ndef invoke(from job of Job) ret Cell of (Int) =\n  return call job()\ndef unrelated() ret Int =\n  return 0\n",
    );
    let child_source = source("task-child.rava", FACTORY);
    let root_module = ast::parse(&root_source).unwrap();
    let child_module = ast::parse(&child_source).unwrap();
    let root = checked(&root_module);
    let child = checked(&child_module);
    let mut pass = analysis(&root);
    let make = function(&child, "make");
    let closure = pass
        .function(make, &Environment::new(), &[], make.body().span)
        .unwrap();
    assert!(closure.contains_local());
    assert_eq!(closure.closures.len(), 1);
    assert!(std::ptr::eq(
        closure.closures[0].function.view.checker(),
        &child
    ));
    let invoke = function(&root, "invoke");
    let result = pass
        .function(
            invoke,
            &Environment::new(),
            &[("from".into(), closure)],
            invoke.body().span,
        )
        .unwrap();
    assert!(result.contains_local());
    assert_eq!(result.cells.len(), 1);
    assert!(std::ptr::eq(pass.view.checker(), &root));
    assert!(pass.active.is_empty() && pass.calls.is_empty());
}

#[test]
fn identical_original_allocation_sites_remain_distinct_between_checked_rows() {
    let input = source("task-factory.rava", FACTORY);
    let module = ast::parse(&input).unwrap();
    let left = checked(&module);
    let right = checked(&module);
    let mut pass = analysis(&left);
    for checker in [&left, &right] {
        let make = function(checker, "make");
        pass.function(make, &Environment::new(), &[], make.body().span)
            .unwrap();
    }
    let keys = pass.cells.keys().collect::<Vec<_>>();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].allocation, keys[1].allocation);
    assert_eq!(keys[0].calls, keys[1].calls);
    assert_ne!(keys[0].owner, keys[1].owner);
    assert!(pass.cells.values().all(|state| !state.multiple));
}

#[test]
fn failed_foreign_body_restores_the_callers_view_and_active_stack() {
    let root_source = source("limit-caller.rava", SIMPLE);
    let child_source = source("limit-child.rava", SIMPLE);
    let root_module = ast::parse(&root_source).unwrap();
    let child_module = ast::parse(&child_source).unwrap();
    let root = checked(&root_module);
    let child = checked(&child_module);
    let mut pass = analysis(&root);
    pass.work = MAX_WORK - 1;
    let called = function(&child, "identity");
    let error = pass
        .function(called, &Environment::new(), &[], called.body().span)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| child_source.slice(label.span).is_ok())
    );
    assert!(std::ptr::eq(pass.view.checker(), &root));
    assert!(pass.active.is_empty() && pass.calls.is_empty());
}

#[test]
fn callback_diagnostics_keep_foreign_types_sources_and_discovery_order() {
    let root_source = source("diagnostic-caller.rava", SIMPLE);
    let child_source = source(
        "diagnostic-child.rava",
        "def first() ret Int =\n  return 1\ndef second() ret String =\n  return \"two\"\n",
    );
    let root_module = ast::parse(&root_source).unwrap();
    let child_module = ast::parse(&child_source).unwrap();
    let root = checked(&root_module);
    let child = checked(&child_module);
    let pass = analysis(&root);
    let first = function(&child, "first");
    let second = function(&child, "second");
    let source = Expr {
        kind: Kind::List(vec![]),
        ty: Ty::Named(
            "List".into(),
            vec![Ty::Function(vec![], Box::new(Ty::Int), 0)],
        ),
        span: function(&root, "identity").body().span,
        exits: BTreeSet::new(),
    };
    let value = Value {
        local: true,
        closures: [second, first]
            .into_iter()
            .map(|function| Closure {
                function,
                captures: Environment::new(),
                generic_facts: Vec::new(),
            })
            .collect(),
        ..Value::default()
    };
    let error = pass.boundary(
        Reason::TaskResult,
        &source,
        "run tasks",
        &value,
        Some(second),
    );
    let evidence = error.explanation.as_ref().unwrap();
    evidence.validate().unwrap();
    assert!(
        evidence
            .facts
            .iter()
            .any(|fact| matches!(&fact.value, FactValue::ActualType(name) if name == "String"))
    );
    let signatures = evidence
        .facts
        .iter()
        .filter_map(|fact| match &fact.value {
            FactValue::Signature { name, result, .. } => {
                Some((name.as_str(), result.as_str(), fact.origin.unwrap()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        signatures
            .iter()
            .map(|(name, result, _)| (*name, *result))
            .collect::<Vec<_>>(),
        vec![("second", "String"), ("first", "Int")]
    );
    assert!(
        signatures
            .iter()
            .all(|(_, _, span)| child_source.slice(*span).is_ok())
    );
    assert!(
        error
            .labels
            .iter()
            .filter(|label| label.primary)
            .all(|label| root_source.slice(label.span).is_ok())
    );
}

#[test]
fn missing_function_ordinal_has_a_located_registered_failure() {
    let input = source("missing-task.rava", SIMPLE);
    let module = ast::parse(&input).unwrap();
    let checker = checked(&module);
    let at = input.span(0..0).unwrap();
    let error = TaskFunction::new(CheckedRowView::new(&checker), usize::MAX, at)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| input.slice(label.span).is_ok())
    );
}
