use super::*;
use crate::elaboration::types::{
    RecipeNode, ShapeKind, ShapeScalar, TypeRecipe, semantic_shape_with_work,
};
use std::ops::Deref;
use std::sync::Arc;

pub(in crate::elaboration::ownership) struct Paths {
    values: BTreeSet<String>,
    receipt: Option<Receipt>,
}
impl Paths {
    pub(in crate::elaboration::ownership) fn ordinary(values: BTreeSet<String>) -> Self {
        Self {
            values,
            receipt: None,
        }
    }
    fn new(ledger: &Ledger) -> Result<Self, Diagnostic> {
        Ok(Self {
            values: BTreeSet::new(),
            receipt: Some(ledger.ticket(size_of::<Self>())?),
        })
    }
    fn insert(&mut self, ledger: &Ledger, text: &str, at: Span) -> Result<(), Diagnostic> {
        let comparisons =
            crate::package::interface::admission::btree_comparisons(self.values.len());
        ledger.step(3 + comparisons.saturating_mul(2 + 2 * text.len()), at)?;
        if self.values.contains(text) {
            return Ok(());
        }
        let growth = tree::<String, ()>(self.values.len() + 1)
            .saturating_sub(tree::<String, ()>(self.values.len()));
        self.receipt
            .as_mut()
            .expect("admitted paths")
            .grow(growth)?;
        let (value, ticket) = ledger.text(text, at)?;
        self.receipt.as_mut().unwrap().absorb(ticket);
        ledger.step(3 + comparisons.saturating_mul(2 + 2 * text.len()), at)?;
        self.values.insert(value);
        Ok(())
    }
    pub(in crate::elaboration::ownership) fn into_set(self) -> BTreeSet<String> {
        self.values
    }
}
impl Deref for Paths {
    type Target = BTreeSet<String>;
    fn deref(&self) -> &Self::Target {
        &self.values
    }
}
pub(in crate::elaboration::ownership) struct PathIterator {
    values: std::collections::btree_set::IntoIter<String>,
    _receipt: Option<Receipt>,
}
impl Iterator for PathIterator {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        self.values.next()
    }
}
impl IntoIterator for Paths {
    type Item = String;
    type IntoIter = PathIterator;
    fn into_iter(self) -> Self::IntoIter {
        PathIterator {
            values: self.values.into_iter(),
            _receipt: self.receipt,
        }
    }
}

struct Mark<'a> {
    ty: &'a Ty,
    previous: Option<&'a Mark<'a>>,
}
struct OwnedTy {
    value: Ty,
    receipt: Receipt,
}

pub(in crate::elaboration::ownership) fn paths(
    c: &Context<'_, '_, '_>,
    ty: &Ty,
    at: Span,
) -> Result<Paths, Diagnostic> {
    walk(c, ty, at, None, 0)
}
fn walk(
    c: &Context<'_, '_, '_>,
    ty: &Ty,
    at: Span,
    previous: Option<&Mark<'_>>,
    depth: usize,
) -> Result<Paths, Diagnostic> {
    let ledger = c.specialization.as_ref().expect("specialized paths").ledger;
    ledger.step(4, at)?;
    if depth >= MAX_TYPE_DEPTH {
        return Err(type_diagnostics::limit(
            "ownership type levels",
            MAX_TYPE_DEPTH - 1,
            depth,
            "R052",
            at,
        ));
    }
    let mut result = Paths::new(ledger)?;
    if let Ty::Rigid { id, name } = ty {
        let actual = c.actual(*id, name, at)?.expect("specialized ordinal");
        for path in actual.paths.iter() {
            result.insert(ledger, path, at)?;
        }
        return Ok(result);
    }
    let mut ancestor = previous;
    while let Some(mark) = ancestor {
        ledger.step(3, at)?;
        if terms_equal(c, ty, mark.ty, at, 0)? {
            if matches!(ty, Ty::Var(_)) {
                return Err(invalid(
                    at,
                    "An affine caller variable cannot occur on its own solver path.",
                ));
            }
            return Ok(result);
        }
        ancestor = mark.previous;
    }
    let mark = Mark { ty, previous };
    if let Ty::Var(id) = ty {
        ledger.step(4, at)?;
        let value = c
            .solver
            .retained_variables()
            .get(*id)
            .and_then(Option::as_ref)
            .ok_or_else(|| {
                invalid(
                    at,
                    "A concrete affine type needs its exact resolved caller variable.",
                )
            })?;
        return walk(c, value, at, Some(&mark), depth + 1);
    }
    let Ty::Named(name, arguments) = ty else {
        return Ok(result);
    };
    ledger.step(4 + name.len(), at)?;
    if name == "Stream" || c.standard_intrinsics.registered_affine(name) {
        result.insert(ledger, "", at)?;
        return Ok(result);
    }
    if ["List", "Option", "Outcome"].contains(&name.as_str()) {
        for argument in arguments {
            if !walk(c, argument, at, Some(&mark), depth + 1)?.is_empty() {
                result.insert(ledger, "", at)?;
            }
        }
        return Ok(result);
    }
    if name == "Cell" {
        return Ok(result);
    }
    let shape = semantic_shape_with_work(
        checked_rows::CheckedRowView::new(c.checker),
        ty,
        at,
        &mut |n| ledger.step(n, at),
    )?;
    if shape.kind() == ShapeKind::Opaque {
        return Ok(result);
    }
    let mut members = shape.members();
    while let Some(member) = members.next_with_work(&mut |n| ledger.step(n, at))? {
        let Some(recipe) = member.recipe() else {
            continue;
        };
        let child = materialize(c, recipe, at, depth + 1, &mut 0)?;
        let child_paths = walk(c, &child.value, at, Some(&mark), depth + 1)?;
        if shape.kind() == ShapeKind::Record {
            for path in child_paths.iter() {
                let bytes = member
                    .name()
                    .len()
                    .saturating_add(path.len())
                    .saturating_add(1);
                let mut ticket = ledger.ticket(bytes)?;
                ledger.step(bytes.saturating_add(3), at)?;
                let text = if path.is_empty() {
                    member.name().to_owned()
                } else {
                    format!("{}.{path}", member.name())
                };
                ticket.grow(text.capacity().saturating_sub(bytes))?;
                result.insert(ledger, &text, at)?;
                drop(text);
                drop(ticket);
            }
        } else if !child_paths.is_empty() {
            result.insert(ledger, "", at)?;
        }
        drop(child_paths);
        drop(child);
    }
    Ok(result)
}
fn terms_equal(
    c: &Context<'_, '_, '_>,
    a: &Ty,
    b: &Ty,
    at: Span,
    depth: usize,
) -> Result<bool, Diagnostic> {
    c.step(4, at)?;
    if depth >= MAX_TYPE_DEPTH {
        return Err(type_diagnostics::limit(
            "ownership type levels",
            MAX_TYPE_DEPTH - 1,
            depth,
            "R052",
            at,
        ));
    }
    let ledger = c.specialization.as_ref().unwrap().ledger;
    Ok(match (a, b) {
        (Ty::Var(a), Ty::Var(b)) => a == b,
        (Ty::Rigid { id: a, name: x }, Ty::Rigid { id: b, name: y }) => {
            a == b && ledger.text_equal(x, y, at)?
        }
        (Ty::Named(a, x), Ty::Named(b, y)) => {
            if !ledger.text_equal(a, b, at)? || x.len() != y.len() {
                false
            } else {
                let mut equal = true;
                for (a, b) in x.iter().zip(y) {
                    if !terms_equal(c, a, b, at, depth + 1)? {
                        equal = false;
                        break;
                    }
                }
                equal
            }
        }
        (Ty::Int, Ty::Int)
        | (Ty::Number, Ty::Number)
        | (Ty::String, Ty::String)
        | (Ty::Bool, Ty::Bool)
        | (Ty::Unit, Ty::Unit)
        | (Ty::Never, Ty::Never) => true,
        _ => false,
    })
}
fn guard(
    c: &Context<'_, '_, '_>,
    at: Span,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), Diagnostic> {
    c.step(3, at)?;
    *nodes = nodes.saturating_add(1);
    if depth >= MAX_TYPE_DEPTH || *nodes > MAX_MATERIALIZED_TYPE_NODES {
        let (resource, maximum, observed) = if depth >= MAX_TYPE_DEPTH {
            ("expanded type levels", MAX_TYPE_DEPTH - 1, depth)
        } else {
            ("expanded type nodes", MAX_MATERIALIZED_TYPE_NODES, *nodes)
        };
        return Err(type_diagnostics::limit(
            resource, maximum, observed, "R015", at,
        ));
    }
    Ok(())
}
fn materialize(
    c: &Context<'_, '_, '_>,
    recipe: TypeRecipe<'_>,
    at: Span,
    depth: usize,
    nodes: &mut usize,
) -> Result<OwnedTy, Diagnostic> {
    guard(c, at, depth, nodes)?;
    let ledger = c.specialization.as_ref().unwrap().ledger;
    let mut receipt = ledger.ticket(size_of::<Ty>())?;
    let node = recipe.node_with_work(&mut |n| ledger.step(n, at))?;
    let value = match node {
        RecipeNode::Scalar(s) => match s {
            ShapeScalar::Int => Ty::Int,
            ShapeScalar::Number => Ty::Number,
            ShapeScalar::String => Ty::String,
            ShapeScalar::Bool => Ty::Bool,
            ShapeScalar::Unit => Ty::Unit,
            ShapeScalar::Never => Ty::Never,
        },
        RecipeNode::Var(id) => Ty::Var(id),
        RecipeNode::Rigid { id, name } => {
            ledger.step(name.len() + 2, at)?;
            receipt.grow(name.len() + 2 * size_of::<usize>())?;
            Ty::Rigid {
                id,
                name: Arc::from(name),
            }
        }
        RecipeNode::Argument { value, .. } => {
            drop(receipt);
            *nodes -= 1;
            return raw(c, value, at, depth, nodes);
        }
        RecipeNode::Named {
            name,
            mut arguments,
        } => {
            let (name, ticket) = ledger.text(name, at)?;
            receipt.absorb(ticket);
            let count = 0;
            let (mut values, ticket) = ledger.vector(count)?;
            receipt.absorb(ticket);
            while let Some(child) = arguments.next_with_work(&mut |n| ledger.step(n, at))? {
                let child = materialize(c, child, at, depth + 1, nodes)?;
                if values.len() == values.capacity() {
                    let before = ledger.used();
                    crate::metadata::admission::push(Some(ledger), &mut values, child.value)?;
                    receipt.absorb(ledger.retained_since(before));
                } else {
                    values.push(child.value);
                }
                receipt.absorb(child.receipt);
            }
            Ty::Named(name, values)
        }
        RecipeNode::Function {
            mut parameters,
            result,
            effects,
        } => {
            let count = 0;
            let (mut values, ticket) = ledger.vector(count)?;
            receipt.absorb(ticket);
            while let Some((label, child)) =
                parameters.next_with_work(&mut |n| ledger.step(n, at))?
            {
                let (label, ticket) = ledger.text(label, at)?;
                receipt.absorb(ticket);
                let child = materialize(c, child, at, depth + 1, nodes)?;
                if values.len() == values.capacity() {
                    let before = ledger.used();
                    crate::metadata::admission::push(
                        Some(ledger),
                        &mut values,
                        (label, child.value),
                    )?;
                    receipt.absorb(ledger.retained_since(before));
                } else {
                    values.push((label, child.value));
                }
                receipt.absorb(child.receipt);
            }
            let result = materialize(c, result, at, depth + 1, nodes)?;
            receipt.grow(size_of::<Ty>())?;
            receipt.absorb(result.receipt);
            Ty::Function(values, Box::new(result.value), effects)
        }
    };
    Ok(OwnedTy { value, receipt })
}
fn raw(
    c: &Context<'_, '_, '_>,
    ty: &Ty,
    at: Span,
    depth: usize,
    nodes: &mut usize,
) -> Result<OwnedTy, Diagnostic> {
    guard(c, at, depth, nodes)?;
    let ledger = c.specialization.as_ref().unwrap().ledger;
    let mut receipt = ledger.ticket(size_of::<Ty>())?;
    let value = match ty {
        Ty::Named(name, args) => {
            let (name, ticket) = ledger.text(name, at)?;
            receipt.absorb(ticket);
            let (mut values, ticket) = ledger.vector(args.len())?;
            receipt.absorb(ticket);
            for value in args {
                let child = raw(c, value, at, depth + 1, nodes)?;
                receipt.absorb(child.receipt);
                values.push(child.value);
            }
            Ty::Named(name, values)
        }
        Ty::Function(parameters, result, effects) => {
            let (mut values, ticket) = ledger.vector(parameters.len())?;
            receipt.absorb(ticket);
            for (label, value) in parameters {
                let (label, ticket) = ledger.text(label, at)?;
                receipt.absorb(ticket);
                let child = raw(c, value, at, depth + 1, nodes)?;
                receipt.absorb(child.receipt);
                values.push((label, child.value));
            }
            let child = raw(c, result, at, depth + 1, nodes)?;
            receipt.grow(size_of::<Ty>())?;
            receipt.absorb(child.receipt);
            Ty::Function(values, Box::new(child.value), *effects)
        }
        Ty::Rigid { id, name } => {
            c.step(3, at)?;
            Ty::Rigid {
                id: *id,
                name: name.clone(),
            }
        }
        _ => ty.clone(),
    };
    Ok(OwnedTy { value, receipt })
}
