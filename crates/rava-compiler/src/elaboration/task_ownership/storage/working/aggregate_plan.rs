//! Pure aggregates borrow retained operands until one complete candidate exists.
use super::*;
use building::{BuiltValue, ValueBuilder};
use std::cmp::Ordering;

#[derive(Clone, Copy)]
enum Request<'expr> {
    Binding(usize),
    Project(usize, &'expr str),
}
impl<'expr> Request<'expr> {
    fn binding(self) -> usize {
        match self {
            Self::Binding(id) | Self::Project(id, _) => id,
        }
    }
    fn field(self) -> Option<&'expr str> {
        match self {
            Self::Binding(_) => None,
            Self::Project(_, name) => Some(name),
        }
    }
}
struct Pending<'expr> {
    expression: &'expr Expr,
    parent: Option<usize>,
    destination: Option<&'expr str>,
    depth: usize,
}
struct Operand<'expr> {
    expression: &'expr Expr,
    destination: Option<&'expr str>,
    relative_depth: usize,
    parent: Option<usize>,
    first: Option<usize>,
    last: Option<usize>,
    next: Option<usize>,
    request: Option<Request<'expr>>,
    visit_only: bool,
    duplicate: Option<usize>,
}
pub(in crate::elaboration::task_ownership) struct AggregateOrder<'expr> {
    expression: &'expr Expr,
    operands: Vec<Operand<'expr>>,
    requests: Vec<usize>,
    eligible: bool,
}
impl<'expr> AggregateOrder<'expr> {
    pub(in crate::elaboration::task_ownership) fn expression(&self) -> &'expr Expr {
        self.expression
    }
    pub(in crate::elaboration::task_ownership) fn eligible(&self) -> bool {
        self.eligible
    }
}
#[derive(Clone, Copy)]
struct FactShape {
    height: usize,
    nodes: usize,
}
impl Default for FactShape {
    fn default() -> Self {
        Self {
            height: 0,
            nodes: 1,
        }
    }
}
struct Resolved<'input, 'a, 'm> {
    input: Option<Input<'input, 'a, 'm>>,
    shape: FactShape,
}
struct Plan<'order, 'expr, 'input, 'a, 'm> {
    order: &'order AggregateOrder<'expr>,
    resolved: Vec<Resolved<'input, 'a, 'm>>,
}
type SyntaxWorkspace<'expr, 'scratch> = (
    [Vec<Pending<'expr>>; 2],
    [Vec<Operand<'expr>>; 2],
    [Vec<usize>; 4],
    [Pending<'expr>; 2],
    [Operand<'expr>; 2],
    [AggregateOrder<'expr>; 2],
    [&'scratch mut Vec<Pending<'expr>>; 2],
    &'scratch mut Vec<Operand<'expr>>,
    &'scratch mut [Operand<'expr>],
    [Option<usize>; 4],
    &'expr Expr,
    &'scratch mut Budget,
    [&'expr str; 3],
    [Option<Request<'expr>>; 2],
    std::iter::Rev<slice::Iter<'expr, (String, Expr)>>,
    std::iter::Rev<slice::Iter<'expr, Expr>>,
    Option<&'expr (String, Expr)>,
    Option<&'expr Expr>,
    std::iter::Enumerate<slice::Iter<'scratch, Operand<'expr>>>,
    Option<(usize, &'scratch Operand<'expr>)>,
    [Span; 3],
    [usize; 24],
    Ordering,
    Result<AggregateOrder<'expr>, Diagnostic>,
    Result<bool, Diagnostic>,
    Result<Ordering, Diagnostic>,
);
struct ShapeFrame<'input, 'a, 'm> {
    fields: Option<btree_map::Values<'input, String, Value<'a, 'm>>>,
    items: slice::Iter<'input, Value<'a, 'm>>,
    closures: slice::Iter<'input, Closure<'a, 'm>>,
    captures: Option<btree_map::Values<'input, usize, Value<'a, 'm>>>,
    generics: slice::Iter<'input, Value<'a, 'm>>,
    phase: u8,
}
type PreparationWorkspace<'order, 'expr, 'input, 'a, 'm> = (
    [Vec<Resolved<'input, 'a, 'm>>; 2],
    [Vec<ShapeFrame<'input, 'a, 'm>>; 2],
    [ShapeFrame<'input, 'a, 'm>; 2],
    [Resolved<'input, 'a, 'm>; 2],
    [FactShape; 3],
    [Plan<'order, 'expr, 'input, 'a, 'm>; 2],
    &'order AggregateOrder<'expr>,
    &'input Environment<'a, 'm>,
    &'input mut Budget,
    &'input mut [Resolved<'input, 'a, 'm>],
    btree_map::Iter<'input, String, Value<'a, 'm>>,
    Option<(&'input String, &'input Value<'a, 'm>)>,
    Option<&'input Value<'a, 'm>>,
    Option<&'input Closure<'a, 'm>>,
    Option<Input<'input, 'a, 'm>>,
    std::ops::Range<usize>,
    Option<usize>,
    [Option<&'expr str>; 2],
    [Span; 3],
    [usize; 24],
    [bool; 3],
    Ordering,
    Result<Option<Plan<'order, 'expr, 'input, 'a, 'm>>, Diagnostic>,
    Result<FactShape, Diagnostic>,
    Result<bool, Diagnostic>,
    Result<Ordering, Diagnostic>,
);
type ConstructionFrame<'order, 'expr, 'input, 'build, 'a, 'm> = (
    &'input Plan<'order, 'expr, 'input, 'a, 'm>,
    &'input Operand<'expr>,
    &'input mut ValueBuilder<'build, 'a, 'm>,
    [BuiltValue<'build, 'a, 'm>; 3],
    [Option<BuiltValue<'build, 'a, 'm>>; 2],
    [Option<usize>; 2],
    [usize; 4],
    Span,
    [Result<BuiltValue<'build, 'a, 'm>, Diagnostic>; 3],
);
fn syntax_workspace() -> usize {
    size_of::<SyntaxWorkspace<'_, '_>>()
}
fn preparation_workspace() -> usize {
    size_of::<PreparationWorkspace<'_, '_, '_, '_, '_>>()
}
fn construction_workspace() -> usize {
    // The last refused constructor owns its frame before the depth guard.
    (MAX_TYPE_DEPTH + 2) * size_of::<ConstructionFrame<'_, '_, '_, '_, '_, '_>>()
}
fn operation_workspace() -> usize {
    size_of::<[AdmittedTask<Option<Plan<'_, '_, '_, '_, '_>>>; 2]>()
        + size_of::<Result<AdmittedTask<Owner<'_, '_>>, Diagnostic>>()
        + size_of::<[usize; 4]>()
        + size_of::<[Span; 2]>()
        + size_of::<&Environment<'_, '_>>()
        + size_of::<&AggregateOrder<'_>>()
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
fn grow_plan<T>(values: &mut Vec<T>, budget: &mut Budget) -> Result<(), Diagnostic> {
    budget.tick(1)?;
    if values.len() < values.capacity() {
        return Ok(());
    }
    let old = values.capacity() * size_of::<T>();
    let next = values.capacity().saturating_mul(2).max(4);
    let mut replacement = budget.vector(next)?;
    budget.tick(
        values
            .len()
            .saturating_mul(size_of::<T>().div_ceil(size_of::<usize>()))
            + 8,
    )?;
    replacement.append(values);
    let previous = std::mem::replace(values, replacement);
    drop(previous);
    budget.release(old);
    Ok(())
}
fn aggregate(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Construct { .. } | Kind::Record(_) | Kind::List(_) | Kind::Pair(..)
    )
}
fn eligibility<'expr>(
    expression: &'expr Expr,
    depth: usize,
    budget: &mut Budget,
) -> Result<Option<Vec<Operand<'expr>>>, Diagnostic> {
    let mut operands: Vec<Operand<'expr>> = Vec::new();
    let mut pending = Vec::new();
    grow_plan(&mut pending, budget)?;
    pending.push(Pending {
        expression,
        parent: None,
        destination: None,
        depth,
    });
    while let Some(entry) = pending.pop() {
        let at = entry.expression.span;
        let accepted = with_source(budget, at, |budget| {
            budget.tick(3)?;
            let visit_only = entry.parent.is_some_and(|parent| {
                matches!(operands[parent].expression.kind, Kind::Project(..))
            });
            let request = match &entry.expression.kind {
                Kind::Binding(binding) => Some(Request::Binding(binding.id)),
                Kind::Project(input, name, _) => {
                    let Kind::Binding(binding) = &input.kind else {
                        return Ok(false);
                    };
                    Some(Request::Project(binding.id, name))
                }
                Kind::Literal(_)
                | Kind::Construct { .. }
                | Kind::Record(_)
                | Kind::List(_)
                | Kind::Pair(..)
                | Kind::Unary(..) => None,
                Kind::Binary(operation, ..)
                    if !matches!(operation, ast::Binary::And | ast::Binary::Or) =>
                {
                    None
                }
                _ => return Ok(false),
            };
            grow_plan(&mut operands, budget)?;
            budget.tick(7)?;
            let index = operands.len();
            operands.push(Operand {
                expression: entry.expression,
                destination: entry.destination,
                relative_depth: entry.depth,
                parent: entry.parent,
                first: None,
                last: None,
                next: None,
                request: if visit_only { None } else { request },
                visit_only,
                duplicate: None,
            });
            if let Some(parent) = entry.parent {
                budget.tick(5)?;
                if let Some(previous) = operands[parent].last {
                    operands[previous].next = Some(index);
                } else {
                    operands[parent].first = Some(index);
                }
                operands[parent].last = Some(index);
            }
            let mut push = |child, destination| -> Result<(), Diagnostic> {
                grow_plan(&mut pending, budget)?;
                budget.tick(4)?;
                pending.push(Pending {
                    expression: child,
                    parent: Some(index),
                    destination,
                    depth: entry.depth.saturating_add(1),
                });
                Ok(())
            };
            match &entry.expression.kind {
                Kind::Record(fields) => {
                    for (name, child) in fields.iter().rev() {
                        push(child, Some(name.as_str()))?;
                    }
                }
                Kind::List(items) => {
                    for child in items.iter().rev() {
                        push(child, None)?;
                    }
                }
                Kind::Pair(left, right) => {
                    push(right, Some("right"))?;
                    push(left, Some("left"))?;
                }
                Kind::Binary(_, left, right) => {
                    push(right, None)?;
                    push(left, None)?;
                }
                Kind::Construct {
                    payload: Some(child),
                    ..
                }
                | Kind::Unary(_, child)
                | Kind::Project(child, ..) => push(child, None)?,
                _ => {}
            }
            Ok(true)
        })?;
        // Eligibility precedes authored execution depth checks. A reached
        // unsupported child chooses the unchanged continuation, including when
        // an unreachable later checked expression exceeds the depth bound.
        budget.tick(1)?;
        if !accepted {
            drop(pending);
            drop(operands);
            return Ok(None);
        }
    }
    drop(pending);
    Ok(Some(operands))
}
fn request_order(
    left: Request<'_>,
    right: Request<'_>,
    budget: &mut Budget,
) -> Result<Ordering, Diagnostic> {
    budget.tick(3)?;
    let order = left.binding().cmp(&right.binding());
    if order != Ordering::Equal {
        return Ok(order);
    }
    budget.tick(2)?;
    match (left.field(), right.field()) {
        (Some(left), Some(right)) => equality::text_order(left, right, budget),
        (None, None) => Ok(Ordering::Equal),
        (None, Some(_)) => Ok(Ordering::Less),
        (Some(_), None) => Ok(Ordering::Greater),
    }
}
fn sorted_requests(
    operands: &[Operand<'_>],
    budget: &mut Budget,
) -> Result<Vec<usize>, Diagnostic> {
    let mut order = Vec::new();
    for (index, operand) in operands.iter().enumerate() {
        budget.tick(2)?;
        if operand.request.is_some() {
            grow_plan(&mut order, budget)?;
            order.push(index);
        }
    }
    let mut scratch = budget.vector(order.len())?;
    budget.tick(order.len())?;
    scratch.resize(order.len(), 0);
    let mut width = 1usize;
    while width < order.len() {
        let mut start = 0;
        while start < order.len() {
            budget.tick(4)?;
            let middle = start.saturating_add(width).min(order.len());
            let end = middle.saturating_add(width).min(order.len());
            let (mut left, mut right, mut target) = (start, middle, start);
            while target < end {
                budget.tick(5)?;
                let take_left = if left == middle {
                    false
                } else if right == end {
                    true
                } else {
                    request_order(
                        operands[order[left]].request.expect("sorted request"),
                        operands[order[right]].request.expect("sorted request"),
                        budget,
                    )? != Ordering::Greater
                };
                scratch[target] = if take_left {
                    let value = order[left];
                    left += 1;
                    value
                } else {
                    let value = order[right];
                    right += 1;
                    value
                };
                target += 1;
            }
            start = end;
        }
        budget.tick(3)?;
        std::mem::swap(&mut order, &mut scratch);
        width = width.saturating_mul(2);
    }
    drop(scratch);
    Ok(order)
}
fn duplicate_fields(operands: &mut [Operand<'_>], budget: &mut Budget) -> Result<(), Diagnostic> {
    for parent in 0..operands.len() {
        budget.tick(3)?;
        if !matches!(operands[parent].expression.kind, Kind::Record(_)) {
            continue;
        }
        let at = operands[parent].expression.span;
        with_source(budget, at, |budget| {
            let first = operands[parent].first;
            let mut child = first;
            while let Some(index) = child {
                budget.tick(3)?;
                let name = operands[index].destination.expect("record destination");
                let mut previous = first;
                while previous != Some(index) {
                    budget.tick(3)?;
                    let prior = previous.expect("earlier written field");
                    let earlier = operands[prior].destination.expect("record destination");
                    if equality::text_order(earlier, name, budget)? == Ordering::Equal {
                        operands[parent].duplicate = Some(index);
                        return Ok(());
                    }
                    previous = operands[prior].next;
                }
                child = operands[index].next;
            }
            Ok(())
        })?;
    }
    Ok(())
}
fn prepare_order<'expr>(
    expression: &'expr Expr,
    budget: &mut Budget,
) -> Result<AggregateOrder<'expr>, Diagnostic> {
    let before = budget.used;
    budget.reserve(syntax_workspace())?;
    budget.tick(1)?;
    let operands = if aggregate(&expression.kind) {
        eligibility(expression, 0, budget)?
    } else {
        None
    };
    let order = if let Some(mut operands) = operands {
        let requests = sorted_requests(&operands, budget)?;
        duplicate_fields(&mut operands, budget)?;
        AggregateOrder {
            expression,
            operands,
            requests,
            eligible: true,
        }
    } else {
        AggregateOrder {
            expression,
            operands: Vec::new(),
            requests: Vec::new(),
            eligible: false,
        }
    };
    let retained = order.operands.capacity() * size_of::<Operand<'_>>()
        + order.requests.capacity() * size_of::<usize>();
    // Every temporary stack/sort owner dropped before syntax scratch settles.
    budget.release(budget.used - before - retained);
    Ok(order)
}
impl Session<'_> {
    pub(in crate::elaboration::task_ownership) fn aggregate_order<'expr>(
        &mut self,
        expression: &'expr Expr,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<AggregateOrder<'expr>>, Diagnostic> {
        self.run(retained, at, |budget| prepare_order(expression, budget))
    }
}
fn resolve<'input, 'a, 'm>(
    environment: &'input Environment<'a, 'm>,
    order: &AggregateOrder<'_>,
    resolved: &mut [Resolved<'input, 'a, 'm>],
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    let mut index = 0;
    while index < order.requests.len() {
        budget.tick(3)?;
        let binding = order.operands[order.requests[index]]
            .request
            .expect("binding group")
            .binding();
        budget.numeric_lookup(environment.len())?;
        let Some(parent) = environment.get(&binding) else {
            return Ok(false);
        };
        let mut fields = parent.fields.iter();
        let mut current = None;
        let mut exhausted = false;
        loop {
            budget.tick(3)?;
            if index == order.requests.len() {
                break;
            }
            let ordinal = order.requests[index];
            let operand = &order.operands[ordinal];
            let request = operand.request.expect("binding request");
            if request.binding() != binding {
                break;
            }
            with_source(budget, operand.expression.span, |budget| {
                budget.tick(3)?;
                resolved[ordinal].input = Some(if let Some(field) = request.field() {
                    let selected = loop {
                        budget.tick(2)?;
                        if current.is_none() && !exhausted {
                            current = fields.next();
                            exhausted = current.is_none();
                        }
                        let Some((name, value)) = current else {
                            break None;
                        };
                        match equality::text_order(name, field, budget)? {
                            Ordering::Less => current = None,
                            Ordering::Equal => break Some(value),
                            Ordering::Greater => break None,
                        }
                    };
                    Input::Project { selected, parent }
                } else {
                    Input::Copy(parent)
                });
                Ok(())
            })?;
            index += 1;
        }
    }
    Ok(true)
}
impl<'input, 'a, 'm> ShapeFrame<'input, 'a, 'm> {
    fn new(value: Option<&'input Value<'a, 'm>>, budget: &mut Budget) -> Result<Self, Diagnostic> {
        budget.tick(5)?;
        Ok(Self {
            fields: value.map(|v| v.fields.values()),
            items: value.map_or(&[][..], |v| v.items.as_slice()).iter(),
            closures: value.map_or(&[][..], |v| v.closures.as_slice()).iter(),
            captures: None,
            generics: [].iter(),
            phase: 0,
        })
    }
    fn next(&mut self, budget: &mut Budget) -> Result<Option<&'input Value<'a, 'm>>, Diagnostic> {
        loop {
            budget.tick(3)?;
            match self.phase {
                0 => {
                    budget.tick(2)?;
                    if let Some(value) = self.fields.as_mut().and_then(|v| v.next()) {
                        return Ok(Some(value));
                    }
                    self.phase = 1;
                }
                1 => {
                    budget.tick(2)?;
                    if let Some(value) = self.items.next() {
                        return Ok(Some(value));
                    }
                    self.phase = 2;
                }
                _ => {
                    budget.tick(2)?;
                    if let Some(value) = self.captures.as_mut().and_then(|v| v.next()) {
                        return Ok(Some(value));
                    }
                    budget.tick(2)?;
                    if let Some(value) = self.generics.next() {
                        return Ok(Some(value));
                    }
                    budget.tick(2)?;
                    let Some(closure) = self.closures.next() else {
                        return Ok(None);
                    };
                    budget.tick(3)?;
                    self.captures = Some(closure.captures.values());
                    self.generics = closure.generic_facts.iter();
                }
            }
        }
    }
}
fn borrowed_shape(input: Input<'_, '_, '_>, budget: &mut Budget) -> Result<FactShape, Diagnostic> {
    let selected = match input {
        Input::Copy(v) => Some(v),
        Input::Project { selected, .. } => selected,
        Input::Join(..) => unreachable!("pure input"),
    };
    let mut frames = Vec::new();
    let mut shape = FactShape::default();
    grow_plan(&mut frames, budget)?;
    frames.push(ShapeFrame::new(selected, budget)?);
    loop {
        let next = frames.last_mut().expect("shape root").next(budget)?;
        if let Some(value) = next {
            budget.tick(3)?;
            let depth = frames.len();
            if depth > MAX_TYPE_DEPTH {
                return Err(budget.failure("task capture type levels", MAX_TYPE_DEPTH, depth));
            }
            shape.nodes += 1;
            if shape.nodes > MAX_MATERIALIZED_TYPE_NODES {
                return Err(budget.failure(
                    "task capture nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    shape.nodes,
                ));
            }
            shape.height = shape.height.max(depth);
            grow_plan(&mut frames, budget)?;
            frames.push(ShapeFrame::new(Some(value), budget)?);
        } else {
            budget.tick(2)?;
            frames.pop();
            if frames.is_empty() {
                let bytes = frames.capacity() * size_of::<ShapeFrame<'_, '_, '_>>();
                drop(frames);
                budget.release(bytes);
                return Ok(shape);
            }
        }
    }
}
fn validate_visits(
    order: &AggregateOrder<'_>,
    resolved: &mut [Resolved<'_, '_, '_>],
    depth: usize,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let mut ordinal = 0usize;
    let mut entering = true;
    loop {
        let operand = &order.operands[ordinal];
        if entering {
            with_source(budget, operand.expression.span, |budget| {
                // The caller already admitted the root Expr visit.
                budget.tick(if ordinal == 0 { 1 } else { 2 })?;
                let observed = depth.saturating_add(operand.relative_depth);
                if observed > 512 {
                    return Err(budget.failure("task checked IR levels", 512, observed));
                }
                Ok(())
            })?;
            budget.tick(2)?;
            if let Some(child) = operand.first {
                ordinal = child;
                continue;
            }
        }
        let shape = with_source(budget, operand.expression.span, |budget| {
            budget.tick(3)?;
            if let Some(input) = resolved[ordinal].input {
                return borrowed_shape(input, budget);
            }
            let mut shape = FactShape::default();
            if aggregate(&operand.expression.kind) && !operand.visit_only {
                let mut child = operand.first;
                loop {
                    budget.tick(3)?;
                    let Some(index) = child else {
                        break;
                    };
                    let child_shape = resolved[index].shape;
                    let height = child_shape.height + 1;
                    if height > MAX_TYPE_DEPTH {
                        return Err(budget.failure(
                            "task capture type levels",
                            MAX_TYPE_DEPTH,
                            MAX_TYPE_DEPTH + 1,
                        ));
                    }
                    shape.height = shape.height.max(height);
                    shape.nodes = shape.nodes.saturating_add(child_shape.nodes);
                    if shape.nodes > MAX_MATERIALIZED_TYPE_NODES {
                        return Err(budget.failure(
                            "task capture nodes",
                            MAX_MATERIALIZED_TYPE_NODES,
                            MAX_MATERIALIZED_TYPE_NODES + 1,
                        ));
                    }
                    budget.tick(1)?;
                    if operand.duplicate == Some(index) {
                        return Err(interface_concepts::reference_failure(
                            "task fact construction",
                            "A constructed field needs a unique name.",
                            budget.at,
                        ));
                    }
                    child = order.operands[index].next;
                }
            }
            Ok(shape)
        })?;
        budget.tick(3)?;
        resolved[ordinal].shape = shape;
        if let Some(next) = operand.next {
            ordinal = next;
            entering = true;
        } else if let Some(parent) = operand.parent {
            ordinal = parent;
            entering = false;
        } else {
            return Ok(());
        }
    }
}
fn prepare<'order, 'expr, 'input, 'a, 'm>(
    environment: &'input Environment<'a, 'm>,
    order: &'order AggregateOrder<'expr>,
    depth: usize,
    budget: &mut Budget,
) -> Result<Option<Plan<'order, 'expr, 'input, 'a, 'm>>, Diagnostic> {
    let before = budget.used;
    budget.reserve(preparation_workspace())?;
    budget.tick(1)?;
    if !order.eligible {
        budget.release(budget.used - before);
        return Ok(None);
    }
    let mut resolved = budget.vector(order.operands.len())?;
    budget.tick(order.operands.len().saturating_mul(2))?;
    for _ in 0..order.operands.len() {
        resolved.push(Resolved {
            input: None,
            shape: FactShape::default(),
        });
    }
    if !resolve(environment, order, &mut resolved, budget)? {
        drop(resolved);
        budget.release(budget.used - before);
        return Ok(None);
    }
    validate_visits(order, &mut resolved, depth, budget)?;
    let plan = Plan { order, resolved };
    let retained = plan.resolved.capacity() * size_of::<Resolved<'_, '_, '_>>();
    // Every borrowed shape frame/cursor drops before runtime scratch settles.
    budget.release(budget.used - before - retained);
    Ok(Some(plan))
}
fn construct<'build, 'a, 'm>(
    plan: &Plan<'_, '_, '_, 'a, 'm>,
    index: usize,
    depth: usize,
    builder: &mut ValueBuilder<'build, 'a, 'm>,
) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
    builder.charge(2)?;
    let operand = &plan.order.operands[index];
    builder.with_source(operand.expression.span, |builder| {
        if let Some(input) = plan.resolved[index].input {
            return match input {
                Input::Copy(v) => builder.copy(v, depth),
                Input::Project { selected, parent } => builder.projected(parent, selected, depth),
                Input::Join(..) => unreachable!("pure input"),
            };
        }
        let mut value = builder.empty(depth)?;
        if aggregate(&operand.expression.kind) {
            let mut next = operand.first;
            loop {
                builder.charge(2)?;
                let Some(index) = next else {
                    break;
                };
                let child = &plan.order.operands[index];
                let mut built = Some(construct(plan, index, depth + 1, builder)?);
                if let Some(name) = child.destination {
                    builder.field(&mut value, name, &mut built)?;
                } else {
                    builder.item(&mut value, &mut built)?;
                }
                next = child.next;
            }
        }
        Ok(value)
    })
}
impl<'a, 'm> TransferScratch<'a, 'm> {
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::elaboration::task_ownership) fn pure_aggregate(
        &mut self,
        environment: ScratchId,
        expression: &Expr,
        depth: usize,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        let order = session.aggregate_order(expression, external + self.metadata_bytes(), at)?;
        self.pure_aggregate_ordered(
            environment,
            order.value(),
            depth,
            external + order.metadata_bytes(),
            at,
            session,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub(in crate::elaboration::task_ownership) fn pure_aggregate_ordered(
        &mut self,
        environment: ScratchId,
        order: &AggregateOrder<'_>,
        depth: usize,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(operation_workspace())?;
            tx.tick(3)?;
            let input = this.environment(environment, at)?;
            let plan = tx.session.run(tx.base + tx.staged, at, |budget| {
                prepare(input, order, depth, budget)
            })?;
            let plan_bytes = plan.metadata_bytes();
            tx.reserve(plan_bytes)?;
            if plan.value().is_none() {
                drop(plan);
                tx.staged = tx.staged.checked_sub(plan_bytes).expect("admitted plan");
                return Ok(None);
            }
            tx.reserve(construction_workspace())?;
            let candidate = tx.candidate(|budget| {
                building::value(budget, |builder| {
                    let value = construct(
                        plan.value().as_ref().expect("eligible aggregate"),
                        0,
                        0,
                        builder,
                    )?;
                    builder.complete_value(value)
                })
                .map(Owner::Value)
            })?;
            drop(plan);
            tx.staged = tx.staged.checked_sub(plan_bytes).expect("admitted plan");
            this.publish(candidate, tx).map(Some)
        })
    }
}
#[cfg(test)]
mod tests;
