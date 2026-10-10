//! Fixed record keys permit synchronous joins without rebuilding whole records.
use super::*;
use std::cmp::Ordering;

struct Route<'expr> {
    expression: &'expr Expr,
    source: Option<usize>,
}
pub(in crate::elaboration::task_ownership) struct RoutingHead<'order, 'expr> {
    order: &'order RecordRouting<'expr>,
    value: ScratchId,
    finished: Option<ScratchId>,
    dimensions: Vec<Shape>,
}
pub(in crate::elaboration::task_ownership) struct RecordRouting<'expr> {
    expression: &'expr Expr,
    matched: &'expr Expr,
    subject: &'expr Expr,
    arms: [&'expr Arm; 2],
    next: &'expr Expr,
    finish: &'expr Expr,
    next_arm: usize,
    state: usize,
    depth: usize,
    keys: Vec<String>,
    routes: Vec<Route<'expr>>,
    sources: Vec<Option<usize>>,
    finished: usize,
}
#[derive(Clone, Copy, Default)]
struct Shape {
    height: usize,
    nodes: usize,
    sites: usize,
    teardown: usize,
}
impl Shape {
    fn scalar() -> Self {
        Self {
            height: 0,
            nodes: 1,
            sites: 0,
            teardown: 8,
        }
    }
}
struct FactFrame<'input, 'a, 'm> {
    fields: btree_map::Values<'input, String, Value<'a, 'm>>,
    items: slice::Iter<'input, Value<'a, 'm>>,
    closures: slice::Iter<'input, Closure<'a, 'm>>,
    captures: Option<btree_map::Values<'input, usize, Value<'a, 'm>>>,
    generics: slice::Iter<'input, Value<'a, 'm>>,
}
impl<'input, 'a, 'm> FactFrame<'input, 'a, 'm> {
    fn new(value: &'input Value<'a, 'm>) -> Self {
        Self {
            fields: value.fields.values(),
            items: value.items.iter(),
            closures: value.closures.iter(),
            captures: None,
            generics: [].iter(),
        }
    }
    fn next(&mut self, budget: &mut Budget) -> Result<Option<&'input Value<'a, 'm>>, Diagnostic> {
        budget.tick(3)?;
        if let Some(value) = self.fields.next() {
            return Ok(Some(value));
        }
        if let Some(value) = self.items.next() {
            return Ok(Some(value));
        }
        loop {
            budget.tick(4)?;
            if let Some(captures) = &mut self.captures
                && let Some(value) = captures.next()
            {
                return Ok(Some(value));
            }
            if let Some(value) = self.generics.next() {
                return Ok(Some(value));
            }
            let Some(closure) = self.closures.next() else {
                return Ok(None);
            };
            budget.tick(3)?;
            self.captures = Some(closure.captures.values());
            self.generics = closure.generic_facts.iter();
        }
    }
}

fn with_source<T>(
    budget: &mut Budget,
    at: Span,
    operation: impl FnOnce(&mut Budget) -> Result<T, Diagnostic>,
) -> Result<T, Diagnostic> {
    let previous = budget.at;
    budget.at = at;
    let result = operation(budget);
    budget.at = previous;
    result
}
fn record(value: &Value<'_, '_>) -> bool {
    !value.local
        && value.formals.empty()
        && value.cells.is_empty()
        && value.items.is_empty()
        && value.closures.is_empty()
}
fn projection(expression: &Expr, state: usize) -> Option<&str> {
    let Kind::Project(input, name, _) = &expression.kind else {
        return None;
    };
    let Kind::Binding(binding) = &input.kind else {
        return None;
    };
    (binding.id == state).then_some(name)
}
fn scalar_syntax(expression: &Expr, state: usize, budget: &mut Budget) -> Result<bool, Diagnostic> {
    let before = budget.used;
    let mut pending = Vec::new();
    grow(&mut pending, budget)?;
    pending.push(expression);
    let result = (|| {
        loop {
            budget.tick(4)?;
            let Some(expression) = pending.pop() else {
                break;
            };
            match &expression.kind {
                Kind::Literal(_) => {}
                Kind::Project(..) if projection(expression, state).is_some() => {}
                Kind::Unary(_, child) => {
                    grow(&mut pending, budget)?;
                    pending.push(child);
                }
                Kind::Binary(operation, left, right)
                    if !matches!(operation, ast::Binary::And | ast::Binary::Or) =>
                {
                    grow(&mut pending, budget)?;
                    pending.push(right);
                    grow(&mut pending, budget)?;
                    pending.push(left);
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    })();
    drop(pending);
    budget.release(budget.used - before);
    result
}
fn key_index(
    keys: &[String],
    name: &str,
    budget: &mut Budget,
) -> Result<Option<usize>, Diagnostic> {
    budget.tick(2)?;
    let comparisons = if keys.is_empty() {
        0
    } else {
        keys.len().next_power_of_two().ilog2() as usize + 1
    };
    budget.tick(comparisons.saturating_mul(4usize.saturating_add(2 * name.len())))?;
    Ok(keys.binary_search_by(|key| key.as_str().cmp(name)).ok())
}
fn prepare<'expr>(
    expression: &'expr Expr,
    depth: usize,
    head: &Value<'_, '_>,
    budget: &mut Budget,
) -> Result<Option<RecordRouting<'expr>>, Diagnostic> {
    let before = budget.used;
    budget.reserve(order_workspace())?;
    let result = (|| {
        budget.tick(15)?;
        if !record(head) {
            return Ok(None);
        }
        let Kind::Repeat {
            state,
            body,
            target,
            ..
        } = &expression.kind
        else {
            return Ok(None);
        };
        let [Statement::Perform(matched)] = body.as_slice() else {
            return Ok(None);
        };
        let Kind::Match { subject, arms, .. } = &matched.kind else {
            return Ok(None);
        };
        let [first, second] = arms.as_slice() else {
            return Ok(None);
        };
        let arms = [first, second];
        let mut next = None;
        let mut finish = None;
        let mut authored = arms.iter().enumerate();
        loop {
            budget.tick(9)?;
            let Some((index, arm)) = authored.next() else {
                break;
            };
            if arm.guard.is_some() || !matches!(arm.pattern, Pattern::Literal(_) | Pattern::Any(_))
            {
                return Ok(None);
            }
            let [
                Statement::Exit {
                    kind,
                    target: exit_target,
                    value: Some(value),
                    ..
                },
            ] = arm.body.as_slice()
            else {
                return Ok(None);
            };
            if exit_target != target {
                return Ok(None);
            }
            match kind {
                ast::LoopExit::Next if next.is_none() => next = Some((index, value)),
                ast::LoopExit::Finish if finish.is_none() => finish = Some(value),
                _ => return Ok(None),
            }
        }
        let (Some((next_arm, next)), Some(finish)) = (next, finish) else {
            return Ok(None);
        };
        let Kind::Record(fields) = &next.kind else {
            return Ok(None);
        };
        let Some(finish_name) = projection(finish, state.id) else {
            return Ok(None);
        };
        if !scalar_syntax(subject, state.id, budget)? {
            return Ok(None);
        }
        let mut keys = budget.vector(head.fields.len())?;
        let mut names = head.fields.keys();
        loop {
            budget.tick(2)?;
            let Some(name) = names.next() else {
                break;
            };
            keys.push(budget.text(name)?);
        }
        if let Some(name) = projection(subject, state.id)
            && let Some(index) = key_index(&keys, name, budget)?
        {
            budget.tick(index + 1)?;
            if !head
                .fields
                .values()
                .nth(index)
                .expect("resolved head key")
                .empty()
            {
                return Ok(None);
            }
        }
        let Some(finished) = key_index(&keys, finish_name, budget)? else {
            return Ok(None);
        };
        budget.tick(finished + 1)?;
        if head
            .fields
            .values()
            .nth(finished)
            .expect("resolved Finish key")
            .empty()
        {
            return Ok(None);
        }
        let mut sources = budget.vector(keys.len())?;
        budget.tick(keys.len())?;
        sources.resize(keys.len(), None);
        let mut routes = budget.vector(fields.len())?;
        let mut seen = BTreeSet::new();
        let seen_bytes = tree_bytes::<&str, ()>(fields.len());
        budget.reserve(seen_bytes)?;
        let mut authored = fields.iter();
        loop {
            budget.tick(4)?;
            let Some((destination, value)) = authored.next() else {
                break;
            };
            budget.string_lookup(seen.len(), destination.len())?;
            if !seen.insert(destination.as_str()) {
                return Ok(None);
            }
            let source = if let Some(name) = projection(value, state.id) {
                let (Some(source), Some(destination)) = (
                    key_index(&keys, name, budget)?,
                    key_index(&keys, destination, budget)?,
                ) else {
                    return Ok(None);
                };
                budget.tick(source + destination + 2)?;
                if head
                    .fields
                    .values()
                    .nth(source)
                    .expect("source key")
                    .empty()
                    || head
                        .fields
                        .values()
                        .nth(destination)
                        .expect("destination key")
                        .empty()
                {
                    return Ok(None);
                }
                sources[destination] = Some(source);
                Some(source)
            } else {
                if !scalar_syntax(value, state.id, budget)? {
                    return Ok(None);
                }
                None
            };
            routes.push(Route {
                expression: value,
                source,
            });
        }
        drop(seen);
        budget.release(seen_bytes);
        Ok(Some(RecordRouting {
            expression,
            matched,
            subject,
            arms,
            next,
            finish,
            next_arm,
            state: state.id,
            depth,
            keys,
            routes,
            sources,
            finished,
        }))
    })();
    let retained = if let Ok(Some(order)) = &result {
        budget.tick(4)?;
        let mut retained = order.keys.capacity() * size_of::<String>()
            + order.routes.capacity() * size_of::<Route<'_>>()
            + order.sources.capacity() * size_of::<Option<usize>>();
        let mut keys = order.keys.iter();
        loop {
            budget.tick(2)?;
            let Some(key) = keys.next() else {
                break;
            };
            budget.tick(2)?;
            retained += key.capacity();
        }
        retained
    } else {
        0
    };
    budget.release(budget.used - before - retained);
    result
}

type OrderWorkspace<'expr, 'input, 'a, 'm> = (
    [Option<RecordRouting<'expr>>; 2],
    [Vec<&'expr Expr>; 2],
    Vec<String>,
    Vec<Route<'expr>>,
    Vec<Option<usize>>,
    BTreeSet<&'expr str>,
    [Option<(&'expr Arm, &'expr Expr)>; 2],
    [&'expr Expr; 6],
    &'input Value<'a, 'm>,
    btree_map::Keys<'input, String, Value<'a, 'm>>,
    btree_map::Values<'input, String, Value<'a, 'm>>,
    slice::Iter<'expr, (String, Expr)>,
    std::iter::Enumerate<slice::Iter<'input, &'expr Arm>>,
    Option<(usize, &'input &'expr Arm)>,
    Option<&'expr (String, Expr)>,
    Option<&'input String>,
    Option<&'expr Expr>,
    &'input mut Vec<&'expr Expr>,
    Result<bool, Diagnostic>,
    slice::Iter<'input, String>,
    [usize; 20],
    [bool; 4],
    Result<Option<RecordRouting<'expr>>, Diagnostic>,
);
fn order_workspace() -> usize {
    size_of::<OrderWorkspace<'_, '_, '_, '_>>()
}

impl Session<'_> {
    pub(in crate::elaboration::task_ownership) fn record_routing<'expr>(
        &mut self,
        expression: &'expr Expr,
        depth: usize,
        head: &Value<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Option<RecordRouting<'expr>>>, Diagnostic> {
        self.run(retained, at, |budget| {
            prepare(expression, depth, head, budget)
        })
    }
}

fn shape<'a, 'm>(value: &Value<'a, 'm>, budget: &mut Budget) -> Result<Shape, Diagnostic> {
    let mut frames = Vec::new();
    let mut next = Some(value);
    let mut shape = Shape::default();
    loop {
        budget.tick(2)?;
        if let Some(value) = next.take() {
            budget.tick(8)?;
            shape.nodes += 1;
            shape.sites = shape.sites.saturating_add(value.cells.len());
            shape.height = shape.height.max(frames.len());
            shape.teardown = shape
                .teardown
                .saturating_add(8)
                .saturating_add(value.formals.encounter.len())
                .saturating_add(value.cells.len())
                .saturating_add(value.fields.len())
                .saturating_add(value.items.len())
                .saturating_add(value.closures.len());
            let mut sites = value.cells.iter();
            loop {
                budget.tick(2)?;
                let Some(site) = sites.next() else {
                    break;
                };
                budget.tick(2)?;
                shape.teardown = shape.teardown.saturating_add(site.calls.len());
            }
            check_shape(shape, 0, budget)?;
            grow(&mut frames, budget)?;
            frames.push(FactFrame::new(value));
        }
        budget.tick(2)?;
        let Some(frame) = frames.last_mut() else {
            break;
        };
        if let Some(value) = frame.next(budget)? {
            next = Some(value);
        } else {
            frames.pop();
        }
    }
    let bytes = frames.capacity() * size_of::<FactFrame<'_, '_, '_>>();
    drop(frames);
    budget.release(bytes);
    Ok(shape)
}
fn check_shape(shape: Shape, added_depth: usize, budget: &Budget) -> Result<(), Diagnostic> {
    if shape.height.saturating_add(added_depth) > MAX_TYPE_DEPTH {
        return Err(budget.failure(
            "task capture type levels",
            MAX_TYPE_DEPTH,
            MAX_TYPE_DEPTH + 1,
        ));
    }
    if shape.nodes > MAX_MATERIALIZED_TYPE_NODES {
        return Err(budget.failure(
            "task capture nodes",
            MAX_MATERIALIZED_TYPE_NODES,
            MAX_MATERIALIZED_TYPE_NODES + 1,
        ));
    }
    if shape.sites > MAX_MATERIALIZED_TYPE_NODES {
        return Err(budget.failure(
            "task capture cell sites",
            MAX_MATERIALIZED_TYPE_NODES,
            MAX_MATERIALIZED_TYPE_NODES + 1,
        ));
    }
    Ok(())
}
fn fold_shape(root: &mut Shape, child: Shape, budget: &mut Budget) -> Result<(), Diagnostic> {
    budget.tick(5)?;
    root.height = root.height.max(child.height.saturating_add(1));
    root.nodes = root.nodes.saturating_add(child.nodes);
    root.sites = root.sites.saturating_add(child.sites);
    root.teardown = root.teardown.saturating_add(child.teardown);
    Ok(())
}
fn add_shape(root: &mut Shape, child: Shape, budget: &mut Budget) -> Result<(), Diagnostic> {
    fold_shape(root, child, budget)?;
    check_shape(*root, 0, budget)
}

// A passing dimension receipt avoids another graph walk. When a complete
// logical query exceeds a bound, follow the ordinary builder's preorder:
// enter the node, encounter its Cell sites, then visit its descendants. This
// decides the first resource even when both node and site totals exceed it.
fn logical_value_at(
    value: &Value<'_, '_>,
    base: usize,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let mut frames = Vec::new();
    let mut next = Some(value);
    let result = (|| {
        loop {
            budget.tick(2)?;
            if let Some(value) = next.take() {
                budget.enter(base.saturating_add(frames.len()))?;
                budget.tick(2)?;
                let mut sites = value.cells.iter();
                loop {
                    budget.tick(2)?;
                    let Some(site) = sites.next() else {
                        break;
                    };
                    budget.tick(1usize.saturating_add(site.calls.len()))?;
                    budget.sites += 1;
                    if budget.sites > MAX_MATERIALIZED_TYPE_NODES {
                        return Err(budget.failure(
                            "task capture cell sites",
                            MAX_MATERIALIZED_TYPE_NODES,
                            budget.sites,
                        ));
                    }
                    if site.calls.len() > 64 {
                        return Err(budget.failure(
                            "task capture call depth",
                            64,
                            site.calls.len(),
                        ));
                    }
                }
                grow(&mut frames, budget)?;
                frames.push(FactFrame::new(value));
            }
            budget.tick(2)?;
            let Some(frame) = frames.last_mut() else {
                break;
            };
            if let Some(value) = frame.next(budget)? {
                next = Some(value);
            } else {
                frames.pop();
            }
        }
        Ok(())
    })();
    let bytes = frames.capacity() * size_of::<FactFrame<'_, '_, '_>>();
    drop(frames);
    budget.release(bytes);
    result
}
fn logical_raw_record(
    order: &RecordRouting<'_>,
    head: &Value<'_, '_>,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    budget.values = 0;
    budget.sites = 0;
    budget.enter(0)?;
    let mut routes = order.routes.iter();
    loop {
        budget.tick(2)?;
        let Some(route) = routes.next() else {
            break;
        };
        if let Some(source) = route.source {
            budget.tick(source + 2)?;
            let value = head
                .fields
                .values()
                .nth(source)
                .expect("fixed route source");
            logical_value_at(value, 1, budget)?;
        } else {
            budget.enter(1)?;
        }
    }
    Ok(())
}
fn ir_visit(at: Span, depth: usize, budget: &mut Budget) -> Result<(), Diagnostic> {
    with_source(budget, at, |budget| {
        budget.tick(2)?;
        if depth > 512 {
            return Err(budget.failure("task checked IR levels", 512, depth));
        }
        Ok(())
    })
}
fn validate_expression(
    expression: &Expr,
    depth: usize,
    source: Option<usize>,
    order: &RecordRouting<'_>,
    dimensions: &[Shape],
    budget: &mut Budget,
) -> Result<Shape, Diagnostic> {
    let root = expression;
    let mut pending = Vec::new();
    grow(&mut pending, budget)?;
    pending.push((expression, depth, false));
    let mut result = Shape::scalar();
    let execution = (|| {
        loop {
            budget.tick(3)?;
            let Some((expression, depth, completing)) = pending.pop() else {
                break;
            };
            if completing {
                result = if let Some(name) = projection(expression, order.state) {
                    let index = if std::ptr::eq(expression, order.finish) {
                        Some(order.finished)
                    } else if std::ptr::eq(expression, root) && source.is_some() {
                        source
                    } else {
                        key_index(&order.keys, name, budget)?
                    };
                    budget.tick(4)?;
                    index.map_or(Shape::scalar(), |index| dimensions[index])
                } else {
                    Shape::scalar()
                };
                with_source(budget, expression.span, |budget| {
                    check_shape(result, 0, budget)
                })?;
                continue;
            }
            ir_visit(expression.span, depth, budget)?;
            grow(&mut pending, budget)?;
            pending.push((expression, depth, true));
            match &expression.kind {
                Kind::Literal(_) => {}
                Kind::Project(input, ..) => {
                    ir_visit(input.span, depth + 1, budget)?;
                }
                Kind::Unary(_, child) => {
                    grow(&mut pending, budget)?;
                    pending.push((child, depth + 1, false));
                }
                Kind::Binary(_, left, right) => {
                    grow(&mut pending, budget)?;
                    pending.push((right, depth + 1, false));
                    grow(&mut pending, budget)?;
                    pending.push((left, depth + 1, false));
                }
                _ => unreachable!("admitted scalar/projection syntax"),
            }
        }
        Ok(result)
    })();
    let bytes = pending.capacity() * size_of::<(&Expr, usize, bool)>();
    drop(pending);
    budget.release(bytes);
    execution
}
fn validate_prefix(
    order: &RecordRouting<'_>,
    dimensions: &[Shape],
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    ir_visit(order.expression.span, order.depth, budget)?;
    ir_visit(order.matched.span, order.depth + 1, budget)?;
    ir_visit(order.matched.span, order.depth + 2, budget)?;
    validate_expression(
        order.subject,
        order.depth + 3,
        None,
        order,
        dimensions,
        budget,
    )?;
    Ok(())
}
fn validate_arm(
    order: &RecordRouting<'_>,
    head: &Value<'_, '_>,
    dimensions: &[Shape],
    arm: usize,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let current = order.arms[arm];
    ir_visit(current.span, order.depth + 2, budget)?;
    ir_visit(current.span, order.depth + 2, budget)?;
    let [Statement::Exit { span, .. }] = current.body.as_slice() else {
        unreachable!("admitted single-exit arm");
    };
    ir_visit(*span, order.depth + 3, budget)?;
    if arm != order.next_arm {
        validate_expression(
            order.finish,
            order.depth + 4,
            Some(order.finished),
            order,
            dimensions,
            budget,
        )?;
        return Ok(());
    }
    ir_visit(order.next.span, order.depth + 4, budget)?;
    let mut routes = order.routes.iter();
    loop {
        budget.tick(2)?;
        let Some(route) = routes.next() else {
            break;
        };
        validate_expression(
            route.expression,
            order.depth + 5,
            route.source,
            order,
            dimensions,
            budget,
        )?;
    }
    // Ordinary Record evaluates every authored child before completing its
    // materialized assembly. Later IR refusals precede earlier raw aggregate
    // embedding limits. This second fold needs no intermediate fact copy.
    let mut complete = Shape::scalar();
    let mut routes = order.routes.iter();
    loop {
        budget.tick(3)?;
        let Some(route) = routes.next() else {
            break;
        };
        let child = route
            .source
            .map_or(Shape::scalar(), |source| dimensions[source]);
        // This fold validates the complete raw Record, including scalar fields
        // and every repeated route occurrence, independently of the head join.
        fold_shape(&mut complete, child, budget)?;
    }
    with_source(budget, order.next.span, |budget| {
        if check_shape(complete, 0, budget).is_err() {
            logical_raw_record(order, head, budget)
        } else {
            Ok(())
        }
    })
}

struct Delta<'a, 'm> {
    ordinal: usize,
    value: Value<'a, 'm>,
    shape: Shape,
}
struct DeltaPlan<'a, 'm> {
    values: Vec<Delta<'a, 'm>>,
    grew: bool,
    backing: usize,
    commit_work: usize,
}
fn logical_joined_record(
    current: &[&Value<'_, '_>],
    changed: &[Delta<'_, '_>],
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    budget.values = 0;
    budget.sites = 0;
    budget.enter(0)?;
    let mut children = current.iter().enumerate();
    let mut changes = changed.iter().peekable();
    loop {
        budget.tick(5)?;
        let Some((ordinal, original)) = children.next() else {
            break;
        };
        let child = if changes.peek().is_some_and(|delta| delta.ordinal == ordinal) {
            &changes.next().expect("prepared sorted delta").value
        } else {
            original
        };
        logical_value_at(child, 1, budget)?;
    }
    Ok(())
}
fn prepare_delta<'a, 'm>(
    head: &Value<'a, 'm>,
    working: &RoutingHead<'_, '_>,
    budget: &mut Budget,
) -> Result<DeltaPlan<'a, 'm>, Diagnostic> {
    budget.tick(3)?;
    let mut current = budget.vector(head.fields.len())?;
    let mut fields = head.fields.values();
    loop {
        budget.tick(2)?;
        let Some(value) = fields.next() else {
            break;
        };
        current.push(value);
    }
    let mut plan = DeltaPlan {
        values: budget.vector(head.fields.len())?,
        grew: false,
        backing: 0,
        commit_work: 0,
    };
    let mut complete = Shape::scalar();
    let mut children = current.iter().enumerate();
    loop {
        budget.tick(5)?;
        let Some((ordinal, left)) = children.next() else {
            break;
        };
        let mut dimension = working.dimensions[ordinal];
        if let Some(source) = working.order.sources[ordinal] {
            let right = current[source];
            if !equality::exact_value(left, right, budget)? {
                // The existing complete builder is the dimension authority.
                // Equality/teardown checks below never contribute its counters.
                budget.values = 0;
                budget.sites = 0;
                let before = budget.used;
                let (candidate, height) =
                    build_value_inner::<true>(Input::Join(Some(left), right), 1, budget)?;
                let backing = budget.used - before;
                dimension = Shape {
                    height,
                    nodes: budget.values,
                    sites: budget.sites,
                    teardown: shape(&candidate, budget)?.teardown,
                };
                if equality::exact_value(left, &candidate, budget)? {
                    budget.tick(dimension.teardown)?;
                    drop(candidate);
                    budget.release(backing);
                } else {
                    plan.grew |= !equality::value(left, &candidate, budget)?;
                    // Complete old teardown was inventoried beside the private
                    // head; no additional old graph walk is needed here.
                    plan.commit_work = plan
                        .commit_work
                        .saturating_add(working.dimensions[ordinal].teardown);
                    plan.backing += backing;
                    plan.values.push(Delta {
                        ordinal,
                        value: candidate,
                        shape: dimension,
                    });
                }
            }
        }
        fold_shape(&mut complete, dimension, budget)?;
    }
    if check_shape(complete, 0, budget).is_err() {
        logical_joined_record(&current, &plan.values, budget)?;
    }
    plan.commit_work = plan
        .commit_work
        .saturating_add(5 * head.fields.len() + 3)
        .saturating_add(
            plan.values
                .len()
                .saturating_mul(8 + 2 * size_of::<Value<'_, '_>>().div_ceil(size_of::<usize>())),
        );
    let bytes = current.capacity() * size_of::<&Value<'_, '_>>();
    drop(current);
    budget.release(bytes);
    Ok(plan)
}

type RoundWorkspace<'order, 'expr, 'input, 'a, 'm> = (
    [&'input Value<'a, 'm>; 4],
    [&'input RecordRouting<'expr>; 2],
    [&'input RoutingHead<'order, 'expr>; 2],
    [DeltaPlan<'a, 'm>; 2],
    AdmittedTask<DeltaPlan<'a, 'm>>,
    Option<AdmittedTask<DeltaPlan<'a, 'm>>>,
    [Option<AdmittedTask<Owner<'a, 'm>>>; 2],
    Result<AdmittedTask<Owner<'a, 'm>>, Diagnostic>,
    AdmittedTask<Shape>,
    Result<AdmittedTask<Shape>, Diagnostic>,
    Option<Placement<'a, 'm>>,
    [FactFrame<'input, 'a, 'm>; 2],
    Vec<FactFrame<'input, 'a, 'm>>,
    Vec<&'input Value<'a, 'm>>,
    [Vec<(&'expr Expr, usize, bool)>; 2],
    Vec<Shape>,
    [Shape; 5],
    [usize; 20],
    [ScratchId; 3],
    [Span; 2],
    [bool; 4],
    btree_map::Values<'input, String, Value<'a, 'm>>,
    std::iter::Enumerate<slice::Iter<'input, &'input Value<'a, 'm>>>,
    Option<(usize, &'input &'input Value<'a, 'm>)>,
    std::iter::Zip<btree_map::Iter<'input, String, Value<'a, 'm>>, slice::Iter<'input, String>>,
    Option<((&'input String, &'input Value<'a, 'm>), &'input String)>,
    std::collections::btree_set::Iter<'input, CellSite>,
    Option<&'input CellSite>,
    std::ops::Range<usize>,
    Option<usize>,
    slice::Iter<'input, Route<'expr>>,
    Option<&'input Route<'expr>>,
    slice::Iter<'input, Shape>,
    Option<&'input Shape>,
    std::iter::Peekable<slice::Iter<'input, Delta<'a, 'm>>>,
    Option<&'input Delta<'a, 'm>>,
    [Option<&'input Value<'a, 'm>>; 3],
    Option<&'input Closure<'a, 'm>>,
    Option<&'input mut FactFrame<'input, 'a, 'm>>,
    Option<(&'expr Expr, usize, bool)>,
    btree_map::ValuesMut<'input, String, Value<'a, 'm>>,
    std::iter::Enumerate<btree_map::ValuesMut<'input, String, Value<'a, 'm>>>,
    Option<(usize, &'input mut Value<'a, 'm>)>,
    std::iter::Peekable<std::vec::IntoIter<Delta<'a, 'm>>>,
    Option<Delta<'a, 'm>>,
    Result<bool, Diagnostic>,
    Result<AdmittedTask<RoutingHead<'order, 'expr>>, Diagnostic>,
);
fn round_workspace() -> usize {
    size_of::<RoundWorkspace<'_, '_, '_, '_, '_>>()
}

impl<'a, 'm> TransferScratch<'a, 'm> {
    pub(in crate::elaboration::task_ownership) fn begin_record_routes<'order, 'expr>(
        &mut self,
        initial: ScratchId,
        order: &'order RecordRouting<'expr>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<AdmittedTask<RoutingHead<'order, 'expr>>, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(round_workspace())?;
            tx.tick(5)?;
            let input = this.value(initial, at)?;
            let dimensions = tx.session.run(tx.base + tx.staged, at, |budget| {
                budget.tick(7)?;
                if !record(input) || input.fields.len() != order.keys.len() {
                    return Err(failure(at));
                }
                let mut dimensions = budget.vector(input.fields.len())?;
                let mut complete = Shape::scalar();
                let mut fields = input.fields.iter().zip(&order.keys);
                loop {
                    budget.tick(3)?;
                    let Some(((name, value), expected)) = fields.next() else {
                        break;
                    };
                    if equality::text_order(name, expected, budget)? != Ordering::Equal {
                        return Err(failure(at));
                    }
                    let dimension = shape(value, budget)?;
                    add_shape(&mut complete, dimension, budget)?;
                    dimensions.push(dimension);
                }
                Ok(dimensions)
            })?;
            tx.reserve(dimensions.metadata_bytes())?;
            let candidate = tx.candidate(|budget| copy_value(input, budget).map(Owner::Value))?;
            let bytes = dimensions.value().capacity() * size_of::<Shape>();
            tx.reserve(size_of::<AdmittedTask<RoutingHead<'_, '_>>>())?;
            let placement = this.placement(tx)?;
            let value = this.commit(candidate, placement);
            Ok(AdmittedTask {
                value: RoutingHead {
                    order,
                    value,
                    finished: None,
                    dimensions: dimensions.value,
                },
                metadata_bytes: size_of::<AdmittedTask<RoutingHead<'_, '_>>>() + bytes,
                peak_metadata_bytes: tx.peak - external,
                work: 0,
            })
        })
    }

    pub(in crate::elaboration::task_ownership) fn route_record_round(
        &mut self,
        working: &mut AdmittedTask<RoutingHead<'_, '_>>,
        external: usize,
        session: &mut Session<'_>,
    ) -> Result<bool, Diagnostic> {
        let at = working.value.order.expression.span;
        self.transact(external, at, session, |this, tx| {
            tx.reserve(round_workspace())?;
            tx.tick(9)?;
            let head = this.value(working.value.value, at)?;
            let order = working.value.order;
            tx.tick(order.finished + 1)?;
            let finish_value = head
                .fields
                .values()
                .nth(order.finished)
                .expect("private fixed-key head");
            let previous = working
                .value
                .finished
                .map(|id| this.value(id, at))
                .transpose()?;
            let mut finished_candidate = None;
            let mut finish_drop = 0usize;
            tx.session.run(tx.base + tx.staged, at, |budget| {
                validate_prefix(order, &working.value.dimensions, budget)
            })?;
            let mut arms = 0..2;
            loop {
                tx.tick(2)?;
                let Some(arm) = arms.next() else {
                    break;
                };
                tx.session.run(tx.base + tx.staged, at, |budget| {
                    validate_arm(order, head, &working.value.dimensions, arm, budget)
                })?;
            }
            // Match completes every arm expression before Repeat drains its
            // outcomes. Prepare the independent Next/Finish publications in
            // that authored outcome order, always borrowing this old head.
            let mut delta = None;
            let mut arms = 0..2;
            loop {
                tx.tick(2)?;
                let Some(arm) = arms.next() else {
                    break;
                };
                if arm == order.next_arm {
                    let prepared = tx.session.run(tx.base + tx.staged, at, |budget| {
                        prepare_delta(head, &working.value, budget)
                    })?;
                    tx.reserve(prepared.metadata_bytes())?;
                    delta = Some(prepared);
                } else {
                    let same = if let Some(previous) = previous {
                        let checked = tx.session.run(tx.base + tx.staged, at, |budget| {
                            equality::exact_value(previous, finish_value, budget)
                        })?;
                        *checked.value()
                    } else {
                        false
                    };
                    if !same {
                        // Candidate workspace and its retained receipt are part
                        // of the first authored projection, before its builder
                        // callback begins. Restore the enclosing join span even
                        // when candidate admission refuses.
                        let enclosing = tx.at;
                        if previous.is_none() {
                            tx.at = order.finish.span;
                        }
                        let candidate = tx.candidate(|budget| {
                            if let Some(previous) = previous {
                                build_value(Input::Join(Some(previous), finish_value), budget)
                                    .map(Owner::Value)
                            } else {
                                copy_value(finish_value, budget).map(Owner::Value)
                            }
                        });
                        tx.at = enclosing;
                        let candidate = candidate?;
                        let Owner::Value(value) = candidate.value() else {
                            unreachable!("Finish Value candidate");
                        };
                        let unchanged = if let Some(previous) = previous {
                            let checked = tx.session.run(tx.base + tx.staged, at, |budget| {
                                equality::exact_value(previous, value, budget)
                            })?;
                            *checked.value()
                        } else {
                            false
                        };
                        if unchanged {
                            let teardown = tx
                                .session
                                .run(tx.base + tx.staged, at, |budget| shape(value, budget))?;
                            tx.tick(teardown.value().teardown)?;
                            drop(candidate);
                        } else {
                            finished_candidate = Some(candidate);
                        }
                    }
                    if finished_candidate.is_some()
                        && let Some(previous) = previous
                    {
                        let checked = tx
                            .session
                            .run(tx.base + tx.staged, at, |budget| shape(previous, budget))?;
                        finish_drop = checked.value().teardown;
                    }
                }
            }
            let delta = delta.expect("one admitted Next outcome");
            let placement = if finished_candidate.is_some() && working.value.finished.is_none() {
                Some(this.placement(tx)?)
            } else {
                None
            };
            if finished_candidate.is_some()
                && let Some(id) = working.value.finished
            {
                tx.tick(4)?;
                if this.owner(id, at)?.value().kind() != 0 {
                    return Err(failure(at));
                }
            }
            tx.tick(
                8usize
                    .saturating_add(delta.value().commit_work)
                    .saturating_add(finish_drop),
            )?;
            let grew = delta.value().grew;
            let added = delta.value().backing;
            // All admitted candidates, placement growth, old payload teardown
            // and commit controls precede either owner/dimension publication.
            if let Some(candidate) = finished_candidate {
                if let Some(id) = working.value.finished {
                    this.commit_replace(id, candidate);
                } else {
                    working.value.finished =
                        Some(this.commit(candidate, placement.expect("admitted Finish placement")));
                }
            }
            let mut updates = delta.value.values.into_iter().peekable();
            if updates.peek().is_some() {
                let owner = this.slots[working.value.value.index]
                    .owner
                    .as_mut()
                    .expect("private routing head owner");
                let Owner::Value(value) = &mut owner.value else {
                    unreachable!("private routing Value");
                };
                for (ordinal, child) in value.fields.values_mut().enumerate() {
                    if updates.peek().is_some_and(|delta| delta.ordinal == ordinal) {
                        let delta = updates.next().expect("prepared ordinal update");
                        *child = delta.value;
                        working.value.dimensions[ordinal] = delta.shape;
                    }
                }
                // Retain the old complete allocation high-water. Only the
                // new independent descendant backing joins that receipt; the
                // transient Delta Vec drops and no field tree/key is replaced.
                owner.metadata_bytes += added;
                owner.peak_metadata_bytes = owner.peak_metadata_bytes.max(owner.metadata_bytes);
                this.retained += added;
            }
            working.peak_metadata_bytes = working.peak_metadata_bytes.max(tx.peak - external);
            Ok(grew)
        })
    }

    pub(in crate::elaboration::task_ownership) fn complete_record_routes(
        &mut self,
        working: &mut Option<AdmittedTask<RoutingHead<'_, '_>>>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(round_workspace())?;
            tx.tick(7)?;
            let head = working.as_ref().ok_or_else(|| failure(at))?.value();
            let finished = head.finished.ok_or_else(|| failure(at))?;
            this.value(head.value, at)?;
            this.value(finished, at)?;
            let growth = Growth::new(&this.free, 1, tx)?;
            // The record root owns each field entry as well as its header.
            let mut teardown = 8usize.saturating_add(head.dimensions.len());
            let mut dimensions = head.dimensions.iter();
            loop {
                tx.tick(2)?;
                let Some(dimension) = dimensions.next() else {
                    break;
                };
                teardown = teardown.saturating_add(dimension.teardown);
            }
            tx.tick(2usize.saturating_add(teardown))?;
            let head = working.take().expect("admitted exclusive head").value;
            this.retained += growth.commit(&mut this.free);
            let owner = this.slots[head.value.index]
                .owner
                .take()
                .expect("private routing owner");
            this.retained -= owner.backing_bytes();
            drop(owner);
            this.free.push(head.value.index);
            Ok(finished)
        })
    }

    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn routing_value<'input>(
        &'input self,
        working: &RoutingHead<'_, '_>,
        at: Span,
    ) -> Result<&'input Value<'a, 'm>, Diagnostic> {
        self.value(working.value, at)
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn routing_finished<'input>(
        &'input self,
        working: &RoutingHead<'_, '_>,
        at: Span,
    ) -> Result<Option<&'input Value<'a, 'm>>, Diagnostic> {
        working.finished.map(|id| self.value(id, at)).transpose()
    }
}

#[cfg(test)]
mod tests;
