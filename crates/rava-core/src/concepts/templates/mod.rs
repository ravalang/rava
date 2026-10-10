//! Canonical core bodies for source-selected comparisons.
//!
//! Requirements are collected before identities are reserved. The same bounded
//! constructor supplies compiler bodies and independent admission of those bodies.
mod builder;
pub(crate) mod canonical;
mod collections;
mod comparison;
mod loops;
mod rewrite;
mod sort;
pub use collections::compared as compared_collection;
pub use rewrite::{requested_recipe, rewrite_function};

use super::{
    ComparisonCapability, ComparisonPlan, ContainerRule, FunctionOrigin, GeneratedRecipe,
    HelperOperation, HelperRecipe, PlanId, PlanKind,
};
use crate::{
    CollectionOp, Function, FunctionId, RecordId, RecordType, Type, TypeMetadata, TypeRole,
    VariantType,
};
use rava_source::Span;

pub const RECIPE_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateError {
    Recipe,
    Plan,
    Shape,
    Binding,
    Budget {
        resource: &'static str,
        maximum: usize,
        observed: usize,
    },
    Body,
    WorkBalance,
}
impl std::fmt::Display for TemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Recipe => "comparison helper recipe is invalid",
            Self::Plan => "comparison helper plan is invalid",
            Self::Shape => "comparison helper carrier shape is invalid",
            Self::Binding => "comparison helper binding is absent or duplicated",
            Self::Budget { .. } => "comparison helper exceeds the core construction budget",
            Self::Body => "comparison helper differs from its canonical body",
            Self::WorkBalance => "comparison work regions are unbalanced",
        })
    }
}
impl std::error::Error for TemplateError {}
type Result<T> = std::result::Result<T, TemplateError>;

/// Managed temporary carriers use existing Pair and List catalog layouts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CarrierShape {
    Existing(Type),
    Pair(Box<Self>, Box<Self>),
    List(Box<Self>),
}
impl CarrierShape {
    pub fn pair(left: Self, right: Self) -> Self {
        Self::Pair(Box::new(left), Box::new(right))
    }
    pub fn list(element: Self) -> Self {
        Self::List(Box::new(element))
    }
    pub fn state(types: &[Type]) -> Result<Self> {
        let (last, rest) = types.split_last().ok_or(TemplateError::Shape)?;
        Ok(rest.iter().rev().fold(Self::Existing(*last), |tail, ty| {
            Self::pair(Self::Existing(*ty), tail)
        }))
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirements {
    pub parameters: Vec<Type>,
    pub result: Type,
    pub helpers: Vec<HelperRecipe>,
    pub carriers: Vec<CarrierShape>,
}
/// Read-only concrete layouts and checked plan rows. C05 admits their semantics.
pub struct Context<'a> {
    pub records: &'a [RecordType],
    pub variants: &'a [VariantType],
    pub metadata: &'a [TypeMetadata],
    pub plans: &'a [ComparisonPlan],
}
impl Context<'_> {
    pub fn plan(&self, id: PlanId) -> Result<&ComparisonPlan> {
        self.plans.get(id.0).ok_or(TemplateError::Plan)
    }
    pub fn plan_for(&self, ty: Type, capability: ComparisonCapability) -> Result<PlanId> {
        let mut matches = self
            .plans
            .iter()
            .enumerate()
            .filter(|(_, p)| p.ty == ty && p.capability == capability);
        let found = matches
            .next()
            .map(|(i, _)| PlanId(i))
            .ok_or(TemplateError::Plan)?;
        if matches.next().is_some() {
            return Err(TemplateError::Plan);
        }
        Ok(found)
    }
    pub fn role(&self, ty: Type) -> Result<TypeRole> {
        self.metadata
            .iter()
            .find(|m| m.ty == ty)
            .map(|m| m.role)
            .ok_or(TemplateError::Shape)
    }
    pub fn field(&self, ty: Type, field: usize) -> Result<Type> {
        let Type::Record(id) = ty else {
            return Err(TemplateError::Shape);
        };
        self.records
            .get(id.0)
            .and_then(|r| r.fields.get(field))
            .map(|f| f.ty)
            .ok_or(TemplateError::Shape)
    }
    pub fn payload(&self, ty: Type, case: usize) -> Result<Type> {
        let Type::Variant(id) = ty else {
            return Err(TemplateError::Shape);
        };
        self.variants
            .get(id.0)
            .and_then(|v| v.cases.get(case))
            .and_then(|c| c.payload)
            .ok_or(TemplateError::Shape)
    }
    fn list(&self, ty: Type) -> Result<ListLayout> {
        let Type::Variant(variant) = ty else {
            return Err(TemplateError::Shape);
        };
        let cases = &self
            .variants
            .get(variant.0)
            .ok_or(TemplateError::Shape)?
            .cases;
        if self.role(ty)? != TypeRole::List || cases.len() != 2 || cases[0].payload.is_some() {
            return Err(TemplateError::Shape);
        }
        let Some(Type::Record(link)) = cases[1].payload else {
            return Err(TemplateError::Shape);
        };
        let fields = &self.records.get(link.0).ok_or(TemplateError::Shape)?.fields;
        if fields.len() != 2 || fields[1].ty != ty {
            return Err(TemplateError::Shape);
        }
        Ok(ListLayout {
            ty,
            link,
            element: fields[0].ty,
        })
    }
    pub fn pair(&self, ty: Type) -> Result<(Type, Type)> {
        let Type::Record(id) = ty else {
            return Err(TemplateError::Shape);
        };
        if self.role(ty)? != TypeRole::Pair
            || self
                .records
                .get(id.0)
                .ok_or(TemplateError::Shape)?
                .fields
                .len()
                != 2
        {
            return Err(TemplateError::Shape);
        }
        Ok((self.field(ty, 0)?, self.field(ty, 1)?))
    }
    pub fn carrier(&self, shape: &CarrierShape) -> Result<Type> {
        fn resolve(context: &Context<'_>, shape: &CarrierShape, depth: usize) -> Result<Type> {
            if depth > crate::MAX_PARAMETERS {
                return Err(TemplateError::Budget {
                    resource: "comparison carrier depth",
                    maximum: crate::MAX_PARAMETERS,
                    observed: depth,
                });
            }
            let (role, arguments) = match shape {
                CarrierShape::Existing(ty) => return Ok(*ty),
                CarrierShape::Pair(a, b) => (
                    TypeRole::Pair,
                    vec![
                        resolve(context, a, depth + 1)?,
                        resolve(context, b, depth + 1)?,
                    ],
                ),
                CarrierShape::List(a) => (TypeRole::List, vec![resolve(context, a, depth + 1)?]),
            };
            let mut found = None;
            for meta in context.metadata.iter().filter(|m| m.role == role) {
                let matches = match role {
                    TypeRole::Pair => context.pair(meta.ty)? == (arguments[0], arguments[1]),
                    TypeRole::List => context.list(meta.ty)?.element == arguments[0],
                    _ => unreachable!(),
                };
                if matches && found.replace(meta.ty).is_some() {
                    return Err(TemplateError::Binding);
                }
            }
            found.ok_or(TemplateError::Binding)
        }
        resolve(self, shape, 0)
    }
}
#[derive(Clone, Copy)]
struct ListLayout {
    ty: Type,
    link: RecordId,
    element: Type,
}

/// Exact recipe identities, reserved before constructing recursive bodies.
#[derive(Clone, Debug, Default)]
pub struct Bindings {
    pub helpers: Vec<(HelperRecipe, FunctionId)>,
}
impl Bindings {
    pub fn helper(&self, recipe: &HelperRecipe) -> Result<FunctionId> {
        let mut found = self.helpers.iter().filter(|(r, _)| r == recipe);
        let value = found
            .next()
            .map(|(_, id)| *id)
            .ok_or(TemplateError::Binding)?;
        if found.next().is_some() {
            return Err(TemplateError::Binding);
        }
        Ok(value)
    }
}

pub fn comparison_recipe(context: &Context<'_>, plan: PlanId) -> Result<HelperRecipe> {
    let p = context.plan(plan)?;
    Ok(HelperRecipe {
        version: RECIPE_VERSION,
        operation: match p.capability {
            ComparisonCapability::Equality => HelperOperation::Equality,
            ComparisonCapability::Order => HelperOperation::Order,
        },
        types: vec![p.ty],
        plans: vec![plan],
    })
}
pub fn requirements(context: &Context<'_>, recipe: &HelperRecipe) -> Result<Requirements> {
    if recipe.version != RECIPE_VERSION
        || recipe.types.len() > crate::MAX_PARAMETERS
        || recipe.plans.len() > crate::MAX_PARAMETERS
    {
        return Err(TemplateError::Recipe);
    }
    match recipe.operation {
        HelperOperation::Equality | HelperOperation::Order => {
            comparison::requirements(context, recipe)
        }
        HelperOperation::Collection(operation) => {
            collections::requirements(context, recipe, operation)
        }
    }
}
pub fn instantiate(
    context: &Context<'_>,
    bindings: &Bindings,
    recipe: &HelperRecipe,
    span: Span,
) -> Result<Function> {
    let needs = requirements(context, recipe)?;
    for helper in &needs.helpers {
        bindings.helper(helper)?;
    }
    for carrier in &needs.carriers {
        context.carrier(carrier)?;
    }
    let mut builder = builder::Builder::new(&needs.parameters, needs.result, span)?;
    match recipe.operation {
        HelperOperation::Equality | HelperOperation::Order => {
            comparison::emit(context, bindings, recipe, &mut builder)?
        }
        HelperOperation::Collection(operation) => {
            collections::emit(context, bindings, recipe, operation, &mut builder)?
        }
    }
    let function = builder.finish()?;
    canonical::balanced_work(&function)?;
    Ok(function)
}

/// The core admission layer calls this after independently checking the plans.
/// The returned function indices are the exact canonical comparison bodies.
pub fn verify(
    context: &Context<'_>,
    functions: &[Function],
    origins: &[FunctionOrigin],
) -> Result<Vec<FunctionId>> {
    if functions.len() != origins.len() || functions.len() > crate::MAX_FUNCTIONS {
        return Err(TemplateError::Recipe);
    }
    let mut bindings = Bindings::default();
    for (index, origin) in origins.iter().enumerate() {
        if let FunctionOrigin::Generated {
            recipe: GeneratedRecipe::Comparison(recipe),
        } = origin
        {
            if bindings.helpers.iter().any(|(prior, _)| prior == recipe) {
                return Err(TemplateError::Binding);
            }
            bindings.helpers.push((recipe.clone(), FunctionId(index)));
        }
    }
    for (recipe, id) in &bindings.helpers {
        let actual = &functions[id.0];
        let expected = instantiate(context, &bindings, recipe, actual.span)?;
        canonical::equivalent(actual, &expected)?;
    }
    Ok(bindings.helpers.into_iter().map(|(_, id)| id).collect())
}

#[cfg(test)]
mod tests;
