//! Existing generated operations have explicit identities and narrow permissions.
use super::*;
use crate::{
    Block, BlockId, Instruction, Operation, Parameter, Register, RegisterInfo, RuleMetadata,
    Terminator, TypeRole,
};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKind};
use std::collections::BTreeSet;
mod builder;
mod closures;
mod prelude;
mod rules;
use builder::Builder;

/// Concrete inputs are shared by compiler instantiation and independent admission.
pub struct Context<'a> {
    pub functions: &'a [Function],
    pub records: &'a [RecordType],
    pub variants: &'a [VariantType],
    pub metadata: &'a [TypeMetadata],
    pub rules: &'a [RuleMetadata],
    pub origins: &'a [FunctionOrigin],
}
fn bad() -> VerificationError {
    err(V::ConceptGeneratedRecipeUnavailable)
}
impl Context<'_> {
    fn meta(&self, ty: Type) -> Result<&TypeMetadata, VerificationError> {
        self.metadata.iter().find(|m| m.ty == ty).ok_or_else(bad)
    }
    fn function(&self, id: FunctionId) -> Result<&Function, VerificationError> {
        self.functions.get(id.0).ok_or_else(bad)
    }
    fn origin(&self, id: FunctionId) -> Result<&FunctionOrigin, VerificationError> {
        self.origins.get(id.0).ok_or_else(bad)
    }
    fn fields(&self, ty: Type) -> Result<&[crate::RecordField], VerificationError> {
        let Type::Record(id) = ty else {
            return Err(bad());
        };
        self.records
            .get(id.0)
            .map(|r| r.fields.as_slice())
            .ok_or_else(bad)
    }
    fn cases(&self, ty: Type) -> Result<&[crate::VariantCase], VerificationError> {
        let Type::Variant(id) = ty else {
            return Err(bad());
        };
        self.variants
            .get(id.0)
            .map(|v| v.cases.as_slice())
            .ok_or_else(bad)
    }
    fn role(&self, ty: Type, role: TypeRole) -> bool {
        self.meta(ty).is_ok_and(|m| m.role == role)
    }
    fn builtin(&self, name: &str) -> Result<Type, VerificationError> {
        self.metadata
            .iter()
            .find(|m| safety::builtin(m) == Some(name))
            .map(|m| m.ty)
            .ok_or_else(bad)
    }
    fn field(&self, ty: Type, index: usize) -> Result<Type, VerificationError> {
        self.fields(ty)?.get(index).map(|f| f.ty).ok_or_else(bad)
    }
    fn payload(&self, ty: Type, index: usize) -> Result<Type, VerificationError> {
        self.cases(ty)?
            .get(index)
            .and_then(|c| c.payload)
            .ok_or_else(bad)
    }
    fn resolve(&self, form: &InlineType) -> Result<Type, VerificationError> {
        if let InlineType::Named {
            declaration,
            arguments,
            opaque: false,
        } = form
            && declaration.module
                == (ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                })
            && declaration.kind == SymbolKind::Builtin
            && arguments.is_empty()
        {
            let scalar = match declaration.name.as_slice() {
                [name] => match name.as_str() {
                    "Int" => Some(Type::Int),
                    "Bool" => Some(Type::Bool),
                    "Unit" => Some(Type::Unit),
                    "Number" => Some(Type::Number),
                    "String" => Some(Type::String),
                    _ => None,
                },
                _ => None,
            };
            if let Some(ty) = scalar {
                return Ok(ty);
            }
        }
        self.metadata
            .iter()
            .find(|m| m.form.as_ref() == Some(form))
            .map(|m| m.ty)
            .ok_or_else(bad)
    }
    fn signature(&self, ty: Type) -> Result<(Vec<Type>, Type, u16), VerificationError> {
        if !self.role(ty, TypeRole::Function) {
            return Err(bad());
        }
        let Some(InlineType::Function {
            parameters,
            result,
            effects,
        }) = &self.meta(ty)?.form
        else {
            return Err(bad());
        };
        let parameters = parameters
            .iter()
            .map(|p| self.resolve(&p.ty))
            .collect::<Result<_, _>>()?;
        let effects = effects.iter().try_fold(0u16, |mask, effect| {
            crate::EFFECT_NAMES
                .iter()
                .position(|name| name == effect)
                .map(|i| mask | 1 << i)
                .ok_or_else(bad)
        })?;
        Ok((parameters, self.resolve(result)?, effects))
    }
    fn lowering(&self, id: FunctionId) -> Result<&LoweringRecipe, VerificationError> {
        match self.origin(id)? {
            FunctionOrigin::Generated {
                recipe: GeneratedRecipe::ExistingLowering(recipe),
            } => Ok(recipe),
            _ => Err(bad()),
        }
    }
}

/// No additional types or functions are allocated here. All referenced carriers
/// and targets are retained by normalization before concrete identities are sealed.
pub fn instantiate(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
) -> Result<Option<Function>, VerificationError> {
    if recipe.version != 1
        || recipe.types.len() != prototype.parameters.len() + 1
        || recipe.types.last() != Some(&prototype.result_type)
        || recipe.types[..prototype.parameters.len()]
            .iter()
            .copied()
            .ne(prototype.parameters.iter().map(|p| p.ty))
        || recipe
            .targets
            .iter()
            .any(|id| id.0 >= context.functions.len())
    {
        return Err(bad());
    }
    match &recipe.kind {
        LoweringKind::ClosureConstruct { case } => {
            closures::construct(context, recipe, prototype, *case).map(Some)
        }
        LoweringKind::ClosureDispatch => closures::dispatch(context, recipe, prototype).map(Some),
        LoweringKind::RuleCheck {
            rule,
            fingerprint,
            label,
            case,
            must,
        } => rules::check(
            context,
            recipe,
            prototype,
            rules::Identity {
                rule,
                fingerprint,
                label,
                case: *case,
                must: *must,
            },
        )
        .map(Some),
        LoweringKind::Prelude { operation } => {
            prelude::instantiate(context, recipe, prototype, operation)
        }
    }
}

/// True grants exactly the representation operations of the regenerated body.
/// False retains ordinary public-access checks for every instruction.
pub(super) fn verify(
    program: &VerifiedProgram,
    input: &ConceptInput,
    id: FunctionId,
    recipe: &LoweringRecipe,
) -> Result<bool, VerificationError> {
    let context = Context {
        functions: program.functions(),
        records: program.records(),
        variants: program.variants(),
        metadata: program.metadata(),
        rules: program.rules(),
        origins: &input.function_origins,
    };
    let actual = context.function(id)?;
    if let Some(expected) = instantiate(&context, recipe, actual)? {
        let comparison = super::templates::Context {
            records: program.records(),
            variants: program.variants(),
            metadata: program.metadata(),
            plans: &input.comparison_plans,
        };
        let bindings = super::templates::Bindings {
            helpers: input
                .function_origins
                .iter()
                .enumerate()
                .filter_map(|(index, origin)| match origin {
                    FunctionOrigin::Generated {
                        recipe: GeneratedRecipe::Comparison(recipe),
                    } => Some((recipe.clone(), FunctionId(index))),
                    _ => None,
                })
                .collect(),
        };
        let expected = super::templates::rewrite_function(&comparison, &bindings, &expected)
            .map_err(|_| bad())?;
        super::templates::canonical::equivalent(actual, &expected).map_err(|_| bad())?;
        Ok(true)
    } else {
        let mut calls = BTreeSet::new();
        for block in &actual.blocks {
            for instruction in &block.instructions {
                match instruction.operation {
                    Operation::Call { function, .. }
                    | Operation::Tasks { function, .. }
                    | Operation::Workers { function, .. }
                    | Operation::HttpServe { function, .. } => {
                        calls.insert(function.0);
                    }
                    _ => {}
                }
            }
            if let Terminator::TailCall { function, .. } = block.terminator {
                calls.insert(function.0);
            }
        }
        // Comparison admission independently regenerates these derived callees.
        // Every original neutral helper edge must still be present exactly once
        // in the retained set; repeated instructions may call that target.
        calls.retain(|id| {
            !matches!(
                input.function_origins.get(*id),
                Some(FunctionOrigin::Generated {
                    recipe: GeneratedRecipe::Comparison(_)
                })
            )
        });
        if calls != recipe.targets.iter().map(|id| id.0).collect()
            || calls.len() != recipe.targets.len()
            || recipe
                .targets
                .iter()
                .any(|id| context.lowering(*id).is_err())
        {
            return Err(bad());
        }
        Ok(false)
    }
}

/// An admitted closure constructor can execute in its caller's allocation frame.
/// Its complete canonical body and capture/dispatcher signatures were verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClosureConstruction {
    pub variant: crate::VariantId,
    pub case: usize,
    pub environment: Option<crate::RecordId>,
}

impl VerifiedProgram {
    pub fn closure_construction(&self, function: FunctionId) -> Option<ClosureConstruction> {
        let FunctionOrigin::Generated {
            recipe: GeneratedRecipe::ExistingLowering(recipe),
        } = self.concepts()?.origin(function)?
        else {
            return None;
        };
        let LoweringKind::ClosureConstruct { case } = recipe.kind else {
            return None;
        };
        let Type::Variant(variant) = self.functions().get(function.0)?.result_type else {
            return None;
        };
        let environment = match self.variants().get(variant.0)?.cases.get(case)?.payload {
            Some(Type::Record(record)) => Some(record),
            None => None,
            _ => return None,
        };
        Some(ClosureConstruction {
            variant,
            case,
            environment,
        })
    }
}

#[cfg(test)]
mod tests;
