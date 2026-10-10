//! Complete checked-body preorder gives dependency edges stable source roles.
use super::*;

// Same structural rule as the frozen checked-row receipt. Body and Arm are
// cursor wrappers; at most two wrappers lie between Statement/Expr frames.
const MAX_DEPTH: usize = 512;
const FRAMES: usize = 3 * MAX_DEPTH + 1;

#[derive(Clone, Copy)]
pub(super) struct CallRole {
    pub(super) owner: FunctionKey,
    pub(super) ordinal: usize,
    pub(super) span: Span,
}
pub(super) struct BorrowedCall<'a> {
    pub(super) expression: &'a Expr,
    pub(super) role: CallRole,
}
pub(super) struct RoleIndex<'a> {
    pub(super) owner: FunctionKey,
    pub(super) calls: Vec<BorrowedCall<'a>>,
    pub(super) index: BTreeMap<usize, usize>,
}
impl RoleIndex<'_> {
    pub(super) fn backing(&self) -> usize {
        self.calls.capacity() * size_of::<BorrowedCall<'_>>()
            + storage::tree_bytes::<usize, usize>(self.index.len())
    }
    pub(super) fn find(
        &self,
        owner: FunctionKey,
        needle: &Expr,
        tx: &mut Transaction,
    ) -> Result<CallRole, Diagnostic> {
        tx.reserve(size_of::<QueryWorkspace<'_>>())?;
        let result = self.find_inner(owner, needle, tx);
        tx.release(size_of::<QueryWorkspace<'_>>());
        result
    }
    fn find_inner(
        &self,
        owner: FunctionKey,
        needle: &Expr,
        tx: &mut Transaction,
    ) -> Result<CallRole, Diagnostic> {
        tx.tick(1)?;
        if owner != self.owner {
            return Err(failure(needle.span));
        }
        tx.lookup(self.index.len())?;
        let address = std::ptr::from_ref(needle) as usize;
        let slot = *self
            .index
            .get(&address)
            .ok_or_else(|| failure(needle.span))?;
        tx.tick(1)?;
        let call = self.calls.get(slot).ok_or_else(|| failure(needle.span))?;
        tx.tick(1)?;
        if !std::ptr::eq(call.expression, needle) || call.role.owner != owner {
            return Err(failure(needle.span));
        }
        Ok(call.role)
    }
}
#[derive(Clone, Copy)]
enum Node<'a> {
    Body(&'a [Statement]),
    Statement(&'a Statement),
    Expr(&'a Expr),
    Arm(&'a Arm),
}
impl Node<'_> {
    fn structural(self) -> bool {
        matches!(self, Self::Statement(_) | Self::Expr(_))
    }
    fn child(self, index: usize) -> Option<Self> {
        match self {
            Self::Body(body) => body.get(index).map(Self::Statement),
            Self::Statement(statement) => match statement {
                Statement::Let(_, value)
                | Statement::Return(value)
                | Statement::Yield(value, _)
                | Statement::Perform(value) => (index == 0).then_some(Self::Expr(value)),
                Statement::Exit { value, .. } => (index == 0)
                    .then_some(value.as_ref())
                    .flatten()
                    .map(Self::Expr),
                Statement::ForEach { input, body, .. } => match index {
                    0 => Some(Self::Expr(input)),
                    1 => Some(Self::Body(body)),
                    _ => None,
                },
            },
            Self::Arm(arm) => {
                if let Some(guard) = &arm.guard {
                    match index {
                        0 => Some(Self::Expr(guard)),
                        1 => Some(Self::Body(&arm.body)),
                        _ => None,
                    }
                } else {
                    (index == 0).then_some(Self::Body(&arm.body))
                }
            }
            Self::Expr(value) => match &value.kind {
                Kind::Missing(_) | Kind::Literal(_) | Kind::Binding(_) => None,
                Kind::Construct { payload, .. } => (index == 0)
                    .then_some(payload.as_deref())
                    .flatten()
                    .map(Self::Expr),
                Kind::Record(fields) => fields.get(index).map(|(_, value)| Self::Expr(value)),
                Kind::List(items) => items.get(index).map(Self::Expr),
                Kind::Project(value, _, _)
                | Kind::Unary(_, value)
                | Kind::Coerce(value)
                | Kind::Propagate(value, _) => (index == 0).then_some(Self::Expr(value)),
                Kind::Pair(left, right) | Kind::Binary(_, left, right) => match index {
                    0 => Some(Self::Expr(left)),
                    1 => Some(Self::Expr(right)),
                    _ => None,
                },
                Kind::Call { target, arguments } => {
                    let offset = if let Target::Local(value) = target {
                        if index == 0 {
                            return Some(Self::Expr(value));
                        }
                        1
                    } else {
                        0
                    };
                    arguments
                        .get(index - offset)
                        .map(|(_, value)| Self::Expr(value))
                }
                Kind::Function { target, .. } => {
                    if let Target::Local(value) = target {
                        (index == 0).then_some(Self::Expr(value))
                    } else {
                        None
                    }
                }
                Kind::Conditional(condition, yes, no) => match index {
                    0 => Some(Self::Expr(condition)),
                    1 => Some(Self::Expr(yes)),
                    2 => Some(Self::Expr(no)),
                    _ => None,
                },
                Kind::Match { subject, arms, .. } => {
                    if index == 0 {
                        Some(Self::Expr(subject))
                    } else {
                        arms.get(index - 1).map(Self::Arm)
                    }
                }
                Kind::Pipeline {
                    initial,
                    stages,
                    result,
                    ..
                } => {
                    if index == 0 {
                        Some(Self::Expr(initial))
                    } else if index == stages.len() + 1 {
                        Some(Self::Expr(result))
                    } else {
                        stages.get(index - 1).map(|(_, value)| Self::Expr(value))
                    }
                }
                Kind::Repeat { initial, body, .. } => match index {
                    0 => Some(Self::Expr(initial)),
                    1 => Some(Self::Body(body)),
                    _ => None,
                },
                Kind::Extract(input, index_value) => {
                    if let Some(value) = index_value {
                        match index {
                            0 => Some(Self::Expr(value)),
                            1 => Some(Self::Expr(input)),
                            _ => None,
                        }
                    } else {
                        (index == 0).then_some(Self::Expr(input))
                    }
                }
            },
        }
    }
}
#[derive(Clone, Copy)]
struct Frame<'a> {
    node: Node<'a>,
    next: usize,
    structural_depth: usize,
}
// Complete static walk, pending call/growth owners, and finite cursor/borrow
// headers. The RoleIndex candidate header stays admitted through its transfer.
type WalkWorkspace<'a> = (
    [Frame<'a>; FRAMES],
    Frame<'a>,
    Option<Node<'a>>,
    BorrowedCall<'a>,
    VectorGrowth<BorrowedCall<'a>>,
    TaskFunction<'a, 'a>,
    [usize; 7], // depth/ordinal/descent/address/slot/old backing/tree growth
    [&'a (); 4],
);
type QueryWorkspace<'a> = (
    FunctionKey,
    &'a Expr,
    &'a RoleIndex<'a>,
    &'a BorrowedCall<'a>,
    [usize; 2], // address/slot
    CallRole,
    Result<CallRole, Diagnostic>,
);
pub(super) fn build<'a>(
    function: TaskFunction<'a, '_>,
    tx: &mut Transaction,
) -> Result<RoleIndex<'a>, Diagnostic> {
    let workspace = size_of::<WalkWorkspace<'_>>()
        + size_of::<Result<RoleIndex<'_>, Diagnostic>>().saturating_sub(size_of::<RoleIndex<'_>>());
    tx.reserve(size_of::<RoleIndex<'_>>() + workspace)?;
    let result = walk(function, tx);
    tx.release(workspace);
    result
}
fn walk<'a>(
    function: TaskFunction<'a, '_>,
    tx: &mut Transaction,
) -> Result<RoleIndex<'a>, Diagnostic> {
    let mut frames = [Frame {
        node: Node::Body(&function.body().body),
        next: 0,
        structural_depth: 0,
    }; FRAMES];
    let mut depth = 1;
    let mut ordinal = 0;
    let mut roles = RoleIndex {
        owner: function.key(),
        calls: Vec::new(),
        index: BTreeMap::new(),
    };
    tx.tick(1)?;
    while depth > 0 {
        tx.tick(1)?;
        let frame = &mut frames[depth - 1];
        let next = frame.node.child(frame.next);
        frame.next += 1;
        let Some(node) = next else {
            depth -= 1;
            continue;
        };
        let structural_depth = frame.structural_depth + usize::from(node.structural());
        if structural_depth > MAX_DEPTH {
            return Err(type_diagnostics::limit(
                "task capture checked body levels",
                MAX_DEPTH,
                structural_depth,
                "R058",
                tx.at,
            ));
        }
        tx.tick(1)?;
        if let Node::Expr(expression) = node
            && matches!(expression.kind, Kind::Call { .. } | Kind::Function { .. })
        {
            ordinal += 1;
            let before = roles.calls.capacity() * size_of::<BorrowedCall<'_>>();
            let growth = VectorGrowth::new(roles.calls.len(), roles.calls.capacity(), 1, tx)?;
            let tree_growth = storage::tree_bytes::<usize, usize>(roles.index.len() + 1)
                - storage::tree_bytes::<usize, usize>(roles.index.len());
            tx.reserve(tree_growth)?;
            tx.lookup(roles.index.len())?;
            let address = std::ptr::from_ref(expression) as usize;
            let slot = roles.calls.len();
            if growth.commit(&mut roles.calls) != 0 {
                tx.release(before);
            }
            tx.tick(1)?;
            if roles.index.insert(address, slot).is_some() {
                return Err(failure(expression.span));
            }
            roles.calls.push(BorrowedCall {
                expression,
                role: CallRole {
                    owner: roles.owner,
                    ordinal,
                    span: expression.span,
                },
            });
        }
        // The structural guard plus two-wrapper invariant admits this slot.
        frames[depth] = Frame {
            node,
            next: 0,
            structural_depth,
        };
        depth += 1;
    }
    // Publish only complete discovery: malformed later structure still refuses.
    Ok(roles)
}
