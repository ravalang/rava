use super::*;
use crate::elaboration::checked_rows::{RowAuthorities, check_row_with_imports, test_support::*};
use crate::package::{
    interface::admission::MAXIMUM,
    local::all_rows::{
        link::{
            LinkedRow,
            tests::{graph, with_owned_row},
        },
        schedule::RowSchedule,
    },
};

const TEMPLATE: &str = "domain App\ntype ParentOnly has\n  private stream of (Stream of (Int, StreamIssue))\npublic def identity with any T(from value of T) ret T =\n  return value\npublic def ignored with any T(from value of T) ret Int =\n  return 42\npublic def answer() ret Int =\n  return 42\n";
fn with_template(f: impl FnOnce(&Checker<'_>)) {
    let modules = modules(TEMPLATE, TEMPLATE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let originals = [prepared.original()];
    let summary = prepared.check(&originals);
    f(summary.view().checker());
}
fn ordinal(c: &Checker<'_>, name: &str) -> usize {
    c.functions
        .iter()
        .position(|function| {
            function.as_ref().is_some_and(|f| {
                f.source_origin
                    .as_ref()
                    .is_some_and(|origin| origin.declaration.name == [name])
            })
        })
        .unwrap()
}
fn candidate<'a, 'm>(
    c: &'a Checker<'m>,
    name: &str,
    argument: &Ty,
    ledger: &Ledger,
) -> Entry<'a, 'm> {
    let ordinal = ordinal(c, name);
    let f = c.functions[ordinal].as_ref().unwrap();
    let owner = &f.source_origin.as_ref().unwrap().declaration;
    let context = Context {
        checker: c,
        specialization: Some(Specialization {
            signature: &f.signature,
            owner,
            actuals: &[],
            ledger,
            state_bytes: 0,
        }),
    };
    let actuals = canonical::actuals(
        &context,
        owner,
        std::slice::from_ref(argument),
        ledger,
        f.span,
    )
    .unwrap();
    entry(
        checked_rows::CheckedRowView::new(c),
        ordinal,
        actuals,
        ledger,
        f.span,
    )
    .unwrap()
}
fn check_candidate(
    c: &Checker<'_>,
    name: &str,
    argument: &Ty,
    ledger: &Ledger,
) -> Result<(), Diagnostic> {
    let candidate = candidate(c, name, argument, ledger);
    let context = candidate.context(ledger, 0);
    let bytes = walk::state_envelope(&context, candidate.body(), ledger)?;
    check_context(&candidate.context(ledger, bytes), candidate.body())
}
#[test]
fn same_owner_concrete_identity_and_ignored_match_complete_specialized_diagnostics() {
    with_template(|c| {
        for name in ["identity", "ignored"] {
            for argument in [
                Ty::named("Stream", vec![Ty::Int, Ty::named("StreamIssue", vec![])]),
                Ty::named("ParentOnly", vec![]),
            ] {
                let f = c.functions[ordinal(c, name)].as_ref().unwrap();
                let oracle = check_specialized(
                    c,
                    f,
                    &BTreeMap::from([(f.signature.rigids[0], argument.clone())]),
                );
                let ledger = Ledger::new(4096, f.span).unwrap();
                let actual = check_candidate(c, name, &argument, &ledger);
                match (oracle, actual) {
                    (Ok(()), Ok(())) => {}
                    (Err(expected), Err(actual)) => {
                        assert_eq!(format!("{actual:?}"), format!("{expected:?}"))
                    }
                    (expected, actual) => panic!("{name}: expected {expected:?}, got {actual:?}"),
                }
            }
        }
    });
}
const CHILD: &str = "domain Child\ndef internal with any U(from value of U) ret U =\n  return value\npublic def keep with any T(from value of T) ret T =\n  return call internal(from: value)\n";
const PARENT: &str = "domain App\nimport Library.Child as Lib\ntype ParentOnly has\n  private stream of (Stream of (Int, StreamIssue))\npublic def relay(from value of ParentOnly) ret ParentOnly =\n  return call Lib.keep(from: value)\n";
fn receiving(parent: &str, child: &str, standard: &[&str]) -> Result<(), Vec<Diagnostic>> {
    let modules = graph(parent, child, None, standard);
    with_owned_row(&modules, |routes, mut imports, store, extra| {
        let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
        let before = store.metadata_bytes();
        let (module, calls) = linked.into_parts();
        let row = check_row_with_imports(
            module,
            calls,
            RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            imports,
            extra + routes.modules().metadata_bytes() + routes.metadata_bytes(),
        );
        assert_eq!(store.metadata_bytes(), before);
        row.map(|_| ())
    })
}
#[test]
fn completed_local_generic_forwarding_preserves_parent_only_private_stream_paths() {
    receiving(PARENT, CHILD, &[]).unwrap();
}
#[test]
fn completed_local_ignored_generic_refuses_at_original_child_scope() {
    let child =
        "domain Child\npublic def keep with any T(from value of T) ret Int =\n  return 42\n";
    let parent = PARENT.replace("ret ParentOnly =", "ret Int =");
    let errors = receiving(&parent, child, &[]).unwrap_err();
    assert_eq!(errors[0].code, "E_RESOURCE", "{errors:#?}");
    assert!(errors[0].labels.iter().any(|label| label.primary));
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
}
#[test]
fn completed_standard_and_local_call_graph_keeps_separate_original_owners() {
    let parent = "domain App\nimport Rava.String as Strings\nimport Library.Child as Lib\npublic def answer() ret Nat =\n  return call Lib.keep(from: call Strings.scalar count(of: \"é\"))\n";
    receiving(parent, CHILD, &["Rava.String"]).unwrap();
}
#[test]
fn concrete_instance_peak_and_work_are_exact_and_originals_survive_refusal() {
    with_template(|c| {
        let f = c.functions[ordinal(c, "identity")].as_ref().unwrap();
        let argument = Ty::named("ParentOnly", vec![]);
        let ledger = Ledger::new(4096, f.span).unwrap();
        check_candidate(c, "identity", &argument, &ledger).unwrap();
        let peak = ledger.peak();
        let pointers = c
            .functions
            .iter()
            .flatten()
            .map(std::ptr::from_ref)
            .collect::<Vec<_>>();
        let exact =
            Ledger::with_limits(MAXIMUM - peak, f.span, MAXIMUM, MAX_INFERENCE_WORK).unwrap();
        check_candidate(c, "identity", &argument, &exact).unwrap();
        let short =
            Ledger::with_limits(MAXIMUM - peak + 1, f.span, MAXIMUM, MAX_INFERENCE_WORK).unwrap();
        let refusal = check_candidate(c, "identity", &argument, &short).unwrap_err();
        assert_eq!(refusal.code, "E_LIMIT");
        assert_eq!(
            pointers,
            c.functions
                .iter()
                .flatten()
                .map(std::ptr::from_ref)
                .collect::<Vec<_>>()
        );
    });
}

#[test]
fn shared_work_exact_and_one_short_preserve_checked_originals() {
    with_template(|c| {
        let f = c.functions[ordinal(c, "identity")].as_ref().unwrap();
        let argument = Ty::named("ParentOnly", vec![]);
        let measured = Ledger::new(8192, f.span).unwrap();
        check_candidate(c, "identity", &argument, &measured).unwrap();
        let cost = measured.work();
        let owner = std::ptr::from_ref(f);
        let exact = Ledger::with_limits(8192, f.span, MAXIMUM, cost).unwrap();
        check_candidate(c, "identity", &argument, &exact).unwrap();
        assert_eq!(exact.work(), cost);
        let short = Ledger::with_limits(8192, f.span, MAXIMUM, cost - 1).unwrap();
        let error = check_candidate(c, "identity", &argument, &short).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(
            owner,
            std::ptr::from_ref(c.functions[ordinal(c, "identity")].as_ref().unwrap())
        );
    });
}
#[test]
fn formal_only_unused_templates_stay_accepted_and_corrupt_actual_arity_refuses() {
    with_template(|c| {
        let f = c.functions[ordinal(c, "ignored")].as_ref().unwrap();
        let ledger = Ledger::new(8192, f.span).unwrap();
        let store = checked_rows::store::CheckedRowStore::new(0, f.span).unwrap();
        run(c, &store, &ledger, f.span).unwrap();
        let pointer = std::ptr::from_ref(f);
        let error = entry(
            checked_rows::CheckedRowView::new(c),
            ordinal(c, "ignored"),
            Actuals {
                values: vec![],
                _buffer: ledger.ticket(0).unwrap(),
            },
            &ledger,
            f.span,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(error.labels[0].span, f.span);
        assert_eq!(
            pointer,
            std::ptr::from_ref(c.functions[ordinal(c, "ignored")].as_ref().unwrap())
        );
    });
}
#[test]
fn completed_recursive_generic_and_nongeneric_private_helper_edges_settle_once() {
    let child = "domain Child\ndef internal with any U(from value of U, flag of Bool) ret U =\n  return when flag then value otherwise call internal(from: value, flag: true)\npublic def keep with any T(from value of T) ret T =\n  return call internal(from: value, flag: false)\n";
    receiving(PARENT, child, &[]).unwrap();
    let child = "domain Child\ndef ignored with any U(from value of U) ret Int =\n  return 42\ndef internal(from value of Stream of (Int, StreamIssue)) ret Int =\n  return call ignored(from: value)\npublic def keep(from value of Stream of (Int, StreamIssue)) ret Int =\n  return call internal(from: value)\n";
    let parent = "domain App\nimport Library.Child as Lib\npublic def relay(from value of Stream of (Int, StreamIssue)) ret Int =\n  return call Lib.keep(from: value)\n";
    let errors = receiving(parent, child, &[]).unwrap_err();
    assert_eq!(errors[0].code, "E_RESOURCE", "{errors:?}");
    assert_eq!(errors[0].rule, Some("R052"));
}

#[test]
fn borrowed_resolution_admits_bytes_and_failing_cost_walks_before_legacy_inspection() {
    with_template(|c| {
        let f = c.functions[ordinal(c, "identity")].as_ref().unwrap();
        let name = "long-λ".repeat(512);
        let types = [
            Ty::named(&name, vec![Ty::Int]),
            Ty::Function(
                vec![(name.clone(), Ty::Var(usize::MAX))],
                Box::new(Ty::Bool),
                0,
            ),
        ];
        for ty in &types {
            let pointer = std::ptr::from_ref(ty);
            let measured = Ledger::new(8192, f.span).unwrap();
            let context = Context {
                checker: c,
                specialization: Some(Specialization {
                    signature: &f.signature,
                    owner: &f.source_origin.as_ref().unwrap().declaration,
                    actuals: &[],
                    ledger: &measured,
                    state_bytes: 0,
                }),
            };
            let receipt = context.admit_resolution(ty, f.span).unwrap();
            let cost = measured.work();
            assert!(cost > name.len() * 8);
            assert!(c.solver.resolution_cost(ty, 0).is_none());
            drop(receipt);
            for shortage in [0, 1] {
                let ledger = Ledger::with_limits(8192, f.span, MAXIMUM, cost - shortage).unwrap();
                let context = Context {
                    checker: c,
                    specialization: Some(Specialization {
                        signature: &f.signature,
                        owner: &f.source_origin.as_ref().unwrap().declaration,
                        actuals: &[],
                        ledger: &ledger,
                        state_bytes: 0,
                    }),
                };
                let result = context.admit_resolution(ty, f.span);
                if shortage == 0 {
                    let _receipt = result.unwrap();
                    assert!(c.solver.resolution_cost(ty, 0).is_none());
                    assert_eq!(ledger.work(), cost);
                } else {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "E_LIMIT");
                    assert_eq!(error.labels[0].span, f.span);
                    error.explanation.as_ref().unwrap().validate().unwrap();
                }
                assert_eq!(pointer, std::ptr::from_ref(ty));
            }
        }
    });
}
