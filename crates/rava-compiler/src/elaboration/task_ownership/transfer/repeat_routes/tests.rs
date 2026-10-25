//! The ordinary continuation engine and independent synchronous rounds are the oracles.
use super::super::*;
use crate::elaboration::task_ownership::storage::shared::Session;
use crate::elaboration::task_ownership::transfer::tests::{input, local_roots};
use std::mem::align_of;

const TYPES: &str = "alias JobResult to Outcome of Int because String\nalias Job to Function () ret (JobResult) requires [State]\n";
const GENERICS: &str = "def first with any T(value of T) ret T =\n  return value\ndef second with any T(value of T) ret T =\n  return value\n";

fn checked<'a>(source: &rava_source::SourceSnapshot, module: &'a ast::Module) -> Checker<'a> {
    use crate::standard_intrinsics::{Calls, DeclarationOrigin};
    use rava_source::identity::{ModuleIdentity, SymbolKind};
    let original = crate::source_ownership::collect(
        std::sync::Arc::new(source.clone()),
        module,
        ModuleIdentity::Standalone { domain: None },
    );
    let mut calls = Calls::default();
    for declaration in &original.declarations {
        let key = &declaration.key;
        if key.name.len() != 1 {
            continue;
        }
        let category = match key.kind {
            SymbolKind::Function | SymbolKind::Constant => "value",
            SymbolKind::Rule => "rule",
            SymbolKind::Noun => "noun",
            SymbolKind::Members => "members",
            _ => "type",
        };
        let origin = DeclarationOrigin {
            key: key.clone(),
            public: module
                .public
                .contains(&format!("{category}:{}", key.name[0])),
        };
        if matches!(
            key.kind,
            SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias
        ) {
            calls.declarations.insert(key.name[0].clone(), origin);
        } else {
            calls
                .symbols
                .insert((key.kind, key.name[0].clone()), origin);
        }
    }
    calls.source_ownership = Some(Ok(crate::source_ownership::check(vec![original]).unwrap()));
    let mut checker = Checker::with_standard(module, false, None, &calls).unwrap();
    checker.check_source_bodies().unwrap();
    assert!(checker.diagnostics.is_empty());
    checker
}

fn program(routes: &[usize], next_first: bool) -> String {
    let fields = (0..routes.len())
        .map(|index| {
            format!(
                "  {}slot{index} of Job\n",
                if index == 0 { "" } else { "and " }
            )
        })
        .collect::<String>();
    let record = routes
        .iter()
        .enumerate()
        .map(|(destination, source)| format!("slot{destination}:state.slot{source}"))
        .collect::<Vec<_>>()
        .join(",");
    let next = format!("next with Routes {{{record},step:state.step+1}}");
    let finish = "finish with state.slot0";
    let (first, last) = if next_first {
        (next.as_str(), finish)
    } else {
        (finish, next.as_str())
    };
    format!(
        "# rota ação😸\n{TYPES}type Routes has\n{fields}  and step of Int\ndef main(initial of Routes) ret Job requires [Task] =\n  return repeat with state be initial\n    when state.step\n      is 1 then\n        {first}\n      otherwise\n        {last}\n{GENERICS}"
    )
    .replace('\n', "\r\n")
}

fn expression<'a, 'm>(root: TaskFunction<'a, 'm>) -> &'a Expr {
    let Statement::Return(expression) = &root.body().body[0] else {
        panic!("return Repeat fixture")
    };
    assert!(matches!(expression.kind, Kind::Repeat { .. }));
    expression
}

fn begin<'roots, 'a, 'm>(
    roots: &'roots [TaskFunction<'a, 'm>],
    retained: usize,
    at: Span,
) -> Transfer<'roots, 'a, 'm, 'a> {
    let baseline = 8192 + retained;
    let fixed = fixed_workspace();
    let worklist = TaskWorklist::new(baseline + fixed, at).unwrap();
    let arena = TransferScratch::new(baseline + fixed + worklist.metadata_bytes(), at).unwrap();
    let mut pass = Transfer {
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
    };
    pass.seed(at).unwrap();
    let scratch = pass.scratch();
    let key = pass.worklist.next(scratch, at).unwrap().unwrap();
    assert!(pass.worklist.view(key).unwrap().function() == roots[0]);
    pass.key = Some(key);
    pass.function = Some(roots[0]);
    let scratch = pass.scratch();
    let generics = pass
        .worklist
        .copy_incoming_generics(key, scratch, at)
        .unwrap();
    pass.generic = Some(pass.adopt_generics(generics, at).unwrap());
    pass
}

// Independent pinned B=6 backing inventory, plus actual String/Vec capacities.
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
fn retained(value: &Value<'_, '_>) -> usize {
    3 * (size_of::<Value<'_, '_>>() + backing(value))
}
fn exact(left: &Value<'_, '_>, right: &Value<'_, '_>, at: Span) {
    let mut work = 0;
    let mut peak = 0;
    let answer = Session {
        work: &mut work,
        peak: &mut peak,
    }
    .exact_value(left, right, 8192 + backing(left) + backing(right), at)
    .unwrap();
    assert!(*answer.value(), "ordered Value facts differ");
}

fn head<'a, 'm>(width: usize, roots: &[TaskFunction<'a, 'm>]) -> Value<'a, 'm> {
    let mut head = Value {
        fields: (0..width)
            .map(|index| {
                (
                    format!("slot{index}"),
                    Value {
                        fields: BTreeMap::from([(
                            format!("source-{index}-λ"),
                            Value {
                                local: index == width - 1,
                                items: vec![Value {
                                    local: index == width - 1,
                                    ..Value::default()
                                }],
                                ..Value::default()
                            },
                        )]),
                        closures: vec![Closure {
                            function: roots[1],
                            captures: Environment::new(),
                            generic_facts: Vec::new(),
                        }],
                        ..Value::default()
                    },
                )
            })
            .collect(),
        ..Value::default()
    };
    head.prune();
    head
}

fn initial<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    head: &Value<'a, 'm>,
    repeated: bool,
    at: Span,
) -> Outcome {
    let external = pass.external();
    let value = pass
        .arena
        .insert_value(head, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    let environment = Environment::from([
        (pass.roots[0].body().parameters[0].binding.id, head.clone()),
        (
            99_999,
            Value {
                fields: BTreeMap::from([(
                    "lexical-ação".into(),
                    Value {
                        local: true,
                        ..Value::default()
                    },
                )]),
                ..Value::default()
            },
        ),
    ]);
    let external = pass.external();
    let environment = pass
        .arena
        .insert_environment(
            &environment,
            external,
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
    let cells = CellStore::from([(
        CellSite {
            allocation: site(at),
            calls: vec![site(at)],
            owner: 0,
            context: pass.key,
        },
        CellState {
            contents: head.fields["slot0"].clone(),
            multiple: true,
        },
    )]);
    let external = pass.external();
    let cells = pass
        .arena
        .insert_store(&cells, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    Outcome {
        exit: Exit::Local,
        value,
        state: State {
            environment,
            cells,
            repeated,
        },
    }
}

fn full_flow(
    routed: &Transfer<'_, '_, '_, '_>,
    actual: &Flow,
    ordinary: &Transfer<'_, '_, '_, '_>,
    expected: &Flow,
    at: Span,
) {
    assert_eq!(actual.outcomes.len(), expected.outcomes.len());
    let retained = routed.all_live() + ordinary.all_live();
    let mut work = 0;
    let mut peak = 0;
    let mut session = Session {
        work: &mut work,
        peak: &mut peak,
    };
    for (actual, expected) in actual.outcomes.iter().zip(&expected.outcomes) {
        assert_eq!(actual.exit, expected.exit);
        assert_eq!(actual.state.repeated, expected.state.repeated);
        assert!(
            *session
                .exact_value(
                    routed.arena.value(actual.value, at).unwrap(),
                    ordinary.arena.value(expected.value, at).unwrap(),
                    retained,
                    at,
                )
                .unwrap()
                .value()
        );
        assert!(
            *session
                .exact_environment(
                    routed
                        .arena
                        .environment(actual.state.environment, at)
                        .unwrap(),
                    ordinary
                        .arena
                        .environment(expected.state.environment, at)
                        .unwrap(),
                    retained,
                    at,
                )
                .unwrap()
                .value()
        );
        assert!(
            *session
                .exact_store(
                    routed.arena.store(actual.state.cells, at).unwrap(),
                    ordinary.arena.store(expected.state.cells, at).unwrap(),
                    retained,
                    at,
                )
                .unwrap()
                .value()
        );
    }
}

fn ordinary_finish<'a, 'm>(initial: &Value<'a, 'm>, routes: &[usize]) -> (Value<'a, 'm>, usize) {
    let mut head = initial.clone();
    head.prune();
    let mut finished = Value::default();
    for round in 1..=2 * routes.len() + 2 {
        // Every source and Finish reads this round's unchanged head.
        finished.join(head.field("slot0"));
        let mut next = Value {
            fields: routes
                .iter()
                .enumerate()
                .map(|(destination, source)| {
                    (
                        format!("slot{destination}"),
                        head.field(&format!("slot{source}")),
                    )
                })
                .chain([("step".into(), Value::default())])
                .collect(),
            ..Value::default()
        };
        next.prune();
        let old = head.clone();
        head.join(next);
        if head == old {
            return (finished, round);
        }
    }
    panic!("finite route fixture did not settle")
}

#[test]
fn small_widths_and_both_arm_orders_match_complete_ordinary_flows() {
    for width in [2, 3, 5] {
        let routes: Vec<_> = (0..width).map(|index| (index + 1).min(width - 1)).collect();
        for next_first in [false, true] {
            let source = input(&program(&routes, next_first));
            let module = ast::parse(&source).unwrap();
            let checker = checked(&source, &module);
            let roots = local_roots(&checker);
            let expression = expression(roots[0]);
            let at = expression.span;
            let head = head(width, &roots);
            let mut routed = begin(&roots, retained(&head), at);
            let mut ordinary = begin(&roots, retained(&head), at);
            ordinary.ordinary_repeats = true;
            let routed_input = initial(&mut routed, &head, true, at);
            let ordinary_input = initial(&mut ordinary, &head, true, at);
            let live = routed.all_live();
            let order = routed
                .worklist
                .storage_session()
                .record_routing(expression, 2, &head, live, at)
                .unwrap();
            assert!(order.value().is_some());
            drop(order);
            let routed_flow = routed
                .execute(&roots[0].body().body, routed_input.state, at)
                .unwrap();
            let ordinary_flow = ordinary
                .execute(&roots[0].body().body, ordinary_input.state, at)
                .unwrap();
            full_flow(&routed, &routed_flow, &ordinary, &ordinary_flow, at);
            assert_eq!(routed_flow.outcomes[0].exit, Exit::Return);
            let (finished, rounds) = ordinary_finish(&head, &routes);
            assert_eq!(rounds, width);
            exact(
                routed
                    .arena
                    .value(routed_flow.outcomes[0].value, at)
                    .unwrap(),
                &finished,
                at,
            );
            assert!(routed.worklist.work() <= MAX_WORK);
        }
    }
}

#[test]
fn cycle_fanout_closures_and_ordered_formals_keep_the_last_finish_frontier() {
    for routes in [vec![1, 0], vec![1, 1]] {
        for next_first in [false, true] {
            let source = input(&program(&routes, next_first));
            let module = ast::parse(&source).unwrap();
            let checker = checked(&source, &module);
            let roots = local_roots(&checker);
            let expression = expression(roots[0]);
            let at = expression.span;
            let atoms: Vec<_> = roots[1..]
                .iter()
                .map(|function| FormalGeneric {
                    function: *function,
                    ordinal: 0,
                    rigid: function.body().signature.rigids[0],
                })
                .collect();
            let mut head = head(routes.len(), &roots);
            for (index, field) in head.fields.values_mut().enumerate() {
                let mut encounter = atoms.clone();
                if index % 2 == 1 {
                    encounter.reverse();
                }
                let formals = FormalSet {
                    membership: encounter.iter().map(|atom| atom.key()).collect(),
                    encounter,
                };
                *field = Value {
                    formals: formals.clone(),
                    closures: vec![Closure {
                        function: roots[1 + index % 2],
                        captures: Environment::from([(
                            50 + index,
                            Value {
                                local: index == routes.len() - 1,
                                ..Value::default()
                            },
                        )]),
                        generic_facts: vec![
                            Value::default(),
                            Value {
                                formals,
                                ..Value::default()
                            },
                        ],
                    }],
                    items: vec![Value {
                        fields: BTreeMap::from([(
                            format!("item-{index}"),
                            Value {
                                local: true,
                                ..Value::default()
                            },
                        )]),
                        ..Value::default()
                    }],
                    ..Value::default()
                };
            }
            assert!(head.fields["slot0"].closures[0].captures[&50].empty());
            assert_eq!(head.fields["slot0"].closures[0].captures.len(), 1);
            // The ordinary Repeat frame prunes the initial owner before its
            // routed hook. Remove the empty capture while preserving authored
            // empty generic ordinals before calling that hook directly.
            head.prune();
            assert!(head.fields["slot0"].closures[0].captures.is_empty());
            assert!(head.fields["slot1"].closures[0].captures[&51].local);
            for field in head.fields.values() {
                assert_eq!(field.closures[0].generic_facts.len(), 2);
                assert!(field.closures[0].generic_facts[0].empty());
                assert_eq!(
                    field.closures[0].generic_facts[1].formals.encounter.len(),
                    2
                );
            }
            let (finished, rounds) = ordinary_finish(&head, &routes);
            assert!(rounds >= 2);
            let mut pass = begin(&roots, retained(&head) + backing(&finished), at);
            let input = initial(&mut pass, &head, false, at);
            let flow = pass.routed_repeat(expression, 2, &input).unwrap().unwrap();
            assert_eq!(flow.outcomes.len(), 1);
            assert_eq!(flow.outcomes[0].exit, Exit::Local);
            assert!(!flow.outcomes[0].state.repeated);
            exact(
                pass.arena.value(flow.outcomes[0].value, at).unwrap(),
                &finished,
                at,
            );
            assert!(
                pass.arena
                    .value(flow.outcomes[0].value, at)
                    .unwrap()
                    .formals
                    .encounter[0]
                    == atoms[0]
            );
            let mut ordinary = begin(&roots, retained(&head) + backing(&finished), at);
            ordinary.ordinary_repeats = true;
            let ordinary_input = initial(&mut ordinary, &head, false, at);
            let expected = ordinary
                .execute(&roots[0].body().body, ordinary_input.state, at)
                .unwrap();
            let mut actual = flow;
            actual.outcomes[0].exit = Exit::Return;
            full_flow(&pass, &actual, &ordinary, &expected, at);
        }
    }
}

#[test]
fn scalar_next_fields_preserve_old_meaningful_head_facts() {
    let routes = [1, 1];
    let source = input(&program(&routes, false).replace("when state.step", "when 0"));
    let module = ast::parse(&source).unwrap();
    let checker = checked(&source, &module);
    let roots = local_roots(&checker);
    let expression = expression(roots[0]);
    let at = expression.span;
    let mut head = head(2, &roots);
    head.fields.insert(
        "step".into(),
        Value {
            local: true,
            ..Value::default()
        },
    );
    let mut routed = begin(&roots, retained(&head), at);
    let mut ordinary = begin(&roots, retained(&head), at);
    ordinary.ordinary_repeats = true;
    let routed_input = initial(&mut routed, &head, false, at);
    let ordinary_input = initial(&mut ordinary, &head, false, at);
    let live = routed.all_live();
    let order = routed
        .worklist
        .storage_session()
        .record_routing(expression, 2, &head, live, at)
        .unwrap();
    assert!(order.value().is_some());
    drop(order);
    let actual = routed
        .execute(&roots[0].body().body, routed_input.state, at)
        .unwrap();
    let expected = ordinary
        .execute(&roots[0].body().body, ordinary_input.state, at)
        .unwrap();
    full_flow(&routed, &actual, &ordinary, &expected, at);
    let lexical = routed
        .arena
        .environment(actual.outcomes[0].state.environment, at)
        .unwrap();
    assert!(lexical[&roots[0].body().parameters[0].binding.id].fields["step"].local);
}

#[test]
fn returned_facts_and_state_remain_owned_after_initial_cleanup() {
    let routes = [1, 2, 2];
    let source = input(&program(&routes, true));
    let module = ast::parse(&source).unwrap();
    let checker = checked(&source, &module);
    let roots = local_roots(&checker);
    let expression = expression(roots[0]);
    let at = expression.span;
    let head = head(3, &roots);
    let (finished, _) = ordinary_finish(&head, &routes);
    for repeated in [false, true] {
        let mut pass = begin(&roots, retained(&head) + backing(&finished), at);
        let input = initial(&mut pass, &head, repeated, at);
        let ids = (input.value, input.state.environment, input.state.cells);
        let original = pass.arena.value(input.value, at).unwrap().fields["slot0"]
            .closures
            .as_ptr();
        let flow = pass.routed_repeat(expression, 2, &input).unwrap().unwrap();
        assert_eq!(
            original,
            pass.arena.value(input.value, at).unwrap().fields["slot0"]
                .closures
                .as_ptr()
        );
        exact(pass.arena.value(input.value, at).unwrap(), &head, at);
        let output = &flow.outcomes[0];
        assert!(output.value != ids.0);
        assert!(output.state.environment != ids.1);
        assert!(output.state.cells != ids.2);
        assert_eq!(output.state.repeated, repeated);
        pass.drop_outcome(input, at).unwrap();
        let output = &flow.outcomes[0];
        exact(pass.arena.value(output.value, at).unwrap(), &finished, at);
        assert!(
            pass.arena
                .environment(output.state.environment, at)
                .unwrap()
                .contains_key(&99_999)
        );
        assert_eq!(pass.arena.store(output.state.cells, at).unwrap().len(), 1);
    }
}

fn arms_mut(expression: &mut Expr) -> &mut Vec<Arm> {
    let Kind::Repeat { body, .. } = &mut expression.kind else {
        panic!("Repeat")
    };
    let Statement::Perform(expression) = &mut body[0] else {
        panic!("Match statement")
    };
    let Kind::Match { arms, .. } = &mut expression.kind else {
        panic!("Match")
    };
    arms
}
fn next_mut(expression: &mut Expr) -> &mut Expr {
    arms_mut(expression)
        .iter_mut()
        .find_map(|arm| match &mut arm.body[0] {
            Statement::Exit {
                kind: ast::LoopExit::Next,
                value: Some(value),
                ..
            } => Some(value),
            _ => None,
        })
        .unwrap()
}
fn validate(error: &Diagnostic, source: &rava_source::SourceSnapshot) {
    assert_eq!(error.rule, Some("R058"));
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}

#[test]
fn guards_constructs_short_circuit_and_extra_statements_use_ordinary_fallback() {
    let source = input(&program(&[1, 1], false));
    let module = ast::parse(&source).unwrap();
    let checker = checked(&source, &module);
    let roots = local_roots(&checker);
    let original = expression(roots[0]);
    let at = original.span;
    let head = head(2, &roots);
    for variant in 0..4 {
        let mut expression = original.clone();
        match variant {
            0 => {
                arms_mut(&mut expression)[0].guard = Some(Expr {
                    ty: Ty::Bool,
                    kind: Kind::Literal(ast::ExprKind::Bool(true)),
                    span: at,
                    exits: local(),
                })
            }
            1 => {
                let next = next_mut(&mut expression);
                let payload = next.clone();
                next.kind = Kind::Construct {
                    case: 0,
                    payload: Some(Box::new(payload)),
                };
            }
            2 => {
                let next = next_mut(&mut expression);
                let Kind::Record(fields) = &mut next.kind else {
                    panic!("Record")
                };
                let (_, step) = fields.last_mut().unwrap();
                let literal = Expr {
                    ty: Ty::Bool,
                    kind: Kind::Literal(ast::ExprKind::Bool(true)),
                    span: step.span,
                    exits: local(),
                };
                step.kind = Kind::Binary(
                    ast::Binary::And,
                    Box::new(literal.clone()),
                    Box::new(literal),
                );
            }
            _ => {
                let arm = &mut arms_mut(&mut expression)[1];
                let before = arm.body[0].clone();
                arm.body.insert(0, before);
            }
        }
        let mut pass = begin(&roots, retained(&head), at);
        let input = initial(&mut pass, &head, false, at);
        let dynamic = pass.dynamic;
        let metadata = pass.arena.metadata_bytes();
        assert!(
            pass.routed_repeat(&expression, 513, &input)
                .unwrap()
                .is_none(),
            "unsupported shape {variant}"
        );
        assert_eq!(pass.dynamic, dynamic);
        assert_eq!(pass.arena.metadata_bytes(), metadata);
        exact(pass.arena.value(input.value, at).unwrap(), &head, at);
    }
}

#[test]
fn missing_or_empty_routes_and_root_formals_fall_back_before_execution_guards() {
    let source = input(&program(&[1, 1], false));
    let module = ast::parse(&source).unwrap();
    let checker = checked(&source, &module);
    let roots = local_roots(&checker);
    let expression = expression(roots[0]);
    let at = expression.span;
    for variant in 0..4 {
        let mut head = head(2, &roots);
        match variant {
            0 => {
                head.fields.remove("slot1");
            }
            1 => {
                head.fields.insert("slot1".into(), Value::default());
            }
            2 => {
                head.fields.remove("slot0");
            }
            _ => {
                let atom = FormalGeneric {
                    function: roots[1],
                    ordinal: 0,
                    rigid: roots[1].body().signature.rigids[0],
                };
                head.formals = FormalSet {
                    membership: BTreeSet::from([atom.key()]),
                    encounter: vec![atom],
                };
            }
        }
        let mut pass = begin(&roots, retained(&head), at);
        // State-store padding is independent of the absent Finish field.
        let mut input_head = head.clone();
        input_head
            .fields
            .entry("slot0".into())
            .or_insert_with(|| Value {
                local: true,
                ..Value::default()
            });
        let mut input = initial(&mut pass, &input_head, false, at);
        if variant == 2 {
            pass.remove(input.value, at).unwrap();
            let external = pass.external();
            input.value = pass
                .arena
                .insert_value(&head, external, at, &mut pass.worklist.storage_session())
                .unwrap();
        }
        let dynamic = pass.dynamic;
        let metadata = pass.arena.metadata_bytes();
        assert!(
            pass.routed_repeat(expression, 513, &input)
                .unwrap()
                .is_none(),
            "unsupported input {variant}"
        );
        assert_eq!(pass.dynamic, dynamic);
        assert_eq!(pass.arena.metadata_bytes(), metadata);
        exact(pass.arena.value(input.value, at).unwrap(), &head, at);
    }
}

fn dimensions(value: &Value<'_, '_>) -> (usize, usize, usize) {
    let mut nodes = 1;
    let mut sites = value.cells.len();
    let mut height = 0;
    for child in value.fields.values().chain(&value.items).chain(
        value
            .closures
            .iter()
            .flat_map(|closure| closure.captures.values().chain(&closure.generic_facts)),
    ) {
        let (child_nodes, child_sites, child_height) = dimensions(child);
        nodes += child_nodes;
        sites += child_sites;
        height = height.max(child_height + 1);
    }
    (nodes, sites, height)
}

#[test]
fn every_cycle_round_reads_one_old_head_despite_equal_shape_dimensions() {
    let routes = [1, 2, 0];
    for next_first in [false, true] {
        for discriminator in 0..5 {
            let source = input(&program(&routes, next_first));
            let module = ast::parse(&source).unwrap();
            let checker = checked(&source, &module);
            let roots = local_roots(&checker);
            let expression = expression(roots[0]);
            let at = expression.span;
            let atoms: Vec<_> = roots[1..]
                .iter()
                .map(|function| FormalGeneric {
                    function: *function,
                    ordinal: 0,
                    rigid: function.body().signature.rigids[0],
                })
                .collect();
            let mut head = head(routes.len(), &roots);
            for (index, value) in head.fields.values_mut().enumerate() {
                let mut encounter = atoms.clone();
                if index % 2 == 1 {
                    encounter.reverse();
                }
                let formals = FormalSet {
                    membership: encounter.iter().map(|atom| atom.key()).collect(),
                    encounter,
                };
                let cell = CellSite {
                    allocation: site(at),
                    calls: vec![site(at)],
                    owner: index,
                    context: None,
                };
                let closure = Closure {
                    function: roots[1 + usize::from(discriminator == 2) * (index % 2)],
                    captures: Environment::new(),
                    generic_facts: Vec::new(),
                };
                *value = match discriminator {
                    0 => Value {
                        local: index == 2,
                        closures: vec![closure],
                        ..Value::default()
                    },
                    1 => Value {
                        cells: BTreeSet::from([cell]),
                        ..Value::default()
                    },
                    2 => Value {
                        closures: vec![closure],
                        ..Value::default()
                    },
                    3 => Value {
                        local: index == 2,
                        formals,
                        ..Value::default()
                    },
                    _ => Value {
                        items: vec![Value {
                            cells: BTreeSet::from([cell]),
                            ..Value::default()
                        }],
                        ..Value::default()
                    },
                };
            }
            let shape: Vec<_> = head.fields.values().map(dimensions).collect();
            assert!(shape.windows(2).all(|pair| pair[0] == pair[1]));
            let mut expected = head.clone();
            let mut finished = Value::default();
            let mut pass = begin(&roots, 8 * retained(&head), at);
            let input = initial(&mut pass, &head, false, at);
            let live = pass.all_live();
            let order = pass
                .worklist
                .storage_session()
                .record_routing(expression, 2, &head, live, at)
                .unwrap();
            let order_bytes = order.metadata_bytes();
            pass.reserve(order_bytes, at).unwrap();
            let external = pass.external();
            let working = pass
                .arena
                .begin_record_routes(
                    input.value,
                    order.value().as_ref().unwrap(),
                    external,
                    at,
                    &mut pass.worklist.storage_session(),
                )
                .unwrap();
            let working_bytes = working.metadata_bytes();
            pass.reserve(working_bytes, at).unwrap();
            let mut working = Some(working);
            let mut rounds = 0;
            loop {
                rounds += 1;
                assert!(rounds <= 5);
                finished.join(expected.field("slot0"));
                let mut next = Value {
                    fields: routes
                        .iter()
                        .enumerate()
                        .map(|(destination, source)| {
                            (
                                format!("slot{destination}"),
                                expected.field(&format!("slot{source}")),
                            )
                        })
                        .collect(),
                    ..Value::default()
                };
                next.prune();
                let previous = expected.clone();
                expected.join(next);
                let grew = expected != previous;
                let external = pass.external();
                assert_eq!(
                    pass.arena
                        .route_record_round(
                            working.as_mut().unwrap(),
                            external,
                            &mut pass.worklist.storage_session()
                        )
                        .unwrap(),
                    grew
                );
                exact(
                    pass.arena
                        .routing_value(working.as_ref().unwrap().value(), at)
                        .unwrap(),
                    &expected,
                    at,
                );
                exact(
                    pass.arena
                        .routing_finished(working.as_ref().unwrap().value(), at)
                        .unwrap()
                        .unwrap(),
                    &finished,
                    at,
                );
                exact(pass.arena.value(input.value, at).unwrap(), &head, at);
                if !grew {
                    break;
                }
            }
            assert_eq!(rounds, 3);
            let external = pass.external();
            let output = pass
                .arena
                .complete_record_routes(
                    &mut working,
                    external,
                    at,
                    &mut pass.worklist.storage_session(),
                )
                .unwrap();
            assert!(working.is_none());
            pass.release(working_bytes);
            drop(order);
            pass.release(order_bytes);
            pass.drop_outcome(input, at).unwrap();
            exact(pass.arena.value(output, at).unwrap(), &finished, at);
        }
    }
}

// Start the existing ordinary Frame engine at a chosen checked expression depth.
fn ordinary_expression<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    expression: &'a Expr,
    state: State,
    depth: usize,
) -> Result<Flow, Diagnostic> {
    let at = expression.span;
    let mut frames = Vec::new();
    pass.grow(&mut frames, at)?;
    frames.push(Frame::new(Node::Expr(expression), state, depth));
    let mut completed = None;
    let result = (|| {
        while let Some(frame) = frames.pop() {
            let span = frame.node.span();
            pass.charge(2, span)?;
            if frame.depth > 512 {
                return Err(type_diagnostics::limit(
                    "task checked IR levels",
                    512,
                    frame.depth,
                    "R058",
                    span,
                ));
            }
            let step = match frame.node {
                Node::Body(body, _) => pass.body(frame, body, completed.take())?,
                Node::Statement(statement) => pass.statement(frame, statement, completed.take())?,
                Node::Expr(expression) => pass.expression(frame, expression, completed.take())?,
                Node::Arm(arm) => pass.arm(frame, arm, completed.take())?,
            };
            match step {
                Instruction::Complete(flow) => completed = Some(flow),
                Instruction::Child(frame, node, state, depth) => {
                    if frames.len() + 2 > 3 * 512 + 1 {
                        return Err(type_diagnostics::limit(
                            "task checked IR frames",
                            3 * 512 + 1,
                            frames.len() + 2,
                            "R058",
                            span,
                        ));
                    }
                    pass.grow(&mut frames, span)?;
                    frames.push(frame);
                    pass.grow(&mut frames, span)?;
                    frames.push(Frame::new(node, state, depth));
                }
            }
        }
        completed.ok_or_else(|| {
            failure(
                "The ordinary fixture must complete its checked expression.",
                at,
            )
        })
    })();
    pass.drop_vector(frames);
    result
}

fn limit_facts(error: &Diagnostic) -> Vec<(String, Option<u64>, Option<u64>)> {
    error
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .iter()
        .filter_map(|fact| {
            let rava_source::diagnostic::FactValue::Budget {
                name,
                maximum,
                observed,
            } = &fact.value
            else {
                return None;
            };
            Some((name.clone(), *maximum, *observed))
        })
        .collect()
}

#[test]
fn authored_ir_refusal_matches_the_ordinary_engine_for_both_arm_orders() {
    for next_first in [false, true] {
        let source = input(&program(&[1, 1], next_first));
        let module = ast::parse(&source).unwrap();
        let checker = checked(&source, &module);
        let roots = local_roots(&checker);
        let expression = expression(roots[0]);
        let at = expression.span;
        let head = head(2, &roots);
        let mut routed = begin(&roots, retained(&head), at);
        let routed_input = initial(&mut routed, &head, false, at);
        let routed_error = routed
            .routed_repeat(expression, 506, &routed_input)
            .err()
            .unwrap();
        let mut ordinary = begin(&roots, retained(&head), at);
        ordinary.ordinary_repeats = true;
        let ordinary_input = initial(&mut ordinary, &head, false, at);
        let ordinary_error =
            ordinary_expression(&mut ordinary, expression, ordinary_input.state, 506)
                .err()
                .unwrap();
        validate(&routed_error, &source);
        validate(&ordinary_error, &source);
        assert_eq!(
            (routed_error.code, routed_error.rule),
            (ordinary_error.code, ordinary_error.rule)
        );
        assert_eq!(limit_facts(&routed_error), limit_facts(&ordinary_error));
        assert_eq!(
            routed_error
                .labels
                .iter()
                .map(|label| label.span)
                .collect::<Vec<_>>(),
            ordinary_error
                .labels
                .iter()
                .map(|label| label.span)
                .collect::<Vec<_>>()
        );
        assert!(
            limit_facts(&routed_error)
                .iter()
                .any(|(name, maximum, observed)| name == "task checked IR levels"
                    && *maximum == Some(512)
                    && *observed == Some(513))
        );
        exact(
            routed.arena.value(routed_input.value, at).unwrap(),
            &head,
            at,
        );
    }
}

fn round_admission<'a, 'm>(
    roots: &[TaskFunction<'a, 'm>],
    expression: &'a Expr,
    head: &Value<'a, 'm>,
    prepared_rounds: usize,
    padding: usize,
    initial_work: usize,
) -> (usize, usize, Result<bool, Diagnostic>) {
    let at = expression.span;
    let mut pass = begin(roots, retained(head), at);
    let input = initial(&mut pass, head, false, at);
    let live = pass.all_live();
    let order = pass
        .worklist
        .storage_session()
        .record_routing(expression, 2, head, live, at)
        .unwrap();
    let order_bytes = order.metadata_bytes();
    pass.reserve(order_bytes, at).unwrap();
    let external = pass.external();
    let mut working = pass
        .arena
        .begin_record_routes(
            input.value,
            order.value().as_ref().unwrap(),
            external,
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
    let working_bytes = working.metadata_bytes();
    pass.reserve(working_bytes, at).unwrap();
    for _ in 0..prepared_rounds {
        let external = pass.external();
        assert!(
            pass.arena
                .route_record_round(&mut working, external, &mut pass.worklist.storage_session(),)
                .unwrap()
        );
    }
    let before = pass
        .arena
        .routing_value(working.value(), at)
        .unwrap()
        .clone();
    let finish_before = pass
        .arena
        .routing_finished(working.value(), at)
        .unwrap()
        .cloned();
    let mut expected = before.clone();
    // The admission fixture has two written slot1 routes.
    let mut next = Value {
        fields: BTreeMap::from([
            ("slot0".into(), before.field("slot1")),
            ("slot1".into(), before.field("slot1")),
        ]),
        ..Value::default()
    };
    next.prune();
    expected.join(next);
    let mut finish_expected = finish_before.clone().unwrap_or_default();
    finish_expected.join(before.field("slot0"));
    let metadata = pass.arena.metadata_bytes();
    let pointer = pass
        .arena
        .routing_value(working.value(), at)
        .unwrap()
        .fields["slot0"]
        .closures
        .as_ptr();
    let input_pointer = pass.arena.value(input.value, at).unwrap().fields["slot0"]
        .closures
        .as_ptr();
    let finish_pointer = pass
        .arena
        .routing_finished(working.value(), at)
        .unwrap()
        .map(|value| value.closures.as_ptr());
    // A separate cursor isolates one operation on these already admitted owners.
    let mut work = initial_work;
    let mut peak = 0;
    let padding = vec![0xa5u8; padding];
    let witnesses = 3 * size_of::<Value<'_, '_>>()
        + size_of::<Option<Value<'_, '_>>>()
        + backing(&before)
        + backing(&expected)
        + backing(&finish_expected)
        + finish_before.as_ref().map_or(0, backing);
    let external = pass.external() + witnesses + size_of::<Vec<u8>>() + padding.capacity();
    let result = pass.arena.route_record_round(
        &mut working,
        external,
        &mut Session {
            work: &mut work,
            peak: &mut peak,
        },
    );
    assert!(padding.iter().all(|byte| *byte == 0xa5));
    exact(pass.arena.value(input.value, at).unwrap(), head, at);
    assert_eq!(
        input_pointer,
        pass.arena.value(input.value, at).unwrap().fields["slot0"]
            .closures
            .as_ptr()
    );
    if result.is_err() {
        assert_eq!(pass.arena.metadata_bytes(), metadata);
        exact(
            pass.arena.routing_value(working.value(), at).unwrap(),
            &before,
            at,
        );
        assert_eq!(
            pointer,
            pass.arena
                .routing_value(working.value(), at)
                .unwrap()
                .fields["slot0"]
                .closures
                .as_ptr()
        );
        match (
            finish_before.as_ref(),
            pass.arena.routing_finished(working.value(), at).unwrap(),
        ) {
            (Some(before), Some(after)) => exact(before, after, at),
            (None, None) => {}
            _ => panic!("refusal changed the existing Finish owner"),
        }
        assert_eq!(
            finish_pointer,
            pass.arena
                .routing_finished(working.value(), at)
                .unwrap()
                .map(|value| value.closures.as_ptr())
        );
    } else {
        exact(
            pass.arena.routing_value(working.value(), at).unwrap(),
            &expected,
            at,
        );
        exact(
            pass.arena
                .routing_finished(working.value(), at)
                .unwrap()
                .unwrap(),
            &finish_expected,
            at,
        );
    }
    (work, peak, result)
}

#[test]
fn round_exact_and_one_step_short_work_and_metadata_preserve_live_owners() {
    let source = input(&program(&[1, 1], false));
    let module = ast::parse(&source).unwrap();
    let checker = checked(&source, &module);
    let roots = local_roots(&checker);
    let expression = expression(roots[0]);
    let head = head(2, &roots);
    for prepared_rounds in [0, 1] {
        let (cost, peak, result) =
            round_admission(&roots, expression, &head, prepared_rounds, 0, 0);
        assert_eq!(result.unwrap(), prepared_rounds == 0);
        assert!(cost > 0 && cost < MAX_WORK && peak > 0 && peak < MAXIMUM);
        for short in [0, 1] {
            let (work, _, result) = round_admission(
                &roots,
                expression,
                &head,
                prepared_rounds,
                0,
                MAX_WORK - cost + short,
            );
            if short == 0 {
                assert_eq!(result.unwrap(), prepared_rounds == 0);
                assert_eq!(work, MAX_WORK);
            } else {
                let error = result.err().unwrap();
                validate(&error, &source);
                assert_eq!(work, MAX_WORK + 1);
                assert!(
                    limit_facts(&error)
                        .iter()
                        .any(
                            |(name, maximum, observed)| name == "task capture analysis steps"
                                && *maximum == Some(MAX_WORK as u64)
                                && *observed == Some(MAX_WORK as u64 + 1)
                        )
                );
            }
            let (_, actual_peak, result) = round_admission(
                &roots,
                expression,
                &head,
                prepared_rounds,
                MAXIMUM - peak + short,
                0,
            );
            if short == 0 {
                assert_eq!(result.unwrap(), prepared_rounds == 0);
                assert_eq!(actual_peak, MAXIMUM);
            } else {
                let error = result.err().unwrap();
                validate(&error, &source);
                assert!(
                    limit_facts(&error)
                        .iter()
                        .any(
                            |(name, maximum, observed)| name == "task summary metadata bytes"
                                && *maximum == Some(MAXIMUM as u64)
                                && *observed == Some(MAXIMUM as u64 + 1)
                        )
                );
            }
        }
    }
}

#[test]
fn duplicated_routes_admit_the_complete_raw_record_before_publication() {
    for (cell_sites, work_limited) in [(false, true), (false, false), (true, false)] {
        let routes = vec![0; if cell_sites { 64 } else { 16 }];
        let source = input(&program(&routes, false));
        let module = ast::parse(&source).unwrap();
        let checker = checked(&source, &module);
        let roots = local_roots(&checker);
        let expression = expression(roots[0]);
        let at = expression.span;
        let record_at = {
            let mut owned_expression = expression.clone();
            next_mut(&mut owned_expression).span
        };
        let routed_source = if cell_sites {
            Value {
                cells: (0..257)
                    .map(|owner| CellSite {
                        allocation: site(at),
                        calls: Vec::new(),
                        owner,
                        context: None,
                    })
                    .collect(),
                ..Value::default()
            }
        } else {
            Value {
                local: true,
                items: vec![
                    Value {
                        local: true,
                        ..Value::default()
                    };
                    1023
                ],
                ..Value::default()
            }
        };
        let source_dimensions = dimensions(&routed_source);
        // Include the Record root, every written route occurrence, and the
        // scalar step child before pruning or changed-field selection.
        let raw_nodes = 2 + routes.len() * source_dimensions.0;
        let raw_sites = routes.len() * source_dimensions.1;
        assert_eq!(
            (raw_nodes, raw_sites),
            if cell_sites {
                (66, 16_448)
            } else {
                (16_386, 0)
            }
        );
        let mut head = Value {
            fields: (0..routes.len())
                .map(|index| {
                    (
                        format!("slot{index}"),
                        Value {
                            local: true,
                            ..Value::default()
                        },
                    )
                })
                .collect(),
            ..Value::default()
        };
        head.fields.insert("slot0".into(), routed_source);
        assert!(dimensions(&head).0 < 16_384 && dimensions(&head).1 < 16_384);
        let external = 8192
            + size_of::<Value<'_, '_>>()
            + backing(&head)
            + size_of::<Vec<usize>>()
            + routes.capacity() * size_of::<usize>();
        let mut arena = TransferScratch::new(external, at).unwrap();

        // These are separate admitted operations. The measured round uses one
        // cursor and keeps every retained input, order and capsule live.
        let (mut insert_work, mut insert_peak) = (0, 0);
        let initial = arena
            .insert_value(
                &head,
                external,
                at,
                &mut Session {
                    work: &mut insert_work,
                    peak: &mut insert_peak,
                },
            )
            .unwrap();
        let (mut order_work, mut order_peak) = (0, 0);
        let order = Session {
            work: &mut order_work,
            peak: &mut order_peak,
        }
        .record_routing(expression, 2, &head, external + arena.metadata_bytes(), at)
        .unwrap();
        assert!(order.value().is_some());
        let external = external + order.metadata_bytes();
        let (mut begin_work, mut begin_peak) = (0, 0);
        let mut working = arena
            .begin_record_routes(
                initial,
                order.value().as_ref().unwrap(),
                external,
                at,
                &mut Session {
                    work: &mut begin_work,
                    peak: &mut begin_peak,
                },
            )
            .unwrap();
        let external = external + working.metadata_bytes();
        let metadata = arena.metadata_bytes();
        let key_pointer = arena
            .routing_value(working.value(), at)
            .unwrap()
            .fields
            .keys()
            .next()
            .unwrap()
            .as_ptr();
        // A near-limit cursor preserves work refusal before the node guard.
        // The fresh-cursor case independently exercises that node guard.
        let initial_work = if work_limited {
            MAX_WORK - raw_nodes
        } else {
            0
        };
        let (mut work, mut peak) = (initial_work, 0);
        let error = arena
            .route_record_round(
                &mut working,
                external,
                &mut Session {
                    work: &mut work,
                    peak: &mut peak,
                },
            )
            .err()
            .unwrap();
        validate(&error, &source);
        assert_eq!(error.code, "E_LIMIT");
        assert!(error.labels.iter().all(|label| label.span == record_at));
        let facts = limit_facts(&error);
        if cell_sites {
            assert!(facts.iter().any(|(name, maximum, observed)| name
                == "task capture cell sites"
                && *maximum == Some(16_384)
                && *observed == Some(16_385)));
            assert!(work <= MAX_WORK);
        } else if work_limited {
            // This cursor has raw_nodes steps remaining, preserving work
            // refusal before node 16385 at the shared allowance. The complete
            // raw Record remains above the independent node bound.
            assert!(facts.iter().any(|(name, maximum, observed)| name
                == "task capture analysis steps"
                && *maximum == Some(MAX_WORK as u64)
                && observed.is_some_and(|n| n > MAX_WORK as u64)));
        } else {
            assert!(
                facts
                    .iter()
                    .any(|(name, maximum, observed)| name == "task capture nodes"
                        && *maximum == Some(16_384)
                        && *observed == Some(16_385))
            );
            assert!(work <= MAX_WORK);
        }
        assert_eq!(arena.metadata_bytes(), metadata);
        assert_eq!(
            key_pointer,
            arena
                .routing_value(working.value(), at)
                .unwrap()
                .fields
                .keys()
                .next()
                .unwrap()
                .as_ptr()
        );
        exact(arena.routing_value(working.value(), at).unwrap(), &head, at);
        exact(arena.value(initial, at).unwrap(), &head, at);
        assert!(
            arena
                .routing_finished(working.value(), at)
                .unwrap()
                .is_none()
        );
    }
}
