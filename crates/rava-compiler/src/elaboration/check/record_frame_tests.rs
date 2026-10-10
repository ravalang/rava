use super::*;
use rava_source::{SourceLimit, SourceStore};

fn context() -> Context {
    Context {
        source_origin: None,
        depth: 1,
        binding_depths: BTreeMap::new(),
        producing: None,
        return_expectation: None,
        bindings: BTreeMap::new(),
        locals: BTreeSet::new(),
        used: BTreeSet::new(),
        generic_names: BTreeMap::new(),
        rigids: Vec::new(),
        result: Ty::Unit,
        effects: 0,
        in_guard: false,
        effects_origin: None,
        pure_context: None,
        yield_target: None,
        control_origins: BTreeMap::new(),
        repeats: Vec::new(),
        fors: Vec::new(),
    }
}

#[test]
fn record_dispatch_reserves_each_editor_expression_once() {
    let text = "type Item has\n  value of Int\ndef main() ret Item =\n  return Item {value: 42}\n";
    let source = SourceStore::default()
        .add(
            "record-budget.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let ast::Statement::Return(expression) = &module.functions[0].statements[0] else {
        panic!("return expression")
    };
    let ast::ExprKind::Record(record) = &expression.kind else {
        panic!("record expression")
    };
    let checker = Checker::new(&module).unwrap();
    let expected = Ty::Named("Item".into(), Vec::new());
    let mut ordinary = checker.clone();
    let before = ordinary.solver.work();
    ordinary
        .expr(expression, &mut context(), Some(expected.clone()))
        .unwrap();
    let ordinary_work = ordinary.solver.work() - before;

    let mut measured = checker.clone();
    measured.solver.limit_work(50_000);
    let before = measured.solver.work();
    measured
        .reserve_editor_expression(expression, &context(), Some(&expected))
        .unwrap();
    measured
        .reserve_editor_expression(&record.fields[0].value, &context(), Some(&Ty::Int))
        .unwrap();
    let reservation_work = measured.solver.work() - before;
    assert!(reservation_work > 0);

    let mut editor = checker;
    editor.solver.limit_work(50_000);
    let before = editor.solver.work();
    editor
        .expr(expression, &mut context(), Some(expected))
        .unwrap();
    assert_eq!(
        editor.solver.work() - before,
        ordinary_work + reservation_work
    );
}

#[test]
fn record_children_restore_enclosing_expectations_on_success_and_failure() {
    for value in ["42", "true"] {
        let text = format!(
            "type Inner has\n  value of Int\ntype Outer has\n  inner of Inner\ndef main() ret Outer =\n  return Outer {{inner: Inner {{value: {value}}}}}\n"
        );
        let source = SourceStore::default()
            .add(
                "record-expectations.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let module = ast::parse(&source).unwrap();
        let mut checker = Checker::new(&module).unwrap();
        let anchor = module.functions[0].result_span;
        checker.solver.expectations.push(diagnostics::Expectation {
            ty: Ty::Int,
            reason: diagnostics::ExpectationReason::Annotation("sentinel".into()),
            origin: Some(anchor),
        });
        let result = checker.check_function(0);
        if value == "42" {
            result.unwrap();
        } else {
            let diagnostic = result.unwrap_err();
            assert_eq!(diagnostic.code, "E_TYPE");
            let at = text.find("true").unwrap();
            assert_eq!(
                diagnostic
                    .labels
                    .iter()
                    .find(|l| l.primary)
                    .unwrap()
                    .span
                    .range(),
                at..at + 4
            );
        }
        assert_eq!(checker.solver.expectations.len(), 1);
        let remaining = &checker.solver.expectations[0];
        assert_eq!(remaining.ty, Ty::Int);
        assert_eq!(remaining.origin, Some(anchor));
        assert!(
            matches!(&remaining.reason, diagnostics::ExpectationReason::Annotation(name) if name == "sentinel")
        );
    }
}
