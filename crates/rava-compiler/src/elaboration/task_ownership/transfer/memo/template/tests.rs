use super::*;
use crate::elaboration::task_ownership::transfer::tests::{checked, input, local_roots};
use std::mem::align_of;

fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    (1 + (count - 1) / 5)
        * (13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment)
}
fn backing(value: &Value<'_, '_>) -> usize {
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
            .map(|(name, child)| name.capacity() + backing(child))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(backing).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                tree::<usize, Value<'_, '_>>(closure.captures.len())
                    + closure.captures.values().map(backing).sum::<usize>()
                    + closure.generic_facts.capacity() * size_of::<Value<'_, '_>>()
                    + closure.generic_facts.iter().map(backing).sum::<usize>()
            })
            .sum::<usize>()
}
fn budget(error: &Diagnostic, maximum: usize, observed: usize) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| {
                matches!(fact.value, FactValue::Budget{maximum:Some(m),observed:Some(o),..}
            if m == maximum as u64 && o == observed as u64)
            })
    );
}
fn with_local(text: &str, inspect: impl FnOnce(&Checker<'_>, usize)) {
    use crate::elaboration::checked_rows;
    use crate::package::local::all_rows::{
        link::LinkedRow,
        originals::{ParsedOriginals, RowPlans},
        routes::RowRoutes,
        schedule::RowSchedule,
        standard::test_support as support,
    };
    let context = crate::standard::StandardContext::from_root("/absent-task-template-standard");
    let modules = support::capture(support::nodes(&[], text), vec![], &context).unwrap();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let plan = &plans.plans()[0];
    let at = plan.sources()[0].source.span(0..0).unwrap();
    let store = checked_rows::store::CheckedRowStore::new(0, at).unwrap();
    let extra = modules.metadata_bytes()
        + schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes();
    let routes = RowRoutes::new(&schedule, plan, &store, &[], extra).unwrap();
    let mut imports =
        checked_rows::headers::PreparedImports::new(&routes, &store, &[], None, extra).unwrap();
    let linked = LinkedRow::new(&routes, &mut imports, extra).unwrap();
    let baseline =
        extra + store.metadata_bytes() + routes.metadata_bytes() + imports.metadata_bytes();
    let (module, calls) = linked.into_parts();
    let summary = checked_rows::check_complete_row(
        module,
        calls,
        checked_rows::RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        baseline,
    )
    .unwrap_or_else(|errors| panic!("{errors:#?}"));
    inspect(
        summary.view().checker(),
        baseline + summary.metadata_bytes(),
    );
}
#[test]
fn actual_scalar_local_cell_closure_and_ancestor_facts_match_the_full_adapter_and_receipts() {
    with_local(
        "domain App\ntype Carrier with any T has\n  payload of T\n  and entries of List of (Option of (T))\n  and holder of Cell of (Int)\n\
         def inspect with any T(from value of Carrier of (T)) ret Int requires [Task] =\n  return 0\n\
         def keep with any U(value of U) ret U =\n  return value\n",
        |checker, retained| {
            let roots = local_roots(checker);
            let function = roots[0];
            let foreign = roots[1];
            let at = function.body().span;
            let ty = &function.body().parameters[0].binding.ty;
            let formal = storage::formal(function, 0, 8192, at).unwrap();
            let other = storage::formal(foreign, 0, 8192 + formal.metadata_bytes(), at).unwrap();
            let declared = vec![formal.value().clone()];
            let declared_bytes = declared.capacity() * size_of::<Value<'_, '_>>()
                + declared.iter().map(backing).sum::<usize>();
            let baseline =
                retained + 8192 + formal.metadata_bytes() + other.metadata_bytes() + declared_bytes;
            let mut work = 0;
            let mut peak = 0;
            let template = types::type_value(
                function,
                &declared,
                ty,
                baseline,
                at,
                &mut Session {
                    work: &mut work,
                    peak: &mut peak,
                },
            )
            .unwrap();
            assert!(template.value().fields["holder"].local);
            assert!(!template.value().fields["payload"].formals.empty());
            let complex = Value {
                cells: BTreeSet::from([CellSite {
                    allocation: site(at),
                    calls: vec![site(at)],
                    owner: 0,
                    context: None,
                }]),
                fields: BTreeMap::from([(
                    "inner-λ".into(),
                    Value {
                        local: true,
                        ..Value::default()
                    },
                )]),
                items: vec![other.value().clone()],
                closures: vec![Closure {
                    function: foreign,
                    captures: Environment::from([(
                        foreign.body().parameters[0].binding.id,
                        other.value().clone(),
                    )]),
                    generic_facts: vec![Value {
                        local: true,
                        ..Value::default()
                    }],
                }],
                ..Value::default()
            };
            for actual in [
                Value::default(),
                Value {
                    local: true,
                    ..Value::default()
                },
                complex,
            ] {
                let incoming = vec![actual];
                let raw_bytes = incoming.capacity() * size_of::<Value<'_, '_>>()
                    + incoming.iter().map(backing).sum::<usize>();
                let retained = baseline + template.metadata_bytes() + raw_bytes;
                let admitted = storage::generic_facts(&incoming, retained, at).unwrap();
                let retained = retained + admitted.metadata_bytes();
                let mut work = 0;
                let mut peak = 0;
                let expected = types::type_value(
                    function,
                    admitted.value(),
                    ty,
                    retained,
                    at,
                    &mut Session {
                        work: &mut work,
                        peak: &mut peak,
                    },
                )
                .unwrap();
                let mut work = 0;
                let mut peak = 0;
                let actual = instantiate(
                    function,
                    template.value(),
                    admitted.value(),
                    retained + expected.metadata_bytes(),
                    at,
                    &mut Session {
                        work: &mut work,
                        peak: &mut peak,
                    },
                )
                .unwrap();
                assert!(*actual.value() == *expected.value());
                assert_eq!(
                    actual.metadata_bytes(),
                    size_of::<AdmittedTask<Value<'_, '_>>>() + backing(actual.value())
                );
                assert!(actual.value().fields["holder"].local);
                if admitted.value()[0].empty() {
                    assert!(!actual.value().fields.contains_key("payload"));
                    assert!(!actual.value().fields.contains_key("entries"));
                } else {
                    assert!(actual.value().fields["payload"] == admitted.value()[0]);
                }
            }
        },
    );
}

#[test]
fn foreign_multiple_mixed_and_corrupt_template_atoms_refuse_without_changing_inputs() {
    let source = input(
        "def first with any T(value of T) ret T requires [Task] =\n  return value\n\
         def second with any U(value of U) ret U =\n  return value\n",
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let own = storage::formal(roots[0], 0, 8192, at).unwrap();
    let foreign = storage::formal(roots[1], 0, 8192 + own.metadata_bytes(), at).unwrap();
    let mut corrupt = own.value().clone();
    corrupt.formals.encounter[0].rigid = usize::MAX;
    let mut multiple = own.value().clone();
    multiple
        .formals
        .encounter
        .push(foreign.value().formals.encounter[0]);
    multiple
        .formals
        .membership
        .insert(foreign.value().formals.encounter[0].key());
    let mut mixed = own.value().clone();
    mixed.local = true;
    let mut membership = own.value().clone();
    membership.formals.membership.clear();
    let incoming = vec![Value {
        local: true,
        ..Value::default()
    }];
    for template in [
        foreign.value().clone(),
        corrupt,
        multiple,
        mixed,
        membership,
    ] {
        let pointer = std::ptr::from_ref(&template);
        let owner = template.formals.encounter.as_ptr();
        let before = backing(&template);
        let mut work = 0;
        let mut peak = 0;
        let error = instantiate(
            roots[0],
            &template,
            &incoming,
            8192 + own.metadata_bytes() + foreign.metadata_bytes() + before,
            at,
            &mut Session {
                work: &mut work,
                peak: &mut peak,
            },
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(std::ptr::from_ref(&template), pointer);
        assert_eq!(template.formals.encounter.as_ptr(), owner);
        assert_eq!(backing(&template), before);
        assert!(incoming[0].local);
        assert!(
            error
                .labels
                .iter()
                .all(|label| source.slice(label.span).is_ok())
        );
    }
    for incoming in [vec![], vec![Value::default(), Value::default()]] {
        let mut work = 0;
        let mut peak = 0;
        let error = instantiate(
            roots[0],
            own.value(),
            &incoming,
            8192 + own.metadata_bytes(),
            at,
            &mut Session {
                work: &mut work,
                peak: &mut peak,
            },
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
    }
}
#[test]
fn substitution_work_and_nonzero_complete_peak_are_exact_and_one_short() {
    let source =
        input("def identity with any T(value of T) ret T requires [Task] =\n  return value\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let template = storage::formal(roots[0], 0, 8192, at).unwrap();
    let input = vec![Value {
        fields: BTreeMap::from([(
            "payload-λ".into(),
            Value {
                local: true,
                ..Value::default()
            },
        )]),
        ..Value::default()
    }];
    let input = storage::generic_facts(&input, 8192 + template.metadata_bytes(), at).unwrap();
    let retained = 8192 + template.metadata_bytes() + input.metadata_bytes();
    let owner = std::ptr::from_ref(template.value());
    let actual_owner = input.value().as_ptr();
    let mut work = 0;
    let mut peak = 0;
    let measured = instantiate(
        roots[0],
        template.value(),
        input.value(),
        retained,
        at,
        &mut Session {
            work: &mut work,
            peak: &mut peak,
        },
    )
    .unwrap();
    assert!(measured.value().fields["payload-λ"].local);
    assert_eq!(
        measured.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(measured.value())
    );
    let cost = work;
    let delta = peak - retained;
    assert!(delta > 0);
    for short in [0, 1] {
        let mut work = MAX_WORK - cost + short;
        let mut peak = 0;
        let result = instantiate(
            roots[0],
            template.value(),
            input.value(),
            retained,
            at,
            &mut Session {
                work: &mut work,
                peak: &mut peak,
            },
        );
        assert_eq!(work, MAX_WORK + short);
        if short == 0 {
            result.unwrap();
        } else {
            budget(&result.err().unwrap(), MAX_WORK, MAX_WORK + 1);
        }
        assert_eq!(owner, std::ptr::from_ref(template.value()));
        assert_eq!(actual_owner, input.value().as_ptr());
    }
    for short in [0, 1] {
        let mut work = 0;
        let mut peak = 0;
        let result = instantiate(
            roots[0],
            template.value(),
            input.value(),
            MAXIMUM - delta + short,
            at,
            &mut Session {
                work: &mut work,
                peak: &mut peak,
            },
        );
        if short == 0 {
            result.unwrap();
            assert_eq!(peak, MAXIMUM);
        } else {
            budget(&result.err().unwrap(), MAXIMUM, MAXIMUM + 1);
        }
        assert_eq!(owner, std::ptr::from_ref(template.value()));
        assert_eq!(actual_owner, input.value().as_ptr());
    }
}

#[test]
fn substituted_value_depth_includes_the_template_path_and_preserves_original_owners() {
    let source =
        input("def identity with any T(value of T) ret T requires [Task] =\n  return value\n");
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let formal = storage::formal(roots[0], 0, 8192, at).unwrap();
    let template = Value {
        items: vec![formal.value().clone()],
        ..Value::default()
    };
    for depth in [127, 128] {
        let mut value = Value {
            local: true,
            ..Value::default()
        };
        for _ in 0..depth {
            value = Value {
                items: vec![value],
                ..Value::default()
            };
        }
        let input = vec![value];
        let retained = 8192
            + formal.metadata_bytes()
            + backing(&template)
            + input.capacity() * size_of::<Value<'_, '_>>()
            + input.iter().map(backing).sum::<usize>();
        let input = storage::generic_facts(&input, retained, at).unwrap();
        let incoming = input.value().as_ptr();
        let prior = backing(&template);
        let mut work = 0;
        let mut peak = 0;
        let result = instantiate(
            roots[0],
            &template,
            input.value(),
            retained + input.metadata_bytes(),
            at,
            &mut Session {
                work: &mut work,
                peak: &mut peak,
            },
        );
        if depth == 127 {
            let result = result.unwrap();
            assert!(result.value().contains_local());
        } else {
            let error = result.err().unwrap();
            budget(&error, 128, 129);
            assert!(
                error
                    .labels
                    .iter()
                    .all(|label| source.slice(label.span).is_ok())
            );
        }
        assert_eq!(backing(&template), prior);
        assert_eq!(input.value().as_ptr(), incoming);
    }
}
