//! Path-sensitive affine ownership over verified SSA and aggregate views.
use super::*;
use crate::verification::Check as V;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tree {
    Whole(Type),
    Parts(Type, BTreeMap<usize, Tree>),
    Empty(Type),
    Dead(Type),
}
impl Tree {
    fn ty(&self) -> Type {
        match self {
            Self::Whole(t) | Self::Parts(t, _) | Self::Empty(t) | Self::Dead(t) => *t,
        }
    }
    fn live(&self) -> bool {
        match self {
            Self::Whole(_) => true,
            Self::Parts(_, parts) => parts.values().any(Self::live),
            _ => false,
        }
    }
    fn complete(&self) -> bool {
        match self {
            Self::Dead(_) => false,
            Self::Parts(_, parts) => parts.values().all(Self::complete),
            _ => true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct View {
    root: Register,
    path: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Condition {
    Case(View, usize, bool),
    Constant(bool),
}
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    roots: BTreeMap<Register, Tree>,
    views: BTreeMap<Register, View>,
    conditions: BTreeMap<Register, Condition>,
    consumed: BTreeSet<Register>,
}
struct Analysis<'a> {
    program: &'a VerifiedProgram,
    affine: BTreeSet<Type>,
    borrowed: BTreeMap<usize, BTreeSet<usize>>,
    infer: bool,
}
impl Analysis<'_> {
    fn initial(&self, ty: Type) -> Tree {
        if self.affine.contains(&ty) {
            Tree::Whole(ty)
        } else {
            Tree::Empty(ty)
        }
    }
    fn expand(&self, tree: &mut Tree) -> Result<(), VerificationError> {
        let Tree::Whole(ty) = tree else {
            return Ok(());
        };
        let ty = *ty;
        if self.program.type_name(ty).starts_with("Stream of ") {
            return Ok(());
        }
        let fields: Vec<_> = match ty {
            Type::Record(id) => self.program.records()[id.0]
                .fields
                .iter()
                .enumerate()
                .map(|(i, f)| (i, f.ty))
                .collect(),
            Type::Variant(id) => self.program.variants()[id.0]
                .cases
                .iter()
                .enumerate()
                .map(|(i, c)| (i, c.payload.unwrap_or(Type::Unit)))
                .collect(),
            _ => return Err(err(V::AffineScalarLayout)),
        };
        *tree = Tree::Parts(
            ty,
            fields
                .into_iter()
                .filter(|(_, t)| matches!(ty, Type::Variant(_)) || self.affine.contains(t))
                .map(|(i, t)| (i, self.initial(t)))
                .collect(),
        );
        Ok(())
    }
    fn subtree<'a>(
        &self,
        tree: &'a mut Tree,
        path: &[usize],
    ) -> Result<&'a mut Tree, VerificationError> {
        if path.len() > 256 {
            return Err(err(V::ResourceProjectionBudgetExceeded));
        }
        if path.is_empty() {
            return Ok(tree);
        }
        self.expand(tree)?;
        let Tree::Parts(_, fields) = tree else {
            return Err(err(V::ResourceViewFollowsAMovedOwner));
        };
        let child = fields
            .get_mut(&path[0])
            .ok_or_else(|| err(V::ResourceViewHasNoLivePayload))?;
        self.subtree(child, &path[1..])
    }
    fn view(&self, state: &State, r: Register) -> Result<View, VerificationError> {
        state.views.get(&r).cloned().ok_or_else(|| {
            err(V::MissingResourceOwner)
                .detail(format!("resource register {} has no owner", r.0))
                .subject(format!("register {}", r.0))
        })
    }
    fn take(
        &self,
        state: &mut State,
        r: Register,
        ty: Type,
        borrow: bool,
    ) -> Result<Tree, VerificationError> {
        if !self.affine.contains(&ty) {
            return Ok(Tree::Empty(ty));
        }
        let view = self.view(state, r)?;
        let root = state
            .roots
            .get_mut(&view.root)
            .ok_or_else(|| err(V::ResourceOwnerHasMoved))?;
        let tree = self.subtree(root, &view.path)?;
        if !tree.complete() {
            return Err(err(V::ResourceOwnerUsedAfterMoveOrClose));
        }
        if borrow {
            Ok(tree.clone())
        } else {
            let result = tree.clone();
            *tree = Tree::Dead(tree.ty());
            state.consumed.insert(view.root);
            Ok(result)
        }
    }
    fn widen(&self, tree: &mut Tree) {
        if tree.live()
            && tree.complete()
            && self.program.type_name(tree.ty()).starts_with("List of ")
        {
            *tree = Tree::Whole(tree.ty());
        } else if let Tree::Parts(_, parts) = tree {
            for child in parts.values_mut() {
                self.widen(child);
            }
        }
    }
    fn assign(&self, state: &mut State, r: Register, tree: Tree) -> Result<(), VerificationError> {
        if !self.affine.contains(&tree.ty()) {
            return Ok(());
        }
        if state.roots.get(&r).is_some_and(Tree::live) {
            return Err(err(V::ResourceOwnerOverwrittenWithoutConsumption));
        }
        state.views.retain(|_, v| v.root != r);
        state
            .conditions
            .retain(|_, v| !matches!(v,Condition::Case(view,..) if view.root==r));
        state.roots.insert(r, tree);
        state.views.insert(
            r,
            View {
                root: r,
                path: vec![],
            },
        );
        Ok(())
    }
    fn alias(
        &self,
        state: &mut State,
        to: Register,
        from: Register,
        part: Option<usize>,
        ty: Type,
    ) -> Result<(), VerificationError> {
        if !self.affine.contains(&ty) {
            return Ok(());
        }
        let mut view = self.view(state, from)?;
        if let Some(part) = part {
            view.path.push(part);
        }
        let root = state
            .roots
            .get_mut(&view.root)
            .ok_or_else(|| err(V::ResourceOwnerHasMoved))?;
        if matches!(self.subtree(root, &view.path)?, Tree::Dead(_)) {
            return Err(err(V::ResourceProjectionFollowsAMovedOwner));
        }
        state.views.insert(to, view);
        Ok(())
    }
    fn refine(
        &self,
        state: &mut State,
        condition: &Condition,
        yes: bool,
    ) -> Result<bool, VerificationError> {
        match condition {
            Condition::Constant(value) => return Ok(*value == yes),
            Condition::Case(view, case, invert) => {
                let Some(root) = state.roots.get_mut(&view.root) else {
                    return Err(err(V::ResourceCaseTestUsesAMovedOwner));
                };
                let tree = self.subtree(root, &view.path)?;
                if !tree.complete() {
                    return Err(err(V::ResourceCaseTestUsesAMovedOwner));
                }
                self.expand(tree)?;
                if let Tree::Parts(_, parts) = tree {
                    if yes != *invert {
                        parts.retain(|i, _| i == case);
                    } else {
                        parts.remove(case);
                    }
                    if parts.is_empty() {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }
    fn settled(
        &self,
        state: &State,
        allowed: &BTreeSet<Register>,
    ) -> Result<(), VerificationError> {
        if !self.infer
            && state.roots.iter().any(|(r, t)| {
                t.live() && !(allowed.contains(r) && t.complete() && !state.consumed.contains(r))
            })
        {
            Err(err(V::ResourceOwnerRemainsLiveAtFunctionExit))
        } else {
            Ok(())
        }
    }
    fn function(&self, index: usize, f: &Function) -> Result<BTreeSet<usize>, VerificationError> {
        let allowed = f
            .parameters
            .iter()
            .enumerate()
            .filter(|(i, _)| self.borrowed.get(&index).is_some_and(|b| b.contains(i)))
            .map(|(_, p)| p.register)
            .collect();
        let mut consumed = BTreeSet::new();
        if !f.registers.iter().any(|r| self.affine.contains(&r.ty)) {
            return Ok(BTreeSet::new());
        }
        let mut initial = State::default();
        for p in &f.parameters {
            self.assign(&mut initial, p.register, self.initial(p.ty))?;
        }
        let mut queue = VecDeque::from([(0usize, initial)]);
        let mut seen = BTreeSet::new();
        while let Some((block, mut state)) = queue.pop_front() {
            if seen.len() > 4096 {
                return Err(err(V::ResourceFlowBudgetExceeded));
            }
            if !seen.insert((block, state.clone())) {
                continue;
            }
            let block = &f.blocks[block];
            let ty = |r: Register| f.registers[r.0].ty;
            for i in &block.instructions {
                let out = i.destination;
                let output = ty(out);
                match &i.operation {
                    Operation::ConstructRecord { fields, .. } => {
                        let mut parts = BTreeMap::new();
                        for (n, r) in fields.iter().enumerate() {
                            let tree = self.take(&mut state, *r, ty(*r), false)?;
                            if self.affine.contains(&ty(*r)) {
                                parts.insert(n, tree);
                            }
                        }
                        self.assign(&mut state, out, Tree::Parts(output, parts))?;
                    }
                    Operation::ConstructVariant { case, payload, .. } => {
                        let mut parts = BTreeMap::new();
                        if let Some(r) = payload {
                            let tree = self.take(&mut state, *r, ty(*r), false)?;
                            parts.insert(*case, tree);
                        } else {
                            parts.insert(*case, Tree::Empty(Type::Unit));
                        }
                        self.assign(&mut state, out, Tree::Parts(output, parts))?;
                    }
                    Operation::ProjectField { value, field, .. } => {
                        self.alias(&mut state, out, *value, Some(*field), output)?
                    }
                    Operation::VariantPayload { value, case, .. } => {
                        self.alias(&mut state, out, *value, Some(*case), output)?
                    }
                    Operation::RenewScope(value) | Operation::EndScope(value) => {
                        self.alias(&mut state, out, *value, None, output)?
                    }
                    Operation::IsCase { value, case, .. } => {
                        if self.affine.contains(&ty(*value)) {
                            let view = self.view(&state, *value)?;
                            state
                                .conditions
                                .insert(out, Condition::Case(view, *case, false));
                        }
                    }
                    Operation::Bool(value) => {
                        state.conditions.insert(out, Condition::Constant(*value));
                    }
                    Operation::Not(value) => {
                        if let Some(condition) = state.conditions.get(value).cloned() {
                            state.conditions.insert(
                                out,
                                match condition {
                                    Condition::Constant(v) => Condition::Constant(!v),
                                    Condition::Case(v, c, invert) => Condition::Case(v, c, !invert),
                                },
                            );
                        }
                    }
                    Operation::Tasks { arguments, .. }
                    | Operation::Workers { arguments, .. }
                    | Operation::HttpServe { arguments, .. } => {
                        for r in arguments {
                            self.take(&mut state, *r, ty(*r), true)?;
                        }
                        self.assign(&mut state, out, self.initial(output))?;
                    }
                    // value-v1 adapters receive owned copies: arguments are borrowed.
                    Operation::Adapter { arguments, .. } => {
                        for r in arguments {
                            self.take(&mut state, *r, ty(*r), true)?;
                        }
                        self.assign(&mut state, out, self.initial(output))?;
                    }
                    Operation::Collection {
                        operation,
                        arguments,
                    } => {
                        let borrow = matches!(
                            operation,
                            CollectionOp::NextItem
                                | CollectionOp::Size
                                | CollectionOp::FilesTemporaryPath
                        );
                        for r in arguments {
                            self.take(&mut state, *r, ty(*r), borrow)?;
                        }
                        self.assign(&mut state, out, self.initial(output))?;
                    }
                    Operation::Call {
                        function,
                        arguments,
                    } => {
                        for (n, r) in arguments.iter().enumerate() {
                            self.take(
                                &mut state,
                                *r,
                                ty(*r),
                                self.borrowed
                                    .get(&function.0)
                                    .is_some_and(|b| b.contains(&n)),
                            )?;
                        }
                        self.assign(&mut state, out, self.initial(output))?;
                    }
                    _ => {}
                }
            }
            consumed.extend(state.consumed.iter().copied());
            match &block.terminator {
                Terminator::Trap => {}
                Terminator::Return(r) => {
                    self.take(&mut state, *r, ty(*r), false)?;
                    self.settled(&state, &allowed)?;
                    consumed.extend(state.consumed.iter().copied());
                }
                Terminator::TailCall {
                    function,
                    arguments,
                } => {
                    for (n, r) in arguments.iter().enumerate() {
                        self.take(
                            &mut state,
                            *r,
                            ty(*r),
                            self.borrowed
                                .get(&function.0)
                                .is_some_and(|b| b.contains(&n)),
                        )?;
                    }
                    self.settled(&state, &allowed)?;
                    consumed.extend(state.consumed.iter().copied());
                }
                Terminator::Jump { target, arguments } => {
                    let moved = arguments
                        .iter()
                        .map(|r| self.take(&mut state, *r, ty(*r), false))
                        .collect::<Result<Vec<_>, _>>()?;
                    let conditions = arguments
                        .iter()
                        .map(|r| state.conditions.get(r).cloned())
                        .collect::<Vec<_>>();
                    for ((to, mut tree), condition) in f.blocks[target.0]
                        .parameters
                        .iter()
                        .zip(moved)
                        .zip(conditions)
                    {
                        self.widen(&mut tree);
                        self.assign(&mut state, *to, tree)?;
                        state.conditions.remove(to);
                        if let Some(c) = condition {
                            state.conditions.insert(*to, c);
                        }
                    }
                    queue.push_back((target.0, state));
                }
                Terminator::Branch { condition, yes, no } => {
                    let test = state.conditions.get(condition).cloned();
                    for (selected, target) in [(true, yes), (false, no)] {
                        let mut next = state.clone();
                        if match &test {
                            Some(test) => self.refine(&mut next, test, selected)?,
                            None => true,
                        } {
                            queue.push_back((target.0, next));
                        }
                    }
                }
            }
        }
        Ok(f.parameters
            .iter()
            .enumerate()
            .filter(|(_, p)| self.affine.contains(&p.ty) && !consumed.contains(&p.register))
            .map(|(i, _)| i)
            .collect())
    }
}
pub(super) fn verify(program: &VerifiedProgram) -> Result<(), VerificationError> {
    if !program
        .metadata()
        .iter()
        .any(|m| m.role == TypeRole::RuntimeOpaque && m.display_name.starts_with("Stream of "))
    {
        return Ok(());
    }
    let mut affine = BTreeSet::new();
    for meta in program.metadata() {
        if resources::contains_affine(program, meta.ty.native_kind())? {
            affine.insert(meta.ty);
        }
    }
    // Ordinary wrapper records can lack metadata in hand-written core.
    for ty in (0..program.records().len())
        .map(|i| Type::Record(RecordId(i)))
        .chain((0..program.variants().len()).map(|i| Type::Variant(VariantId(i))))
    {
        if resources::contains_affine(program, ty.native_kind())? {
            affine.insert(ty);
        }
    }
    let borrowed = program
        .functions()
        .iter()
        .enumerate()
        .map(|(i, f)| {
            (
                i,
                f.parameters
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| affine.contains(&p.ty))
                    .map(|(n, _)| n)
                    .collect(),
            )
        })
        .collect();
    let mut analysis = Analysis {
        program,
        affine,
        borrowed,
        infer: true,
    };
    for _ in 0..=program.functions().len() {
        let previous = analysis.borrowed.clone();
        for (i, f) in program.functions().iter().enumerate() {
            // A caller can appear before a consuming callee. Its provisional
            // all-borrowed summary can make a loop appear to overwrite owners.
            // Learn the other summaries first; the settled pass below checks
            // every function with the same strict ownership rules.
            if let Ok(found) = analysis.function(i, f) {
                analysis.borrowed.insert(i, found);
            }
        }
        if previous == analysis.borrowed {
            analysis.infer = false;
            for (i, f) in program.functions().iter().enumerate() {
                analysis
                    .function(i, f)
                    .map_err(|e| e.in_function(&f.name).at(f.span))?;
            }
            return Ok(());
        }
    }
    Err(err(V::ResourceBorrowSummaryBudgetExceeded))
}
