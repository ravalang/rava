//! Borrowed checked layouts and type recipes in the caller's exact authority.
use super::super::*;
use concepts::{CheckedConcept, CheckedMembers};
#[cfg(test)]
use concepts::{Construction, MemberAccess, Representation};
use rava_source::identity::SymbolKey;
use std::mem::size_of;

pub(super) mod basic;
mod pattern;
mod query;
mod recipe;

#[cfg(test)]
pub(in crate::elaboration) use query::semantic_shape_root_with_work;
pub(in crate::elaboration) use query::{
    CatalogScope, ClosedEmptyProfile, catalog_scope_workspace_bytes,
    closed_catalog_empty_with_work, semantic_shape_scoped_with_work, semantic_shape_with_work,
};
pub(in crate::elaboration) use recipe::{
    RecipeArguments, RecipeNode, RecipeParameters, TypeRecipe,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::elaboration) enum ShapeKind {
    Scalar,
    Function,
    Opaque,
    Record,
    Variant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::elaboration) enum ShapeScalar {
    Int,
    Number,
    String,
    Bool,
    Unit,
    Never,
}

/// Fixed providers share these recipes with their ordinary Ty materializer.
pub(in crate::elaboration) enum RecipeDefinition {
    Scalar(ShapeScalar),
    Argument(usize),
    Root,
    Named(&'static str, &'static [RecipeDefinition]),
    Function(
        &'static [(&'static str, RecipeDefinition)],
        &'static RecipeDefinition,
        u16,
    ),
}
pub(in crate::elaboration) struct FixedMember {
    pub(in crate::elaboration) name: &'static str,
    pub(in crate::elaboration) payload: Option<RecipeDefinition>,
}
pub(in crate::elaboration) struct FixedShape {
    pub(in crate::elaboration) name: &'static str,
    pub(in crate::elaboration) arity: usize,
    pub(in crate::elaboration) kind: ShapeKind,
    pub(in crate::elaboration) private: bool,
    pub(in crate::elaboration) members: &'static [FixedMember],
}

impl RecipeDefinition {
    fn materialize(&self, arguments: &[Ty], root: Option<&Ty>) -> Ty {
        match self {
            Self::Scalar(scalar) => scalar.materialize(),
            Self::Argument(ordinal) => arguments[*ordinal].clone(),
            Self::Root => root
                .expect("ordinary recursive recipe has its exact root")
                .clone(),
            Self::Named(name, children) => Ty::named(
                name,
                children
                    .iter()
                    .map(|child| child.materialize(arguments, root))
                    .collect(),
            ),
            Self::Function(parameters, result, effects) => Ty::Function(
                parameters
                    .iter()
                    .map(|(label, value)| ((*label).into(), value.materialize(arguments, root)))
                    .collect(),
                Box::new(result.materialize(arguments, root)),
                *effects,
            ),
        }
    }
}
impl ShapeScalar {
    fn materialize(self) -> Ty {
        match self {
            Self::Int => Ty::Int,
            Self::Number => Ty::Number,
            Self::String => Ty::String,
            Self::Bool => Ty::Bool,
            Self::Unit => Ty::Unit,
            Self::Never => Ty::Never,
        }
    }
}
impl FixedShape {
    pub(in crate::elaboration) fn fields(&self, args: &[Ty]) -> Vec<(&'static str, Ty)> {
        self.members
            .iter()
            .map(|member| {
                (
                    member.name,
                    member
                        .payload
                        .as_ref()
                        .expect("record field recipe")
                        .materialize(args, None),
                )
            })
            .collect()
    }
    pub(in crate::elaboration) fn cases(
        &self,
        args: &[Ty],
        root: Option<&Ty>,
    ) -> Vec<(String, Option<Ty>)> {
        self.members
            .iter()
            .map(|member| {
                (
                    member.name.into(),
                    member
                        .payload
                        .as_ref()
                        .map(|recipe| recipe.materialize(args, root)),
                )
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(in crate::elaboration) struct CheckedShapeRule<'a> {
    #[cfg(test)]
    subject: &'a Ty,
    fingerprint: &'a str,
    span: Span,
    declaration: Option<&'a SymbolKey>,
}
impl<'a> CheckedShapeRule<'a> {
    #[cfg(test)]
    pub(in crate::elaboration) fn subject(self) -> &'a Ty {
        self.subject
    }
    pub(in crate::elaboration) fn fingerprint(self) -> &'a str {
        self.fingerprint
    }
    pub(in crate::elaboration) fn span(self) -> Span {
        self.span
    }
    pub(in crate::elaboration) fn declaration(self) -> Option<&'a SymbolKey> {
        self.declaration
    }
}

#[derive(Clone, Copy)]
enum Members<'a> {
    Empty,
    Checked(&'a CheckedMembers),
    Fixed(&'static [FixedMember]),
    Resource(&'static rava_core::resources::Shape),
}

/// A synchronous root loan; a borrowed nominal carries exactly zero arguments.
#[derive(Clone, Copy)]
pub(in crate::elaboration) enum ShapeRoot<'a> {
    Type(&'a Ty),
    Nominal(&'a str),
}

#[derive(Clone, Copy)]
pub(in crate::elaboration) struct SemanticShape<'a> {
    kind: ShapeKind,
    concept: Option<&'a CheckedConcept>,
    resource: Option<&'static rava_core::resources::Shape>,
    catalog_selection: Option<query::CatalogSelection>,
    rule: Option<CheckedShapeRule<'a>>,
    parameters: &'a [usize],
    arguments: &'a [Ty],
    root: ShapeRoot<'a>,
    members: Members<'a>,
    private: bool,
    catalog_name: Option<&'static str>,
    at: Span,
}
impl<'a> SemanticShape<'a> {
    pub(in crate::elaboration) fn catalog_name(self) -> Option<&'static str> {
        self.resource
            .map(|resource| resource.name)
            .or(self.catalog_name)
    }
    pub(in crate::elaboration) fn kind(self) -> ShapeKind {
        self.kind
    }
    pub(in crate::elaboration) fn declaration(self) -> Option<&'a SymbolKey> {
        self.concept.map(|concept| &concept.declaration)
    }
    pub(in crate::elaboration) fn resource(self) -> Option<&'static rava_core::resources::Shape> {
        self.resource
    }
    pub(in crate::elaboration) fn validation_rule(self) -> Option<CheckedShapeRule<'a>> {
        self.rule
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn parameters(self) -> &'a [usize] {
        self.parameters
    }
    pub(in crate::elaboration) fn arguments(self) -> &'a [Ty] {
        self.arguments
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn source_private(self) -> bool {
        self.private
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn representation(self) -> Option<Representation> {
        self.concept.map(|concept| concept.representation)
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn construction(self) -> Option<Construction> {
        self.concept.map(|concept| concept.construction)
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn recipe(self) -> TypeRecipe<'a> {
        TypeRecipe::root(self.root, self.at)
    }
    pub(in crate::elaboration) fn members(self) -> ShapeMembers<'a> {
        ShapeMembers {
            shape: self,
            index: 0,
        }
    }
}

pub(in crate::elaboration) struct ShapeMembers<'a> {
    shape: SemanticShape<'a>,
    index: usize,
}
#[derive(Clone, Copy)]
pub(in crate::elaboration) struct ShapeMember<'a> {
    name: &'a str,
    #[cfg(test)]
    span: Span,
    #[cfg(test)]
    modifier: Option<Span>,
    #[cfg(test)]
    access: MemberAccess,
    recipe: Option<TypeRecipe<'a>>,
}
impl<'a> ShapeMember<'a> {
    pub(in crate::elaboration) fn name(self) -> &'a str {
        self.name
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn span(self) -> Span {
        self.span
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn modifier(self) -> Option<Span> {
        self.modifier
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn access(self) -> MemberAccess {
        self.access
    }
    pub(in crate::elaboration) fn recipe(self) -> Option<TypeRecipe<'a>> {
        self.recipe
    }
}
impl<'a> ShapeMembers<'a> {
    pub(in crate::elaboration) fn next_with_work(
        &mut self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<ShapeMember<'a>>, Diagnostic> {
        charge(5)?;
        let shape = self.shape;
        let result = match shape.members {
            Members::Empty => None,
            Members::Checked(CheckedMembers::Record(fields)) => {
                fields.get(self.index).map(|field| ShapeMember {
                    name: &field.name,
                    #[cfg(test)]
                    span: field.source,
                    #[cfg(test)]
                    modifier: field.modifier,
                    #[cfg(test)]
                    access: field.access,
                    recipe: Some(TypeRecipe::checked(
                        &field.ty,
                        shape.parameters,
                        shape.arguments,
                        shape.at,
                    )),
                })
            }
            Members::Checked(CheckedMembers::Variant(cases)) => {
                cases
                    .get(self.index)
                    .map(|(name, payload, _span)| ShapeMember {
                        name,
                        #[cfg(test)]
                        span: *_span,
                        #[cfg(test)]
                        modifier: None,
                        #[cfg(test)]
                        access: MemberAccess::Public,
                        recipe: payload.as_ref().map(|ty| {
                            TypeRecipe::checked(ty, shape.parameters, shape.arguments, shape.at)
                        }),
                    })
            }
            Members::Fixed(members) => members.get(self.index).map(|member| ShapeMember {
                name: member.name,
                #[cfg(test)]
                span: shape.at,
                #[cfg(test)]
                modifier: None,
                #[cfg(test)]
                access: MemberAccess::Public,
                recipe: member
                    .payload
                    .as_ref()
                    .map(|recipe| TypeRecipe::fixed(recipe, shape.arguments, shape.root, shape.at)),
            }),
            Members::Resource(resource) => {
                resource
                    .fields
                    .get(self.index)
                    .map(|(name, pattern)| ShapeMember {
                        name,
                        #[cfg(test)]
                        span: shape.at,
                        #[cfg(test)]
                        modifier: None,
                        #[cfg(test)]
                        access: MemberAccess::Public,
                        recipe: (!pattern.is_empty()).then(|| {
                            TypeRecipe::pattern(
                                pattern,
                                resource.generics,
                                shape.arguments,
                                shape.at,
                            )
                        }),
                    })
            }
        };
        charge(4)?;
        if result.is_some() {
            self.index += 1;
        }
        Ok(result)
    }
}

fn invalid(at: Span, detail: &'static str) -> Diagnostic {
    debug_assert!(detail.len() <= REFERENCE_TEXT_BYTES);
    interface_concepts::reference_failure("borrowed checked shape", detail, at)
}

// The caller admits bounded reference evidence and construction temporaries.
const REFERENCE_TEXT_BYTES: usize = 256;
type ErrorPublicationWorkspace = (
    Diagnostic,
    rava_source::diagnostic::Explanation,
    rava_source::diagnostic::Fact,
    rava_source::diagnostic::FactValue,
    rava_source::Label,
    String,
    Box<str>,
    [usize; 3],
);
fn error_publication_bytes() -> usize {
    size_of::<ErrorPublicationWorkspace>()
        + size_of::<rava_source::diagnostic::Explanation>()
        + size_of::<rava_source::PresentationClipping>()
        + 4 * size_of::<rava_source::Label>()
        + 4 * size_of::<rava_source::diagnostic::Fact>()
        + 4 * REFERENCE_TEXT_BYTES
        + "borrowed checked shape".len()
        + "R068".len()
}

type QueryWorkspace<'a> = (
    [ShapeRoot<'a>; 2],
    [&'a Checker<'a>; 2],
    &'a Ty,
    &'a str,
    &'a [Ty],
    Option<&'a CheckedConcept>,
    Option<CheckedShapeRule<'a>>,
    Option<SemanticShape<'a>>,
    [&'a SymbolKey; 2],
    Span,
    [usize; 8],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<SemanticShape<'a>, Diagnostic>,
    Result<(), Diagnostic>,
    Diagnostic,
);
type RecipeWorkspace<'a> = (
    bool,
    [ShapeRoot<'a>; 2],
    &'a RecipeArguments<'a>,
    Result<bool, Diagnostic>,
    TypeRecipe<'a>,
    Option<RecipeNode<'a>>,
    RecipeArguments<'a>,
    RecipeParameters<'a>,
    ShapeMembers<'a>,
    Option<ShapeMember<'a>>,
    Span,
    [usize; 8],
    [&'a str; 3],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<Option<ShapeMember<'a>>, Diagnostic>,
    Result<RecipeNode<'a>, Diagnostic>,
    Result<Option<TypeRecipe<'a>>, Diagnostic>,
    Diagnostic,
);
pub(in crate::elaboration) fn shape_query_workspace_bytes() -> usize {
    size_of::<QueryWorkspace<'_>>()
        + query::workspace_bytes()
        + rava_core::source_ownership::SourceOwnershipTable::query_work_metadata_bytes::<Diagnostic>(
        )
        + error_publication_bytes()
}
pub(in crate::elaboration) fn shape_recipe_workspace_bytes() -> usize {
    size_of::<RecipeWorkspace<'_>>()
        + pattern::workspace_bytes()
        + recipe::scalar_selector_workspace_bytes()
        + error_publication_bytes()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(in crate::elaboration) use query::published_closed_empty;
