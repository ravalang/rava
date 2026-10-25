//! Structural facts use the caller's checked row and one admitted operation.
use super::super::*;
#[cfg(test)]
use crate::elaboration::types::semantic_shape_with_work;
use crate::elaboration::types::{
    CatalogScope, ClosedEmptyProfile, RecipeArguments, RecipeNode, RecipeParameters, SemanticShape,
    ShapeKind, ShapeMember, ShapeMembers, ShapeRoot, ShapeScalar, TypeRecipe,
    catalog_scope_workspace_bytes, closed_catalog_empty_with_work, semantic_shape_scoped_with_work,
    shape_query_workspace_bytes, shape_recipe_workspace_bytes,
};
use rava_source::identity::SymbolKey;
use std::{mem::size_of, slice, sync::Arc};
use storage::{
    AdmittedTask,
    building::{BuiltGenericFacts, BuiltValue, TemporaryCharge, ValueBuilder},
    shared::Session,
};

type Builder<'build, 'a, 'm> = ValueBuilder<'build, 'a, 'm>;
type Built<'build, 'a, 'm> = BuiltValue<'build, 'a, 'm>;
type Answer<'build, 'a, 'm> = Result<Built<'build, 'a, 'm>, Diagnostic>;

struct Caller<'input, 'a, 'm> {
    function: TaskFunction<'a, 'm>,
    signature: &'a Signature,
    incoming: &'input GenericFacts<'a, 'm>,
    at: Span,
}

#[derive(Clone, Copy)]
enum Owner<'ty> {
    Nominal(&'ty SymbolKey),
    Rule {
        key: Option<&'ty SymbolKey>,
        fingerprint: &'ty str,
        span: Span,
    },
    Catalog(&'ty str),
}
#[derive(Clone, Copy)]
enum Mark<'ty> {
    Var(usize),
    Nominal {
        owner: Owner<'ty>,
        arguments: &'ty [Ty],
    },
}
struct Path<'ty> {
    parent: Option<&'ty Path<'ty>>,
    mark: Mark<'ty>,
    level: usize,
}

type StructuralPreparation<'ty> = (
    &'ty str,
    &'ty [Ty],
    Owner<'ty>,
    CanonicalHead,
    Option<usize>,
);

struct TemporaryTy<'build> {
    value: Ty,
    charge: TemporaryCharge<'build>,
}
struct TemporaryVector<'build, T> {
    values: Vec<T>,
    buffer: TemporaryCharge<'build>,
    descendants: TemporaryCharge<'build>,
}

#[derive(Clone, Copy)]
struct EmptyProfile {
    type_levels: usize,
    value_levels: usize,
    nodes: usize,
}
#[derive(Clone, Copy)]
pub(super) struct RetainedEmpty<'a, 'm> {
    view: CheckedRowView<'a, 'm>,
    head: RetainedHead,
    profile: EmptyProfile,
}
// These identities belong only to this immutable checked-row loan. They are
// process-local addresses and never enter a language or serialized interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RetainedHead {
    Checked(usize),
    Catalog { address: usize, length: usize },
}
type RetainedKey = (usize, RetainedHead);
impl RetainedEmpty<'_, '_> {
    fn key(&self) -> RetainedKey {
        (std::ptr::from_ref(self.view.checker()).addr(), self.head)
    }
}
struct RetainedProofs<'cache, 'a, 'm> {
    entries: &'cache mut Vec<RetainedEmpty<'a, 'm>>,
    view: CheckedRowView<'a, 'm>,
}
#[derive(Clone, Copy)]
enum CanonicalHead {
    Checked(usize),
    Catalog(&'static str),
    Unavailable,
}
impl CanonicalHead {
    fn retained(self) -> Option<RetainedHead> {
        match self {
            Self::Checked(address) => Some(RetainedHead::Checked(address)),
            Self::Catalog(name) => Some(RetainedHead::Catalog {
                address: name.as_ptr().addr(),
                length: name.len(),
            }),
            Self::Unavailable => None,
        }
    }
}

// Capacity growth belongs to the enclosing Transfer. Search inspects only
// fixed-size exact identities; insertion admits every moved entry before it
// uses the already-retained capacity.
fn retained_position(
    entries: &[RetainedEmpty<'_, '_>],
    key: RetainedKey,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<Result<usize, usize>, Diagnostic> {
    builder.charge(3)?;
    let (mut lower, mut upper) = (0, entries.len());
    while lower < upper {
        builder.charge(12)?;
        let middle = lower + (upper - lower) / 2;
        match entries[middle].key().cmp(&key) {
            std::cmp::Ordering::Less => lower = middle + 1,
            std::cmp::Ordering::Greater => upper = middle,
            std::cmp::Ordering::Equal => return Ok(Ok(middle)),
        }
    }
    Ok(Err(lower))
}
struct EmptyProof {
    name: String,
    profile: EmptyProfile,
}
struct PendingEmpty {
    outside: usize,
    type_base: usize,
    value_base: usize,
    type_max: usize,
    value_max: usize,
    nodes_before: usize,
    skipped_nodes: usize,
    eligible: bool,
}
struct EmptyProofs<'cache, 'build, 'a, 'm> {
    retained: Option<RetainedProofs<'cache, 'a, 'm>>,
    enabled: bool,
    catalog_scope: Option<CatalogScope<'a, 'm>>,
    catalog_attempted: bool,
    entries: TemporaryVector<'build, EmptyProof>,
    pending: TemporaryVector<'build, PendingEmpty>,
    #[cfg(test)]
    hits: usize,
}

// A proof belongs to one fixed checked caller query. Only a complete closed
// zero-argument nominal may publish one. An external recursion cut cannot
// establish independent emptiness; internal cuts retain the complete component.
impl<'cache, 'build, 'a, 'm> EmptyProofs<'cache, 'build, 'a, 'm> {
    fn new(enabled: bool, builder: &mut Builder<'build, 'a, 'm>) -> Result<Self, Diagnostic> {
        builder.charge(2)?;
        Ok(Self {
            retained: None,
            enabled,
            catalog_scope: None,
            catalog_attempted: false,
            entries: TemporaryVector::new(builder)?,
            pending: TemporaryVector::new(builder)?,
            #[cfg(test)]
            hits: 0,
        })
    }
    fn with_retained(
        view: CheckedRowView<'a, 'm>,
        entries: &'cache mut Vec<RetainedEmpty<'a, 'm>>,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<Self, Diagnostic> {
        let mut proofs = Self::new(true, builder)?;
        proofs.retained = Some(RetainedProofs { entries, view });
        Ok(proofs)
    }
    fn prepare_catalog_scope(
        &mut self,
        view: CheckedRowView<'a, 'm>,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        builder.charge(2)?;
        if self.catalog_attempted {
            return Ok(());
        }
        let scope = builder.with_shared_work(|charge| CatalogScope::prepare(view, charge))?;
        builder.charge(2)?;
        self.catalog_scope = scope;
        self.catalog_attempted = true;
        Ok(())
    }
    fn type_depth(
        &mut self,
        depth: usize,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        // Completed children propagate their absolute maxima to this frame.
        builder.charge(1)?;
        if let Some(pending) = self.pending.values.last_mut() {
            builder.charge(3)?;
            pending.type_max = pending.type_max.max(depth);
        }
        Ok(())
    }
    fn value_depth(
        &mut self,
        depth: usize,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        builder.charge(1)?;
        if let Some(pending) = self.pending.values.last_mut() {
            builder.charge(3)?;
            pending.value_max = pending.value_max.max(depth);
        }
        Ok(())
    }
    fn dependency(&mut self, builder: &mut Builder<'build, 'a, 'm>) -> Result<(), Diagnostic> {
        builder.charge(1)?;
        for pending in &mut self.pending.values {
            builder.charge(2)?;
            pending.eligible = false;
        }
        Ok(())
    }
    fn cut(
        &mut self,
        level: usize,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        builder.charge(1)?;
        for pending in &mut self.pending.values {
            builder.charge(3)?;
            if level <= pending.outside {
                pending.eligible = false;
            }
        }
        Ok(())
    }
    fn lookup(
        &mut self,
        name: &str,
        head: CanonicalHead,
        type_depth: usize,
        value_depth: usize,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<Option<EmptyProfile>, Diagnostic> {
        if let Some(retained) = &self.retained {
            builder.charge(4)?;
            if let Some(head) = head.retained() {
                let key = (std::ptr::from_ref(retained.view.checker()).addr(), head);
                if let Ok(index) = retained_position(retained.entries, key, builder)? {
                    let profile = retained.entries[index].profile;
                    return self.qualify(profile, type_depth, value_depth, builder);
                }
            }
        }
        for index in 0..self.entries.values.len() {
            builder.charge(3)?;
            let entry = &self.entries.values[index];
            if !text_equal(name, &entry.name, builder)? {
                continue;
            }
            let profile = entry.profile;
            return self.qualify(profile, type_depth, value_depth, builder);
        }
        Ok(None)
    }
    fn qualify(
        &mut self,
        profile: EmptyProfile,
        type_depth: usize,
        value_depth: usize,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<Option<EmptyProfile>, Diagnostic> {
        let nodes = builder.materialized_nodes()?;
        builder.charge(8)?;
        if type_depth.saturating_add(profile.type_levels) >= MAX_TYPE_DEPTH
            || value_depth.saturating_add(profile.value_levels) > MAX_TYPE_DEPTH
            || nodes.saturating_add(profile.nodes) > MAX_MATERIALIZED_TYPE_NODES
        {
            return Ok(None);
        }
        self.type_depth(type_depth + profile.type_levels, builder)?;
        self.value_depth(value_depth + profile.value_levels, builder)?;
        for pending in &mut self.pending.values {
            builder.charge(3)?;
            pending.skipped_nodes = pending
                .skipped_nodes
                .saturating_add(profile.nodes.saturating_sub(1));
        }
        #[cfg(test)]
        {
            self.hits += 1;
        }
        Ok(Some(profile))
    }
    fn begin(
        &mut self,
        outside: usize,
        type_depth: usize,
        value_depth: usize,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<Option<usize>, Diagnostic> {
        builder.charge(3)?;
        if !self.enabled || self.entries.values.len() >= MAX_MATERIALIZED_TYPE_NODES {
            return Ok(None);
        }
        let nodes_before = builder.materialized_nodes()?;
        let index = self.pending.values.len();
        let descendants = builder.reserve_temporary(0)?;
        self.pending.push(
            PendingEmpty {
                outside,
                type_base: type_depth,
                value_base: value_depth,
                type_max: type_depth,
                value_max: value_depth,
                nodes_before,
                skipped_nodes: 0,
                eligible: true,
            },
            descendants,
            builder,
        )?;
        Ok(Some(index))
    }
    fn finish(
        &mut self,
        index: Option<usize>,
        name: &str,
        head: CanonicalHead,
        value: &Built<'build, 'a, 'm>,
        builder: &mut Builder<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        let Some(index) = index else { return Ok(()) };
        builder.charge(5)?;
        assert_eq!(index + 1, self.pending.values.len());
        let pending = self.pending.values.pop().expect("active empty proof");
        // Even an ineligible child contributes depths to an eligible ancestor.
        builder.charge(2)?;
        if let Some(parent) = self.pending.values.last_mut() {
            builder.charge(7)?;
            parent.type_max = parent.type_max.max(pending.type_max);
            parent.value_max = parent.value_max.max(pending.value_max);
        }
        if !pending.eligible
            || self.entries.values.len() >= MAX_MATERIALIZED_TYPE_NODES
            || !builder.empty_fact(value)?
        {
            return Ok(());
        }
        let nodes = builder
            .materialized_nodes()?
            .saturating_sub(pending.nodes_before)
            .saturating_add(pending.skipped_nodes);
        let profile = EmptyProfile {
            type_levels: pending.type_max.saturating_sub(pending.type_base),
            value_levels: pending.value_max.saturating_sub(pending.value_base),
            nodes,
        };
        let mut publication = None;
        if let Some(retained) = &self.retained
            && retained.entries.len() < retained.entries.capacity()
            && retained.entries.len() < MAX_MATERIALIZED_TYPE_NODES
        {
            builder.charge(4)?;
            if let Some(head) = head.retained() {
                let key = (std::ptr::from_ref(retained.view.checker()).addr(), head);
                if let Err(index) = retained_position(retained.entries, key, builder)? {
                    let words = size_of::<RetainedEmpty<'_, '_>>().div_ceil(size_of::<usize>());
                    builder.charge(
                        (retained.entries.len() - index + 1)
                            .saturating_mul(words)
                            .saturating_add(4),
                    )?;
                    publication = Some((index, head));
                }
            }
        }
        // The admitted canonical entry already owns this complete proof.
        // Retain the owned-name fallback only when no insertion was prepared.
        builder.charge(2)?;
        if publication.is_none() {
            let (name, charge) = temporary_text(name, builder)?;
            self.entries
                .push(EmptyProof { name, profile }, charge, builder)?;
        }
        if let Some((index, head)) = publication {
            let retained = self.retained.as_mut().expect("prepared retained proof");
            retained.entries.insert(
                index,
                RetainedEmpty {
                    view: retained.view,
                    head,
                    profile,
                },
            );
        }
        Ok(())
    }
    fn release(self, builder: &mut Builder<'build, 'a, 'm>) -> Result<(), Diagnostic> {
        builder.charge(
            self.entries
                .values
                .len()
                .saturating_mul(8)
                .saturating_add(3),
        )?;
        assert!(self.pending.values.is_empty());
        let (entries, entries_charge) = self.entries.into_parts(builder)?;
        let (pending, pending_charge) = self.pending.into_parts(builder)?;
        // Keys have exact admitted backing, and all retained capacities remain
        // charged until their physical owners drop.
        drop(entries);
        drop(pending);
        builder.release_temporary(entries_charge)?;
        builder.release_temporary(pending_charge)
    }
}

type EmptyProofWorkspace<'input, 'build, 'a, 'm> = (
    Option<CatalogScope<'a, 'm>>,
    bool,
    Result<Option<CatalogScope<'a, 'm>>, Diagnostic>,
    EmptyProofs<'input, 'build, 'a, 'm>,
    EmptyProof,
    EmptyProfile,
    PendingEmpty,
    Option<EmptyProfile>,
    Option<usize>,
    [&'input str; 2],
    &'input Built<'build, 'a, 'm>,
    [TemporaryCharge<'build>; 4],
    slice::Iter<'input, EmptyProof>,
    slice::IterMut<'input, PendingEmpty>,
    [usize; 8],
    [Result<(), Diagnostic>; 3],
    Result<Option<EmptyProfile>, Diagnostic>,
    Result<bool, Diagnostic>,
    Result<usize, Diagnostic>,
    [Vec<EmptyProof>; 2],
    [Vec<PendingEmpty>; 2],
    Result<(Vec<EmptyProof>, TemporaryCharge<'build>), Diagnostic>,
    Result<(Vec<PendingEmpty>, TemporaryCharge<'build>), Diagnostic>,
    (String, TemporaryCharge<'build>),
    Result<(String, TemporaryCharge<'build>), Diagnostic>,
    Option<PendingEmpty>,
    Result<Option<usize>, Diagnostic>,
    Result<EmptyProofs<'input, 'build, 'a, 'm>, Diagnostic>,
    Result<TemporaryVector<'build, EmptyProof>, Diagnostic>,
    Result<TemporaryVector<'build, PendingEmpty>, Diagnostic>,
    std::ops::Range<usize>,
    &'input EmptyProof,
    Option<&'input mut PendingEmpty>,
    RetainedEmpty<'a, 'm>,
    RetainedProofs<'input, 'a, 'm>,
    CanonicalHead,
    Option<RetainedProofs<'input, 'a, 'm>>,
    RetainedHead,
    Option<RetainedHead>,
    [RetainedKey; 2],
    Option<(usize, RetainedHead)>,
    std::cmp::Ordering,
    &'input mut Vec<RetainedEmpty<'a, 'm>>,
    Option<&'input RetainedEmpty<'a, 'm>>,
    Result<Result<usize, usize>, Diagnostic>,
);

// These headers describe every recursive owner, inactive enum, callback and
// return slot. The complete bounded frame inventory is a caller baseline.
type TypeFrame<'input, 'build, 'a, 'm> = (
    ClosedEmptyProfile,
    Option<ClosedEmptyProfile>,
    EmptyProfile,
    Result<Option<ClosedEmptyProfile>, Diagnostic>,
    ShapeRoot<'input>,
    bool,
    Result<bool, Diagnostic>,
    &'input mut EmptyProofs<'input, 'build, 'a, 'm>,
    Option<usize>,
    CanonicalHead,
    [&'input Ty; 3],
    [Option<&'input Path<'input>>; 2],
    Path<'input>,
    Owner<'input>,
    Caller<'input, 'a, 'm>,
    SemanticShape<'input>,
    ShapeMembers<'input>,
    [Option<ShapeMember<'input>>; 2],
    TypeRecipe<'input>,
    Option<RecipeNode<'input>>,
    Built<'build, 'a, 'm>,
    [Option<Built<'build, 'a, 'm>>; 2],
    Answer<'build, 'a, 'm>,
    Result<SemanticShape<'input>, Diagnostic>,
    Result<Option<ShapeMember<'input>>, Diagnostic>,
    [&'input str; 3],
    slice::Iter<'input, Ty>,
    [usize; 9],
    Span,
);
type MaterializeFrame<'input, 'build, 'a, 'm> = (
    &'input mut EmptyProofs<'input, 'build, 'a, 'm>,
    TypeRecipe<'input>,
    RecipeNode<'input>,
    RecipeArguments<'input>,
    RecipeParameters<'input>,
    TemporaryTy<'build>,
    [Option<TemporaryTy<'build>>; 2],
    TemporaryVector<'build, Ty>,
    TemporaryVector<'build, (String, Ty)>,
    [TemporaryCharge<'build>; 4],
    [String; 2],
    Box<Ty>,
    Arc<str>,
    [&'input Ty; 2],
    [&'input str; 3],
    slice::Iter<'input, Ty>,
    slice::Iter<'input, (String, Ty)>,
    Result<TemporaryTy<'build>, Diagnostic>,
    Result<Option<TypeRecipe<'input>>, Diagnostic>,
    Result<Option<(&'input str, TypeRecipe<'input>)>, Diagnostic>,
    [usize; 10],
);
type CopyDispatchFrame<'input, 'build, 'a, 'm> = (
    [&'input Ty; 2],
    &'input str,
    &'input [Ty],
    &'input [(String, Ty)],
    [&'input mut EmptyProofs<'input, 'build, 'a, 'm>; 2],
    [&'input mut Builder<'build, 'a, 'm>; 2],
    Option<usize>,
    [Result<(), Diagnostic>; 2],
    Result<TemporaryTy<'build>, Diagnostic>,
    [usize; 3],
    u16,
    Span,
);
type CompareFrame<'input> = (
    [&'input Ty; 2],
    [&'input str; 2],
    [Owner<'input>; 2],
    [Option<&'input Path<'input>>; 2],
    std::iter::Zip<slice::Iter<'input, Ty>, slice::Iter<'input, Ty>>,
    std::iter::Zip<slice::Iter<'input, (String, Ty)>, slice::Iter<'input, (String, Ty)>>,
    Result<bool, Diagnostic>,
    [usize; 6],
);
type SignatureFrame<'input, 'build, 'a, 'm> = (
    &'input mut EmptyProofs<'input, 'build, 'a, 'm>,
    [&'input Ty; 3],
    [&'input str; 2],
    [Option<&'input Path<'input>>; 2],
    Path<'input>,
    SemanticShape<'input>,
    slice::Iter<'input, Ty>,
    slice::Iter<'input, (String, Ty)>,
    Result<SemanticShape<'input>, Diagnostic>,
    Result<(), Diagnostic>,
    [usize; 7],
    bool,
);
type CallerInventoryWorkspace<'input, 'a, 'm> = (
    [TaskFunction<'a, 'm>; 2],
    [&'input Signature; 2],
    &'input GenericFacts<'a, 'm>,
    slice::Iter<'input, usize>,
    slice::Iter<'input, String>,
    [usize; 5],
    Result<&'input Signature, Diagnostic>,
    Result<(), Diagnostic>,
);
type AdapterWorkspace<'input, 'build, 'a, 'm> = (
    Caller<'input, 'a, 'm>,
    &'input mut Builder<'build, 'a, 'm>,
    BuiltGenericFacts<'build, 'a, 'm>,
    Built<'build, 'a, 'm>,
    Option<Built<'build, 'a, 'm>>,
    [&'input Ty; 2],
    &'input [Ty],
    slice::Iter<'input, Ty>,
    [usize; 5],
    Span,
    [Result<(), Diagnostic>; 3],
    Result<AdmittedTask<Value<'a, 'm>>, Diagnostic>,
    Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic>,
    Diagnostic,
);

#[derive(Clone, Copy)]
enum TaskResultHead {
    List,
    Function,
}
type TaskResultFrame<'input, 'build, 'a, 'm> = (
    &'input mut EmptyProofs<'input, 'build, 'a, 'm>,
    Caller<'input, 'a, 'm>,
    [&'input Ty; 3],
    [Option<&'input Path<'input>>; 2],
    Path<'input>,
    TaskResultHead,
    SemanticShape<'input>,
    [&'input str; 2],
    &'input [Ty],
    &'input [(String, Ty)],
    &'input Signature,
    [&'input mut Builder<'build, 'a, 'm>; 2],
    Answer<'build, 'a, 'm>,
    Result<SemanticShape<'input>, Diagnostic>,
    [usize; 6],
    Span,
    Diagnostic,
);

// Shared API loans finish before recursive fact traversal begins. Their
// callback, borrowed cursor captures and both facade return slots coexist in
// this fixed caller arena; none owns a retained type expansion or Budget loan.
type SharedQueryWorkspace<'input, 'a, 'm> = (
    [Result<Option<ClosedEmptyProfile>, Diagnostic>; 2],
    &'input SemanticShape<'input>,
    Option<&'input CatalogScope<'a, 'm>>,
    [Result<Option<CatalogScope<'a, 'm>>, Diagnostic>; 2],
    ShapeRoot<'input>,
    &'input RecipeArguments<'input>,
    [Result<bool, Diagnostic>; 2],
    CheckedRowView<'a, 'm>,
    &'input Ty,
    TypeRecipe<'input>,
    &'input mut ShapeMembers<'input>,
    &'input mut RecipeArguments<'input>,
    &'input mut RecipeParameters<'input>,
    &'input mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Span,
    [Result<SemanticShape<'input>, Diagnostic>; 2],
    [Result<Option<ShapeMember<'input>>, Diagnostic>; 2],
    [Result<RecipeNode<'input>, Diagnostic>; 2],
    [Result<Option<TypeRecipe<'input>>, Diagnostic>; 2],
    [Result<Option<(&'input str, TypeRecipe<'input>)>, Diagnostic>; 2],
);

fn workspace_bytes() -> usize {
    size_of::<EmptyProofWorkspace<'_, '_, '_, '_>>()
        + size_of::<AdapterWorkspace<'_, '_, '_, '_>>()
        + size_of::<CallerInventoryWorkspace<'_, '_, '_>>()
        + size_of::<SharedQueryWorkspace<'_, '_, '_>>()
        + (MAX_TYPE_DEPTH + 1)
            * (size_of::<TypeFrame<'_, '_, '_, '_>>()
                + size_of::<MaterializeFrame<'_, '_, '_, '_>>()
                + size_of::<CopyDispatchFrame<'_, '_, '_, '_>>()
                + size_of::<CompareFrame<'_>>()
                + size_of::<SignatureFrame<'_, '_, '_, '_>>())
        + shape_query_workspace_bytes()
        + shape_recipe_workspace_bytes()
        + catalog_scope_workspace_bytes()
}

#[cfg(test)]
pub(super) fn type_value<'a, 'm>(
    caller: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    type_value_mode::<true>(caller, incoming, ty, retained, at, session)
}

#[cfg(test)]
fn type_value_mode<'a, 'm, const PROOFS: bool>(
    caller: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    session.build_value(retained.saturating_add(workspace_bytes()), at, |builder| {
        let caller = caller_authority(caller, incoming, at, builder)?;
        let mut proofs = EmptyProofs::new(PROOFS, builder)?;
        let value = visit(&caller, ty, None, 0, 0, &mut proofs, builder)?;
        proofs.release(builder)?;
        builder.complete_value(value)
    })
}

pub(super) fn type_value_cached<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
    entries: &mut Vec<RetainedEmpty<'a, 'm>>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    session.build_value(retained.saturating_add(workspace_bytes()), at, |builder| {
        let caller = caller_authority(function, incoming, at, builder)?;
        let mut proofs = EmptyProofs::with_retained(function.view, entries, builder)?;
        let value = visit(&caller, ty, None, 0, 0, &mut proofs, builder)?;
        proofs.release(builder)?;
        builder.complete_value(value)
    })
}

#[cfg(test)]
fn task_result_value<'a, 'm>(
    caller: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    task_result_value_mode::<true>(caller, incoming, ty, retained, at, session)
}

#[cfg(test)]
fn task_result_value_mode<'a, 'm, const PROOFS: bool>(
    caller: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    let workspace =
        workspace_bytes() + MAX_TYPE_DEPTH * size_of::<TaskResultFrame<'_, '_, '_, '_>>();
    session.build_value(retained.saturating_add(workspace), at, |builder| {
        let caller = caller_authority(caller, incoming, at, builder)?;
        let mut proofs = EmptyProofs::new(PROOFS, builder)?;
        let value = task_result(
            &caller,
            ty,
            None,
            0,
            TaskResultHead::List,
            &mut proofs,
            builder,
        )?;
        proofs.release(builder)?;
        builder.complete_value(value)
    })
}

pub(super) fn task_result_value_cached<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
    entries: &mut Vec<RetainedEmpty<'a, 'm>>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    let workspace =
        workspace_bytes() + MAX_TYPE_DEPTH * size_of::<TaskResultFrame<'_, '_, '_, '_>>();
    session.build_value(retained.saturating_add(workspace), at, |builder| {
        let caller = caller_authority(function, incoming, at, builder)?;
        let mut proofs = EmptyProofs::with_retained(function.view, entries, builder)?;
        let value = task_result(
            &caller,
            ty,
            None,
            0,
            TaskResultHead::List,
            &mut proofs,
            builder,
        )?;
        proofs.release(builder)?;
        builder.complete_value(value)
    })
}

#[inline(never)]
fn task_result<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    ty: &Ty,
    path: Option<&Path<'_>>,
    depth: usize,
    head: TaskResultHead,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    checked_depth(depth, caller.at, builder)?;
    builder.charge(2)?;
    match ty {
        Ty::Var(id) => {
            let mut ancestor = path;
            loop {
                builder.charge(3)?;
                let Some(previous) = ancestor else { break };
                if matches!(previous.mark, Mark::Var(previous) if previous == *id) {
                    return Err(builder.reference(
                        "A Task job signature cannot occur on its own caller variable path.",
                    ));
                }
                ancestor = previous.parent;
            }
            builder.charge(4)?;
            let binding = caller
                .function
                .view
                .checker()
                .solver
                .retained_variables()
                .get(*id)
                .and_then(Option::as_ref)
                .ok_or_else(|| {
                    builder
                        .reference("A Task job result query needs its resolved caller signature.")
                })?;
            let next = Path {
                parent: path,
                level: path.map_or(1, |previous| previous.level + 1),
                mark: Mark::Var(*id),
            };
            return task_result(
                caller,
                binding,
                Some(&next),
                depth + 1,
                head,
                proofs,
                builder,
            );
        }
        Ty::Rigid { id, name } => {
            rigid_ordinal(caller, *id, name, builder)?;
            return Err(builder.reference(
                "A Task job head needs its checked List or Function signature before result inspection.",
            ));
        }
        _ => {}
    }
    let shape = builder.with_shared_work(|charge| {
        semantic_shape_scoped_with_work(
            caller.function.view,
            ShapeRoot::Type(ty),
            proofs.catalog_scope.as_ref(),
            caller.at,
            charge,
        )
    })?;
    builder.charge(5)?;
    match head {
        TaskResultHead::List => {
            let Ty::Named(name, arguments) = ty else {
                return Err(builder.reference("Task jobs need the checked builtin List shape."));
            };
            if shape.kind() != ShapeKind::Variant
                || shape.declaration().is_some()
                || shape.resource().is_some()
                || !text_equal(name, "List", builder)?
                || arguments.len() != 1
            {
                return Err(builder.reference("Task jobs need the checked builtin List shape."));
            }
            builder.charge(2)?;
            task_result(
                caller,
                &arguments[0],
                path,
                depth + 1,
                TaskResultHead::Function,
                proofs,
                builder,
            )
        }
        TaskResultHead::Function => {
            let Ty::Function(_, result, _) = ty else {
                return Err(
                    builder.reference("Each Task job needs its checked Function signature.")
                );
            };
            if shape.kind() != ShapeKind::Function {
                return Err(
                    builder.reference("Each Task job needs its checked Function signature.")
                );
            }
            inspect_function(caller, ty, path, depth, proofs, builder)?;
            visit(caller, result, path, depth + 1, 0, proofs, builder)
        }
    }
}

// The fixed private interface joins both checked owners and their admitted baseline.
#[allow(clippy::too_many_arguments)]
pub(in crate::elaboration::task_ownership) fn actual_facts<'a, 'm>(
    caller: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    callee: TaskFunction<'a, 'm>,
    arguments: &[Ty],
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
    session.build_generic_facts(retained.saturating_add(workspace_bytes()), at, |builder| {
        let caller = caller_authority(caller, incoming, at, builder)?;
        let target = signature(callee, builder)?;
        builder.charge(3)?;
        if target.rigids.len() != arguments.len() {
            return Err(builder.reference("Every callee generic ordinal needs its caller actual."));
        }
        let mut facts = builder.generics()?;
        let mut proofs = EmptyProofs::new(false, builder)?;
        for argument in arguments {
            builder.charge(2)?;
            let mut child = Some(visit(&caller, argument, None, 0, 0, &mut proofs, builder)?);
            builder.ordinal(&mut facts, &mut child)?;
        }
        builder.charge(1)?;
        proofs.release(builder)?;
        builder.complete_generics(facts)
    })
}

pub(in crate::elaboration::task_ownership) fn formal_facts<'a, 'm>(
    declaration: TaskFunction<'a, 'm>,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
    session.build_generic_facts(retained.saturating_add(workspace_bytes()), at, |builder| {
        let signature = signature(declaration, builder)?;
        let mut facts = builder.generics()?;
        for ordinal in 0..signature.rigids.len() {
            builder.charge(2)?;
            let mut child = Some(builder.formal(declaration, ordinal, 0)?);
            builder.ordinal(&mut facts, &mut child)?;
        }
        builder.charge(1)?;
        builder.complete_generics(facts)
    })
}

fn signature<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    builder: &mut Builder<'_, 'a, 'm>,
) -> Result<&'a Signature, Diagnostic> {
    builder.charge(5)?;
    let signature = &function.body().signature;
    if signature.rigids.len() != signature.generic_names.len()
        || signature.rigids.len() > rava_core::MAX_PARAMETERS
    {
        return Err(
            builder.reference("A task declaration keeps its complete ordered generic inventory.")
        );
    }
    for (ordinal, rigid) in signature.rigids.iter().enumerate() {
        builder.charge(4)?;
        let name = &signature.generic_names[ordinal];
        if name.is_empty() {
            return Err(builder.reference("A task generic keeps its original nonempty name."));
        }
        for previous in 0..ordinal {
            builder.charge(4)?;
            if signature.rigids[previous] == *rigid
                || text_equal(&signature.generic_names[previous], name, builder)?
            {
                return Err(builder.reference(
                    "Task generic identities and names are unique within their exact declaration.",
                ));
            }
        }
    }
    builder.charge(1)?;
    Ok(signature)
}

fn caller_authority<'input, 'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &'input GenericFacts<'a, 'm>,
    at: Span,
    builder: &mut Builder<'_, 'a, 'm>,
) -> Result<Caller<'input, 'a, 'm>, Diagnostic> {
    let signature = signature(function, builder)?;
    builder.charge(2)?;
    if incoming.len() != signature.rigids.len() {
        return Err(builder
            .reference("Incoming task facts keep every ordinal of the exact caller declaration."));
    }
    Ok(Caller {
        function,
        signature,
        incoming,
        at,
    })
}

fn text_equal(
    left: &str,
    right: &str,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<bool, Diagnostic> {
    builder.charge(3)?;
    if left.len() != right.len() {
        return Ok(false);
    }
    for (a, b) in left.as_bytes().iter().zip(right.as_bytes()) {
        builder.charge(3)?;
        if a != b {
            return Ok(false);
        }
    }
    builder.charge(1)?;
    Ok(true)
}

fn rigid_ordinal(
    caller: &Caller<'_, '_, '_>,
    id: usize,
    name: &str,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<usize, Diagnostic> {
    for (ordinal, rigid) in caller.signature.rigids.iter().enumerate() {
        builder.charge(3)?;
        if *rigid == id {
            builder.charge(1)?;
            if text_equal(&caller.signature.generic_names[ordinal], name, builder)? {
                return Ok(ordinal);
            }
            break;
        }
    }
    Err(builder
        .reference("A queried rigid needs its exact caller declaration, name and generic ordinal."))
}

#[inline(never)]
fn visit<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    ty: &Ty,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    checked_query_depth(type_depth, Some(value_depth), caller.at, proofs, builder)?;
    builder.charge(2)?;
    match ty {
        Ty::Var(id) => variable(caller, *id, path, type_depth, value_depth, proofs, builder),
        Ty::Rigid { id, name } => {
            proofs.dependency(builder)?;
            let ordinal = rigid_ordinal(caller, *id, name, builder)?;
            builder.charge(2)?;
            builder.copy(&caller.incoming[ordinal], value_depth)
        }
        _ => shaped(
            caller,
            ShapeRoot::Type(ty),
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        ),
    }
}

#[inline(never)]
fn variable<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    id: usize,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    proofs.dependency(builder)?;
    let mut ancestor = path;
    loop {
        builder.charge(3)?;
        let Some(previous) = ancestor else { break };
        if matches!(previous.mark, Mark::Var(previous) if previous == id) {
            return Err(builder
                .reference("A caller solver variable cannot occur on its own structural path."));
        }
        ancestor = previous.parent;
    }
    builder.charge(4)?;
    let binding = caller
        .function
        .view
        .checker()
        .solver
        .retained_variables()
        .get(id)
        .and_then(Option::as_ref)
        .ok_or_else(|| {
            builder.reference("A task type query needs the caller's resolved solver variable.")
        })?;
    let next = Path {
        parent: path,
        level: path.map_or(1, |previous| previous.level + 1),
        mark: Mark::Var(id),
    };
    visit(
        caller,
        binding,
        Some(&next),
        type_depth + 1,
        value_depth,
        proofs,
        builder,
    )
}

// Shared query and nominal preparation finish before recursive descent.
#[inline(never)]
fn prepared_shape<'ty, 'build, 'a: 'ty, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    root: ShapeRoot<'ty>,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<SemanticShape<'ty>, Diagnostic> {
    let shape = builder.with_shared_work(|charge| {
        semantic_shape_scoped_with_work(
            caller.function.view,
            root,
            proofs.catalog_scope.as_ref(),
            caller.at,
            charge,
        )
    })?;
    builder.charge(3)?;
    Ok(shape)
}

#[inline(never)]
fn shaped<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    root: ShapeRoot<'_>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    // A registered task-local exclusive kind stays with its task (Design 112).
    if let ShapeRoot::Nominal(name) = root
        && caller
            .function
            .view
            .checker()
            .standard_intrinsics
            .registered_affine(name)
    {
        return builder.local(value_depth);
    }
    let shape = prepared_shape(caller, root, proofs, builder)?;
    match shape.kind() {
        ShapeKind::Scalar => builder.empty(value_depth),
        ShapeKind::Function => {
            shaped_function(caller, root, path, type_depth, value_depth, proofs, builder)
        }
        ShapeKind::Opaque => shaped_opaque(shape, value_depth, builder),
        ShapeKind::Record | ShapeKind::Variant => shaped_structural(
            caller,
            shape,
            root,
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        ),
    }
}

#[inline(never)]
fn shaped_function<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    root: ShapeRoot<'_>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    builder.charge(2)?;
    let ShapeRoot::Type(ty) = root else {
        return Err(builder.reference("A function shape retains its original checked type."));
    };
    inspect_function(caller, ty, path, type_depth, proofs, builder)?;
    builder.empty(value_depth)
}

#[inline(never)]
fn shaped_opaque<'build, 'a, 'm>(
    shape: SemanticShape<'_>,
    value_depth: usize,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    builder.charge(2)?;
    let local = match shape.resource() {
        Some(resource) => {
            text_equal(resource.name, "Cell", builder)?
                || text_equal(resource.name, "Stream", builder)?
        }
        None => false,
    };
    if local {
        builder.local(value_depth)
    } else {
        builder.empty(value_depth)
    }
}

#[inline(never)]
#[allow(clippy::too_many_arguments)] // The admitted frame retains both independent type and Value depths.
fn prepare_structural_shape<'ty, 'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    shape: &SemanticShape<'ty>,
    root: ShapeRoot<'ty>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<Option<StructuralPreparation<'ty>>, Diagnostic> {
    builder.charge(8)?;
    let (name, arguments) = match root {
        ShapeRoot::Type(Ty::Named(name, arguments)) => (name.as_str(), arguments.as_slice()),
        ShapeRoot::Nominal(name) => (name, &[][..]),
        _ => {
            return Err(builder.reference("A structural shape needs its exact outer nominal type."));
        }
    };
    let owner = match shape.declaration() {
        Some(key) => Owner::Nominal(key),
        None => match shape.validation_rule() {
            Some(rule) => Owner::Rule {
                key: rule.declaration(),
                fingerprint: rule.fingerprint(),
                span: rule.span(),
            },
            None => Owner::Catalog(name),
        },
    };
    if recursive(owner, arguments, path, proofs, builder, caller.at)? {
        return Ok(None);
    }
    builder.charge(7)?;
    let head = if let Some(key) = shape.declaration() {
        CanonicalHead::Checked(std::ptr::from_ref(key).addr())
    } else if shape.validation_rule().is_some() {
        CanonicalHead::Unavailable
    } else {
        shape
            .catalog_name()
            .map_or(CanonicalHead::Unavailable, CanonicalHead::Catalog)
    };
    if arguments.is_empty()
        && proofs.enabled
        && proofs
            .lookup(name, head, type_depth, value_depth, builder)?
            .is_some()
    {
        return Ok(None);
    }
    // Closed static certificates never bypass current root authority,
    // exact nominal recursion, or an already retained ordinary proof.
    // Fixed7 admits two eligibility and two optional-result decisions,
    // plus the three profile field copies (unused on early return).
    builder.charge(7)?;
    if arguments.is_empty()
        && proofs.enabled
        && let Some(profile) = builder.with_shared_work(|charge| {
            closed_catalog_empty_with_work(
                caller.function.view,
                proofs.catalog_scope.as_ref(),
                shape,
                charge,
            )
        })?
    {
        let profile = EmptyProfile {
            type_levels: profile.type_depth,
            value_levels: profile.value_depth,
            nodes: profile.nodes,
        };
        if proofs
            .qualify(profile, type_depth, value_depth, builder)?
            .is_some()
        {
            return Ok(None);
        }
    }
    let pending = if arguments.is_empty() {
        proofs.begin(
            path.map_or(0, |previous| previous.level),
            type_depth,
            value_depth,
            builder,
        )?
    } else {
        None
    };
    Ok(Some((name, arguments, owner, head, pending)))
}

#[inline(never)]
#[allow(clippy::too_many_arguments)] // The admitted frame retains both independent type and Value depths.
fn shaped_structural<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    shape: SemanticShape<'_>,
    root: ShapeRoot<'_>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    let Some((name, arguments, owner, head, pending)) = prepare_structural_shape(
        caller,
        &shape,
        root,
        path,
        type_depth,
        value_depth,
        proofs,
        builder,
    )?
    else {
        return builder.empty(value_depth);
    };
    let next = Path {
        parent: path,
        level: path.map_or(1, |previous| previous.level + 1),
        mark: Mark::Nominal { owner, arguments },
    };
    let value = structural(
        caller,
        shape,
        name,
        Some(&next),
        type_depth,
        value_depth,
        proofs,
        builder,
    )?;
    proofs.finish(pending, name, head, &value, builder)?;
    Ok(value)
}

#[inline(never)]
fn structural_element_route(
    shape: &SemanticShape<'_>,
    name: &str,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<bool, Diagnostic> {
    builder.charge(3)?;
    Ok(shape.declaration().is_none()
        && shape.resource().is_none()
        && (text_equal(name, "List", builder)?
            || text_equal(name, "Option", builder)?
            || text_equal(name, "Outcome", builder)?))
}

#[inline(never)]
#[allow(clippy::too_many_arguments)] // The admitted frame retains both independent type and Value depths.
fn structural<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    shape: SemanticShape<'_>,
    name: &str,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    let parent = builder.empty(value_depth)?;
    if structural_element_route(&shape, name, builder)? {
        structural_elements(
            caller,
            shape,
            parent,
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        )
    } else {
        structural_members(
            caller,
            shape,
            parent,
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        )
    }
}

#[inline(never)]
fn publish_element_child<'build, 'a, 'm>(
    parent: &mut Built<'build, 'a, 'm>,
    child: &mut Option<Built<'build, 'a, 'm>>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<(), Diagnostic> {
    if !builder.dispose_if_empty(child)? {
        builder.item(parent, child)?;
    }
    Ok(())
}

#[inline(never)]
#[allow(clippy::too_many_arguments)] // The admitted frame retains both independent type and Value depths.
fn structural_elements<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    shape: SemanticShape<'_>,
    mut parent: Built<'build, 'a, 'm>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    for argument in shape.arguments() {
        builder.charge(2)?;
        let mut child = Some(visit(
            caller,
            argument,
            path,
            type_depth + 1,
            value_depth + 1,
            proofs,
            builder,
        )?);
        publish_element_child(&mut parent, &mut child, builder)?;
    }
    builder.charge(1)?;
    Ok(parent)
}

#[inline(never)]
fn next_structural_recipe<'ty>(
    members: &mut ShapeMembers<'ty>,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<Option<(ShapeMember<'ty>, TypeRecipe<'ty>)>, Diagnostic> {
    while let Some(member) = builder.with_shared_work(|charge| members.next_with_work(charge))? {
        builder.charge(2)?;
        if let Some(recipe) = member.recipe() {
            return Ok(Some((member, recipe)));
        }
    }
    Ok(None)
}

#[inline(never)]
fn publish_member_child<'build, 'a, 'm>(
    shape: &SemanticShape<'_>,
    member: ShapeMember<'_>,
    parent: &mut Built<'build, 'a, 'm>,
    child: &mut Option<Built<'build, 'a, 'm>>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<(), Diagnostic> {
    builder.charge(1)?;
    if builder.dispose_if_empty(child)? {
        return Ok(());
    }
    if shape.kind() == ShapeKind::Record {
        builder.field(parent, member.name(), child)?;
    } else {
        builder.item(parent, child)?;
    }
    Ok(())
}

#[inline(never)]
#[allow(clippy::too_many_arguments)] // The admitted frame retains both independent type and Value depths.
fn structural_members<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    shape: SemanticShape<'_>,
    mut parent: Built<'build, 'a, 'm>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    let mut members = shape.members();
    while let Some((member, recipe)) = next_structural_recipe(&mut members, builder)? {
        let mut child = Some(recipe_value(
            caller,
            recipe,
            path,
            type_depth + 1,
            value_depth + 1,
            proofs,
            builder,
        )?);
        publish_member_child(&shape, member, &mut parent, &mut child, builder)?;
    }
    Ok(parent)
}

#[inline(never)]
fn prepared_recipe_node<'ty, 'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    recipe: TypeRecipe<'ty>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<RecipeNode<'ty>, Diagnostic> {
    checked_query_depth(type_depth, Some(value_depth), caller.at, proofs, builder)?;
    let node = builder.with_shared_work(|charge| recipe.node_with_work(charge))?;
    builder.charge(2)?;
    Ok(node)
}

#[inline(never)]
fn recipe_value<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    recipe: TypeRecipe<'_>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    let node = prepared_recipe_node(caller, recipe, type_depth, value_depth, proofs, builder)?;
    match node {
        RecipeNode::Argument { value, .. } => visit(
            caller,
            value,
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        ),
        RecipeNode::Var(id) => variable(caller, id, path, type_depth, value_depth, proofs, builder),
        RecipeNode::Rigid { id, name } => {
            recipe_rigid(caller, id, name, value_depth, proofs, builder)
        }
        RecipeNode::Scalar(_) => builder.empty(value_depth),
        RecipeNode::Named { name, arguments } => recipe_named(
            caller,
            name,
            arguments,
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        ),
        node => recipe_materialized(caller, node, path, type_depth, value_depth, proofs, builder),
    }
}

#[inline(never)]
fn recipe_rigid<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    id: usize,
    name: &str,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    proofs.dependency(builder)?;
    let ordinal = rigid_ordinal(caller, id, name, builder)?;
    builder.charge(2)?;
    builder.copy(&caller.incoming[ordinal], value_depth)
}

#[inline(never)]
fn prepare_named_recipe<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    name: &str,
    arguments: RecipeArguments<'_>,
    type_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<Option<TemporaryTy<'build>>, Diagnostic> {
    // Preserve logical type/node admission before examining the cursor.
    materialized_depth(type_depth, proofs, builder)?;
    proofs.prepare_catalog_scope(caller.function.view, builder)?;
    if builder.with_shared_work(|charge| arguments.is_empty_with_work(charge))? {
        return Ok(None);
    }
    materialize_entered(
        RecipeNode::Named { name, arguments },
        type_depth,
        proofs,
        builder,
    )
    .map(Some)
}

#[inline(never)]
fn visit_nominal<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    name: &str,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    // This is the same visit guard sequence as the owned nominal path.
    checked_query_depth(type_depth, Some(value_depth), caller.at, proofs, builder)?;
    builder.charge(2)?;
    shaped(
        caller,
        ShapeRoot::Nominal(name),
        path,
        type_depth,
        value_depth,
        proofs,
        builder,
    )
}

#[inline(never)]
fn visit_temporary<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    temporary: TemporaryTy<'build>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    let value = visit(
        caller,
        &temporary.value,
        path,
        type_depth,
        value_depth,
        proofs,
        builder,
    )?;
    temporary.release(builder)?;
    Ok(value)
}

#[inline(never)]
#[allow(clippy::too_many_arguments)] // The admitted frame retains both independent type and Value depths.
fn recipe_named<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    name: &str,
    arguments: RecipeArguments<'_>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    match prepare_named_recipe(caller, name, arguments, type_depth, proofs, builder)? {
        None => visit_nominal(caller, name, path, type_depth, value_depth, proofs, builder),
        Some(temporary) => visit_temporary(
            caller,
            temporary,
            path,
            type_depth,
            value_depth,
            proofs,
            builder,
        ),
    }
}

#[inline(never)]
fn recipe_materialized<'build, 'a, 'm>(
    caller: &Caller<'_, 'a, 'm>,
    node: RecipeNode<'_>,
    path: Option<&Path<'_>>,
    type_depth: usize,
    value_depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Answer<'build, 'a, 'm> {
    let temporary = materialize_node(node, type_depth, proofs, builder)?;
    visit_temporary(
        caller,
        temporary,
        path,
        type_depth,
        value_depth,
        proofs,
        builder,
    )
}

#[inline(never)]
fn checked_query_depth<'build, 'a, 'm>(
    type_depth: usize,
    value_depth: Option<usize>,
    at: Span,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<(), Diagnostic> {
    proofs.type_depth(type_depth, builder)?;
    if let Some(depth) = value_depth {
        proofs.value_depth(depth, builder)?;
    }
    checked_depth(type_depth, at, builder)
}

#[inline(never)]
fn materialized_depth<'build, 'a, 'm>(
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<(), Diagnostic> {
    proofs.type_depth(depth, builder)?;
    builder.type_node(depth)
}

fn checked_depth(
    depth: usize,
    at: Span,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<(), Diagnostic> {
    builder.charge(2)?;
    if depth >= MAX_TYPE_DEPTH {
        return Err(type_diagnostics::limit(
            "task capture type levels",
            MAX_TYPE_DEPTH - 1,
            depth,
            "R058",
            at,
        ));
    }
    Ok(())
}

fn owner_equal(
    left: Owner<'_>,
    right: Owner<'_>,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<bool, Diagnostic> {
    builder.charge(3)?;
    match (left, right) {
        (Owner::Nominal(a), Owner::Nominal(b)) => Ok(
            crate::package::local::LinkedSymbols::compare_key_with_work(a, b, &mut |n| {
                builder.charge(n)
            })? == std::cmp::Ordering::Equal,
        ),
        (
            Owner::Rule {
                key: a,
                fingerprint: x,
                span: p,
            },
            Owner::Rule {
                key: b,
                fingerprint: y,
                span: q,
            },
        ) => {
            builder.charge(12)?;
            if p != q || !text_equal(x, y, builder)? {
                return Ok(false);
            }
            match (a, b) {
                (None, None) => Ok(true),
                (Some(a), Some(b)) => Ok(
                    crate::package::local::LinkedSymbols::compare_key_with_work(a, b, &mut |n| {
                        builder.charge(n)
                    })? == std::cmp::Ordering::Equal,
                ),
                _ => Ok(false),
            }
        }
        (Owner::Catalog(a), Owner::Catalog(b)) => text_equal(a, b, builder),
        _ => Ok(false),
    }
}

fn recursive<'build, 'a, 'm>(
    owner: Owner<'_>,
    arguments: &[Ty],
    path: Option<&Path<'_>>,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
    at: Span,
) -> Result<bool, Diagnostic> {
    let mut ancestor = path;
    loop {
        builder.charge(3)?;
        let Some(previous) = ancestor else {
            return Ok(false);
        };
        if let Mark::Nominal {
            owner: prior,
            arguments: terms,
        } = previous.mark
            && owner_equal(owner, prior, builder)?
            && terms_equal(arguments, terms, 0, at, builder)?
        {
            proofs.cut(previous.level, builder)?;
            return Ok(true);
        }
        ancestor = previous.parent;
    }
}

fn terms_equal(
    left: &[Ty],
    right: &[Ty],
    depth: usize,
    at: Span,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<bool, Diagnostic> {
    builder.charge(3)?;
    if left.len() != right.len() {
        return Ok(false);
    }
    for (a, b) in left.iter().zip(right) {
        builder.charge(2)?;
        if !term_equal(a, b, depth, at, builder)? {
            return Ok(false);
        }
    }
    builder.charge(1)?;
    Ok(true)
}

#[inline(never)]
fn term_equal(
    left: &Ty,
    right: &Ty,
    depth: usize,
    at: Span,
    builder: &mut Builder<'_, '_, '_>,
) -> Result<bool, Diagnostic> {
    checked_depth(depth, at, builder)?;
    builder.charge(3)?;
    if std::ptr::eq(left, right) {
        return Ok(true);
    }
    builder.charge(2)?;
    Ok(match (left, right) {
        (Ty::Int, Ty::Int)
        | (Ty::Number, Ty::Number)
        | (Ty::String, Ty::String)
        | (Ty::Bool, Ty::Bool)
        | (Ty::Unit, Ty::Unit)
        | (Ty::Never, Ty::Never) => true,
        (Ty::Var(a), Ty::Var(b)) => a == b,
        (Ty::Rigid { id: a, name: x }, Ty::Rigid { id: b, name: y }) => {
            a == b && text_equal(x, y, builder)?
        }
        (Ty::Named(a, x), Ty::Named(b, y)) => {
            text_equal(a, b, builder)? && terms_equal(x, y, depth + 1, at, builder)?
        }
        (Ty::Function(a, x, p), Ty::Function(b, y, q)) => {
            builder.charge(4)?;
            if a.len() != b.len() || p != q {
                return Ok(false);
            }
            for ((name, a), (other, b)) in a.iter().zip(b) {
                builder.charge(2)?;
                if !text_equal(name, other, builder)? || !term_equal(a, b, depth + 1, at, builder)?
                {
                    return Ok(false);
                }
            }
            term_equal(x, y, depth + 1, at, builder)?
        }
        _ => false,
    })
}

#[inline(never)]
fn inspect_function<'build, 'a, 'm>(
    caller: &Caller<'_, '_, '_>,
    ty: &Ty,
    path: Option<&Path<'_>>,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<(), Diagnostic> {
    builder.charge(1)?;
    let Ty::Function(parameters, result, _) = ty else {
        return Err(
            builder.reference("A function descriptor keeps its checked signature structure.")
        );
    };
    for (label, value) in parameters {
        builder.charge(label.len().saturating_add(3))?;
        inspect_signature_type(caller, value, path, depth + 1, true, proofs, builder)?;
    }
    builder.charge(1)?;
    inspect_signature_type(caller, result, path, depth + 1, true, proofs, builder)
}

#[inline(never)]
fn inspect_signature_type<'build, 'a, 'm>(
    caller: &Caller<'_, '_, '_>,
    ty: &Ty,
    path: Option<&Path<'_>>,
    depth: usize,
    query: bool,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<(), Diagnostic> {
    checked_query_depth(depth, None, caller.at, proofs, builder)?;
    builder.charge(2)?;
    match ty {
        Ty::Var(id) => {
            proofs.dependency(builder)?;
            let mut ancestor = path;
            loop {
                builder.charge(3)?;
                let Some(previous) = ancestor else { break };
                if matches!(previous.mark, Mark::Var(previous) if previous == *id) {
                    return Err(builder.reference(
                        "A function signature retains no caller variable occurrence cycle.",
                    ));
                }
                ancestor = previous.parent;
            }
            builder.charge(4)?;
            let binding = caller
                .function
                .view
                .checker()
                .solver
                .retained_variables()
                .get(*id)
                .and_then(Option::as_ref)
                .ok_or_else(|| {
                    builder.reference("A function signature needs its resolved caller variable.")
                })?;
            let next = Path {
                parent: path,
                level: path.map_or(1, |previous| previous.level + 1),
                mark: Mark::Var(*id),
            };
            inspect_signature_type(
                caller,
                binding,
                Some(&next),
                depth + 1,
                query,
                proofs,
                builder,
            )
        }
        Ty::Rigid { id, name } => {
            proofs.dependency(builder)?;
            rigid_ordinal(caller, *id, name, builder).map(|_| ())
        }
        Ty::Named(name, arguments) => {
            builder.charge(name.len().saturating_add(2))?;
            if query {
                builder.with_shared_work(|charge| {
                    semantic_shape_scoped_with_work(
                        caller.function.view,
                        ShapeRoot::Type(ty),
                        proofs.catalog_scope.as_ref(),
                        caller.at,
                        charge,
                    )
                })?;
            }
            // Actual term bytes are finite, but their unused physical layouts
            // remain outside this signature's structural fact query.
            for value in arguments {
                builder.charge(2)?;
                inspect_signature_type(caller, value, path, depth + 1, false, proofs, builder)?;
            }
            Ok(())
        }
        Ty::Function(parameters, result, effects) => {
            builder.charge(3)?;
            if parameters.len() > rava_core::MAX_PARAMETERS
                || *effects & !rava_core::KNOWN_EFFECT_BITS != 0
            {
                return Err(builder.reference(
                    "A function signature retains its bounded parameters and registered effects.",
                ));
            }
            for (label, value) in parameters {
                builder.charge(label.len().saturating_add(3))?;
                inspect_signature_type(caller, value, path, depth + 1, query, proofs, builder)?;
            }
            builder.charge(1)?;
            inspect_signature_type(caller, result, path, depth + 1, query, proofs, builder)
        }
        _ => Ok(()),
    }
}

impl<'build> TemporaryTy<'build> {
    fn release(self, builder: &mut Builder<'build, '_, '_>) -> Result<(), Diagnostic> {
        let Self { value, charge } = self;
        drop(value);
        builder.release_temporary(charge)
    }
}

impl<'build, T> TemporaryVector<'build, T> {
    fn new(builder: &mut Builder<'build, '_, '_>) -> Result<Self, Diagnostic> {
        builder.charge(2)?;
        Ok(Self {
            values: Vec::new(),
            buffer: builder.reserve_temporary(0)?,
            descendants: builder.reserve_temporary(0)?,
        })
    }
    fn push(
        &mut self,
        value: T,
        descendants: TemporaryCharge<'build>,
        builder: &mut Builder<'build, '_, '_>,
    ) -> Result<(), Diagnostic> {
        builder.charge(3)?;
        if self.values.len() == self.values.capacity() {
            builder.charge(4)?;
            let count = self.values.capacity().max(1).saturating_mul(2);
            let mut buffer = builder.reserve_temporary(count.saturating_mul(size_of::<T>()))?;
            let mut replacement = Vec::new();
            replacement
                .try_reserve_exact(count)
                .map_err(|_| builder.allocation())?;
            builder.reconcile_temporary(
                &mut buffer,
                replacement.capacity().saturating_mul(size_of::<T>()),
            )?;
            builder.charge(
                self.values
                    .len()
                    .saturating_mul(size_of::<T>().div_ceil(size_of::<usize>()))
                    .saturating_add(4),
            )?;
            replacement.append(&mut self.values);
            let previous = std::mem::replace(&mut self.values, replacement);
            drop(previous);
            let previous = std::mem::replace(&mut self.buffer, buffer);
            builder.release_temporary(previous)?;
        }
        builder.charge(
            size_of::<T>()
                .div_ceil(size_of::<usize>())
                .saturating_add(3),
        )?;
        builder.transfer_temporary(&mut self.descendants, descendants)?;
        self.values.push(value);
        Ok(())
    }
    fn into_parts(
        self,
        builder: &mut Builder<'build, '_, '_>,
    ) -> Result<(Vec<T>, TemporaryCharge<'build>), Diagnostic> {
        let Self {
            values,
            mut buffer,
            descendants,
        } = self;
        builder.transfer_temporary(&mut buffer, descendants)?;
        Ok((values, buffer))
    }
}

fn temporary_text<'build>(
    name: &str,
    builder: &mut Builder<'build, '_, '_>,
) -> Result<(String, TemporaryCharge<'build>), Diagnostic> {
    builder.charge(name.len().saturating_add(3))?;
    let mut charge = builder.reserve_temporary(name.len())?;
    let mut text = String::new();
    text.try_reserve_exact(name.len())
        .map_err(|_| builder.allocation())?;
    builder.reconcile_temporary(&mut charge, text.capacity())?;
    text.push_str(name);
    Ok((text, charge))
}

#[inline(never)]
fn materialize_recipe<'build, 'a, 'm>(
    recipe: TypeRecipe<'_>,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    // Admit the typed guard before a resource pattern can inspect its bytes.
    materialized_depth(depth, proofs, builder)?;
    let node = builder.with_shared_work(|charge| recipe.node_with_work(charge))?;
    materialize_entered(node, depth, proofs, builder)
}

fn materialize_node<'build, 'a, 'm>(
    node: RecipeNode<'_>,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    materialized_depth(depth, proofs, builder)?;
    materialize_entered(node, depth, proofs, builder)
}

#[inline(never)]
fn materialize_entered<'build, 'a, 'm>(
    node: RecipeNode<'_>,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    builder.charge(2)?;
    match node {
        RecipeNode::Scalar(scalar) => Ok(TemporaryTy {
            value: match scalar {
                ShapeScalar::Int => Ty::Int,
                ShapeScalar::Number => Ty::Number,
                ShapeScalar::String => Ty::String,
                ShapeScalar::Bool => Ty::Bool,
                ShapeScalar::Unit => Ty::Unit,
                ShapeScalar::Never => Ty::Never,
            },
            charge: builder.reserve_temporary(0)?,
        }),
        RecipeNode::Var(id) => {
            proofs.dependency(builder)?;
            Ok(TemporaryTy {
                value: Ty::Var(id),
                charge: builder.reserve_temporary(0)?,
            })
        }
        RecipeNode::Rigid { id, name } => {
            proofs.dependency(builder)?;
            builder.charge(name.len().saturating_add(3))?;
            let charge =
                builder.reserve_temporary(name.len().saturating_add(2 * size_of::<usize>()))?;
            Ok(TemporaryTy {
                value: Ty::Rigid {
                    id,
                    name: Arc::from(name),
                },
                charge,
            })
        }
        RecipeNode::Argument { value, .. } => copy_entered(value, depth, proofs, builder),
        RecipeNode::Named { name, arguments } => {
            materialize_named(name, arguments, depth, proofs, builder)
        }
        RecipeNode::Function {
            parameters,
            result,
            effects,
        } => materialize_function(parameters, result, effects, depth, proofs, builder),
    }
}

#[inline(never)]
fn materialize_named<'build, 'a, 'm>(
    name: &str,
    mut arguments: RecipeArguments<'_>,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    let (name, mut charge) = temporary_text(name, builder)?;
    let mut values = TemporaryVector::new(builder)?;
    while let Some(child) = builder.with_shared_work(|charge| arguments.next_with_work(charge))? {
        let child = materialize_recipe(child, depth + 1, proofs, builder)?;
        values.push(child.value, child.charge, builder)?;
    }
    let (values, children) = values.into_parts(builder)?;
    builder.transfer_temporary(&mut charge, children)?;
    Ok(TemporaryTy {
        value: Ty::Named(name, values),
        charge,
    })
}

#[inline(never)]
fn materialize_function<'build, 'a, 'm>(
    mut parameters: RecipeParameters<'_>,
    result: TypeRecipe<'_>,
    effects: u16,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    let mut values = TemporaryVector::new(builder)?;
    while let Some((label, child)) =
        builder.with_shared_work(|charge| parameters.next_with_work(charge))?
    {
        let (label, mut charge) = temporary_text(label, builder)?;
        let child = materialize_recipe(child, depth + 1, proofs, builder)?;
        builder.transfer_temporary(&mut charge, child.charge)?;
        values.push((label, child.value), charge, builder)?;
    }
    let child = materialize_recipe(result, depth + 1, proofs, builder)?;
    let mut charge = builder.reserve_temporary(size_of::<Ty>())?;
    builder.charge(
        size_of::<Ty>()
            .div_ceil(size_of::<usize>())
            .saturating_add(3),
    )?;
    builder.transfer_temporary(&mut charge, child.charge)?;
    let result = Box::new(child.value);
    let (parameters, backing) = values.into_parts(builder)?;
    builder.transfer_temporary(&mut charge, backing)?;
    Ok(TemporaryTy {
        value: Ty::Function(parameters, result, effects),
        charge,
    })
}

#[inline(never)]
fn copy_type<'build, 'a, 'm>(
    input: &Ty,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    materialized_depth(depth, proofs, builder)?;
    copy_entered(input, depth, proofs, builder)
}

#[inline(never)]
fn copy_entered<'build, 'a, 'm>(
    input: &Ty,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    builder.charge(2)?;
    match input {
        Ty::Named(name, arguments) => copy_named(name, arguments, depth, proofs, builder),
        Ty::Function(parameters, result, effects) => {
            copy_function(parameters, result, *effects, depth, proofs, builder)
        }
        _ => copy_leaf(input, proofs, builder),
    }
}

// Keep inactive aggregate branches outside each recursive copy frame.
#[inline(never)]
fn copy_named<'build, 'a, 'm>(
    name: &str,
    arguments: &[Ty],
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    let (name, mut charge) = temporary_text(name, builder)?;
    let mut values = TemporaryVector::new(builder)?;
    for child in arguments {
        builder.charge(2)?;
        let child = copy_type(child, depth + 1, proofs, builder)?;
        values.push(child.value, child.charge, builder)?;
    }
    let (values, backing) = values.into_parts(builder)?;
    builder.transfer_temporary(&mut charge, backing)?;
    Ok(TemporaryTy {
        value: Ty::Named(name, values),
        charge,
    })
}

#[inline(never)]
fn copy_function<'build, 'a, 'm>(
    parameters: &[(String, Ty)],
    result: &Ty,
    effects: u16,
    depth: usize,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    builder.charge(3)?;
    if parameters.len() > rava_core::MAX_PARAMETERS || effects & !rava_core::KNOWN_EFFECT_BITS != 0
    {
        return Err(builder.reference(
            "A copied function term retains bounded parameters and registered effects.",
        ));
    }
    let mut values = TemporaryVector::new(builder)?;
    for (label, child) in parameters {
        builder.charge(2)?;
        let (label, mut charge) = temporary_text(label, builder)?;
        let child = copy_type(child, depth + 1, proofs, builder)?;
        builder.transfer_temporary(&mut charge, child.charge)?;
        values.push((label, child.value), charge, builder)?;
    }
    let child = copy_type(result, depth + 1, proofs, builder)?;
    let mut charge = builder.reserve_temporary(size_of::<Ty>())?;
    builder.charge(
        size_of::<Ty>()
            .div_ceil(size_of::<usize>())
            .saturating_add(3),
    )?;
    builder.transfer_temporary(&mut charge, child.charge)?;
    let result = Box::new(child.value);
    let (parameters, backing) = values.into_parts(builder)?;
    builder.transfer_temporary(&mut charge, backing)?;
    Ok(TemporaryTy {
        value: Ty::Function(parameters, result, effects),
        charge,
    })
}

#[inline(never)]
fn copy_leaf<'build, 'a, 'm>(
    input: &Ty,
    proofs: &mut EmptyProofs<'_, 'build, 'a, 'm>,
    builder: &mut Builder<'build, 'a, 'm>,
) -> Result<TemporaryTy<'build>, Diagnostic> {
    let value = match input {
        Ty::Rigid { id, name } => {
            proofs.dependency(builder)?;
            builder.charge(3)?;
            Ty::Rigid {
                id: *id,
                name: Arc::clone(name),
            }
        }
        Ty::Var(id) => {
            proofs.dependency(builder)?;
            Ty::Var(*id)
        }
        Ty::Int => Ty::Int,
        Ty::Number => Ty::Number,
        Ty::String => Ty::String,
        Ty::Bool => Ty::Bool,
        Ty::Unit => Ty::Unit,
        Ty::Never => Ty::Never,
        _ => unreachable!("the non-leaf forms were handled"),
    };
    Ok(TemporaryTy {
        value,
        charge: builder.reserve_temporary(0)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    mod borrowed_nominal;
    mod catalog_scope;
    mod closed_certificates;
    mod retained_cache;
    use crate::elaboration::checked_rows;
    use rava_source::{SourceSnapshot, diagnostic::FactValue};
    use std::mem::align_of;

    const RECORDS: &str = "domain App\npublic closed type Box with any T, Unused has\n  item of T\n  and next of Option of (Box of (T, Unused))\n  and tail of Cell of (Int)\npublic type Phantom with any T, U has\n  item of T\npublic type Outer with any T, U has\n  inner of Phantom of (T, U)\ntype ParentOnly has\n  private hidden of Cell of (Int)\ntype Choice with any T is either\n  Ready\n  or More with T\nrule positive for Int =\n  it > 0\npublic def carry with any T, U(first of T, second of U) ret T =\n  return first\npublic def other with any T, U(first of T, second of U) ret U =\n  return second\npublic def mono() ret Int =\n  return 42\n";
    const TASK_MAX_WORK: usize = MAX_WORK;
    const TASK_MAX_METADATA: usize = crate::package::interface::admission::MAXIMUM;
    const GENERICS: &str = "domain App\npublic def carry with any T, U(first of T, second of U) ret T =\n  return first\npublic def mono() ret Int =\n  return 42\n";

    #[derive(Default)]
    struct Cursor {
        work: usize,
        peak: usize,
    }
    impl Cursor {
        fn session(&mut self) -> Session<'_> {
            Session {
                work: &mut self.work,
                peak: &mut self.peak,
            }
        }
    }

    fn local(
        text: &str,
        inspect: impl FnOnce(CheckedRowView<'_, 'static>, &SourceSnapshot, usize),
    ) {
        use crate::package::local::all_rows::{
            link::LinkedRow,
            originals::{ParsedOriginals, RowPlans},
            routes::RowRoutes,
            schedule::RowSchedule,
            standard::test_support as support,
        };
        let context = crate::standard::StandardContext::from_root("/absent-task-types-standard");
        let modules = support::capture(support::nodes(&[], text), vec![], &context).unwrap();
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
        let plan = &plans.plans()[0];
        let source = plan.sources()[0].source;
        let at = source.span(0..0).unwrap();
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
        inspect(summary.view(), source, baseline + summary.metadata_bytes());
    }
    fn standard(inspect: impl FnOnce(CheckedRowView<'_, 'static>, usize)) {
        use crate::package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as support,
        };
        let context = crate::standard::StandardContext::from_root("/absent-task-types-standard");
        let modules = support::modules(&["Rava.Arguments", "Rava.String"], &context);
        let parsed = ParsedStandard::new(&modules, &context, modules.metadata_bytes()).unwrap();
        let plan =
            StandardPlan::new(&parsed, modules.metadata_bytes() + parsed.metadata_bytes()).unwrap();
        let retained = modules.metadata_bytes() + parsed.metadata_bytes() + plan.metadata_bytes();
        let (module, calls) = crate::package::resolve::standard::link(&plan, retained).unwrap();
        let summary = checked_rows::check_complete_row(
            module,
            calls,
            checked_rows::RowAuthorities {
                originals: plan.sources(),
                graph: None,
                example_imports: None,
            },
            retained,
        )
        .unwrap_or_else(|errors| panic!("{errors:#?}"));
        inspect(summary.view(), retained + summary.metadata_bytes());
    }
    fn at(source: &SourceSnapshot) -> Span {
        let start = source.text().find("def ").unwrap();
        source.span(start..start + 3).unwrap()
    }
    fn function<'a, 'm>(view: CheckedRowView<'a, 'm>, authored: &str) -> TaskFunction<'a, 'm> {
        let ordinal = view
            .checker()
            .functions
            .iter()
            .position(|function| {
                function.as_ref().is_some_and(|function| {
                    function
                        .source_origin
                        .as_ref()
                        .is_some_and(|origin| origin.declaration.name == [authored])
                })
            })
            .unwrap();
        TaskFunction::new(
            view,
            ordinal,
            view.checker().functions[ordinal].as_ref().unwrap().span,
        )
        .unwrap()
    }
    fn nominal<'a, 'm>(view: CheckedRowView<'a, 'm>, authored: &str) -> &'a str {
        view.checker()
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == [authored])
            .map(|(name, _)| name.as_str())
            .unwrap()
    }
    fn rigid(function: TaskFunction<'_, '_>, ordinal: usize) -> Ty {
        let signature = &function.body().signature;
        Ty::rigid(
            signature.rigids[ordinal],
            signature.generic_names[ordinal].as_str(),
        )
    }
    fn empty_facts<'a, 'm>(function: TaskFunction<'a, 'm>) -> GenericFacts<'a, 'm> {
        (0..function.body().signature.rigids.len())
            .map(|_| Value::default())
            .collect()
    }
    fn local_value<'a, 'm>() -> Value<'a, 'm> {
        Value {
            local: true,
            ..Value::default()
        }
    }
    fn validate(error: &Diagnostic, source: &SourceSnapshot, code: &str, span: Span) {
        assert_eq!(error.code, code);
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert!(
            error
                .labels
                .iter()
                .all(|label| label.span == span && source.slice(label.span).is_ok())
        );
    }
    fn budget_fact(error: &Diagnostic, resource: &str, maximum: usize, observed: usize) {
        assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(
            &fact.value,
            FactValue::Budget { name: actual, maximum: Some(limit), observed: Some(count), .. }
                if actual == resource && *limit == maximum as u64 && *count == observed as u64
        )), "{error:#?}");
    }

    // Independent pinned B=6 node inventory plus actual owned capacities.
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
    fn value_backing(value: &Value<'_, '_>) -> usize {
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
                .map(|(name, child)| name.capacity() + value_backing(child))
                .sum::<usize>()
            + value.items.capacity() * size_of::<Value<'_, '_>>()
            + value.items.iter().map(value_backing).sum::<usize>()
            + value.closures.capacity() * size_of::<Closure<'_, '_>>()
            + value
                .closures
                .iter()
                .map(|closure| {
                    tree::<usize, Value<'_, '_>>(closure.captures.len())
                        + closure.captures.values().map(value_backing).sum::<usize>()
                        + generic_backing(&closure.generic_facts)
                })
                .sum::<usize>()
    }
    fn generic_backing(values: &GenericFacts<'_, '_>) -> usize {
        values.capacity() * size_of::<Value<'_, '_>>()
            + values.iter().map(value_backing).sum::<usize>()
    }
    fn ty_backing(ty: &Ty) -> usize {
        match ty {
            Ty::Named(name, arguments) => {
                name.capacity()
                    + arguments.capacity() * size_of::<Ty>()
                    + arguments.iter().map(ty_backing).sum::<usize>()
            }
            Ty::Function(parameters, result, _) => {
                parameters.capacity() * size_of::<(String, Ty)>()
                    + parameters
                        .iter()
                        .map(|(label, value)| label.capacity() + ty_backing(value))
                        .sum::<usize>()
                    + size_of::<Ty>()
                    + ty_backing(result)
            }
            Ty::Rigid { name, .. } => 2 * size_of::<usize>() + name.len(),
            _ => 0,
        }
    }
    fn baseline(retained: usize, facts: &GenericFacts<'_, '_>, ty: &Ty) -> usize {
        retained
            + size_of::<GenericFacts<'_, '_>>()
            + generic_backing(facts)
            + size_of::<Ty>()
            + ty_backing(ty)
            + size_of::<Cursor>()
    }
    fn ordinary<'a, 'm>(view: CheckedRowView<'a, 'm>, ty: &Ty, at: Span) -> Value<'a, 'm> {
        let mut value = Analysis {
            view,
            work: 0,
            active: BTreeSet::new(),
            cells: BTreeMap::new(),
            calls: vec![],
            origins: BTreeMap::new(),
        }
        .typed(ty, at, &mut BTreeSet::new());
        value.prune();
        value
    }
    fn function_term(levels: usize) -> Ty {
        (0..levels).fold(Ty::Unit, |result, _| {
            Ty::Function(vec![], Box::new(result), 0)
        })
    }
    fn nested_value<'a, 'm>(levels: usize) -> Value<'a, 'm> {
        (0..levels).fold(local_value(), |child, _| Value {
            items: vec![child],
            ..Value::default()
        })
    }
    fn value<'a, 'm>(
        function: TaskFunction<'a, 'm>,
        incoming: &GenericFacts<'a, 'm>,
        ty: &Ty,
        retained: usize,
        at: Span,
    ) -> AdmittedTask<Value<'a, 'm>> {
        type_value(
            function,
            incoming,
            ty,
            baseline(retained, incoming, ty),
            at,
            &mut Cursor::default().session(),
        )
        .unwrap_or_else(|error| panic!("type query {ty:?}: {error:#?}"))
    }

    #[test]
    fn shared_api_facade_preserves_checked_descriptors_and_every_producer_charge() {
        local(RECORDS, |view, source, retained| {
            let at = at(source);
            let ty = Ty::named(
                nominal(view, "Box"),
                vec![
                    Ty::Function(
                        vec![("argument-é".into(), Ty::named("Cell", vec![Ty::Int]))],
                        Box::new(Ty::Bool),
                        0,
                    ),
                    Ty::String,
                ],
            );
            let baseline = retained + workspace_bytes() + size_of::<Ty>() + ty_backing(&ty);
            let mut cursor = Cursor::default();
            let empty = cursor
                .session()
                .build_value(baseline, at, |builder| {
                    let value = builder.empty(0)?;
                    builder.complete_value(value)
                })
                .unwrap();
            let mut work = 0;
            let mut calls = 0;
            let mut queries = 0;
            let result = cursor
                .session()
                .build_value(baseline, at, |builder| {
                    let mut expected_charge = |count| {
                        work += count;
                        calls += 1;
                        Ok(())
                    };
                    let expected = semantic_shape_with_work(view, &ty, at, &mut expected_charge)?;
                    let actual = builder.with_shared_work(|charge| {
                        semantic_shape_with_work(view, &ty, at, charge)
                    })?;
                    queries += 1;
                    assert_eq!(actual.kind(), expected.kind());
                    assert!(std::ptr::eq(
                        actual.declaration().unwrap(),
                        expected.declaration().unwrap()
                    ));
                    assert!(std::ptr::eq(actual.arguments(), expected.arguments()));
                    let mut expected_members = expected.members();
                    let mut actual_members = actual.members();
                    let mut members = 0;
                    loop {
                        let expected = expected_members.next_with_work(&mut expected_charge)?;
                        let actual = builder
                            .with_shared_work(|charge| actual_members.next_with_work(charge))?;
                        queries += 1;
                        match (expected, actual) {
                            (Some(expected), Some(actual)) => {
                                assert!(std::ptr::eq(actual.name(), expected.name()));
                                assert_eq!(actual.span(), expected.span());
                                assert_eq!(actual.modifier(), expected.modifier());
                                assert_eq!(actual.access(), expected.access());
                                members += 1;
                            }
                            (None, None) => break,
                            _ => panic!("complete member cursor parity"),
                        }
                    }
                    assert_eq!(members, 3);
                    let expected = expected.recipe().node_with_work(&mut expected_charge)?;
                    let actual = builder
                        .with_shared_work(|charge| actual.recipe().node_with_work(charge))?;
                    queries += 1;
                    let (
                        RecipeNode::Named {
                            name: expected_name,
                            arguments: mut expected_arguments,
                        },
                        RecipeNode::Named {
                            name: actual_name,
                            arguments: mut actual_arguments,
                        },
                    ) = (expected, actual)
                    else {
                        panic!("checked record recipe");
                    };
                    assert!(std::ptr::eq(actual_name, expected_name));
                    let mut arguments = 0;
                    loop {
                        let expected = expected_arguments.next_with_work(&mut expected_charge)?;
                        let actual = builder
                            .with_shared_work(|charge| actual_arguments.next_with_work(charge))?;
                        queries += 1;
                        let (expected, actual) = match (expected, actual) {
                            (Some(expected), Some(actual)) => (expected, actual),
                            (None, None) => break,
                            _ => panic!("complete argument cursor parity"),
                        };
                        let expected = expected.node_with_work(&mut expected_charge)?;
                        let actual =
                            builder.with_shared_work(|charge| actual.node_with_work(charge))?;
                        queries += 1;
                        match (expected, actual) {
                            (
                                RecipeNode::Function {
                                    parameters: mut expected_parameters,
                                    result: expected_result,
                                    effects: expected_effects,
                                },
                                RecipeNode::Function {
                                    parameters: mut actual_parameters,
                                    result: actual_result,
                                    effects: actual_effects,
                                },
                            ) => {
                                assert_eq!(expected_effects, actual_effects);
                                let mut parameters = 0;
                                loop {
                                    let expected =
                                        expected_parameters.next_with_work(&mut expected_charge)?;
                                    let actual = builder.with_shared_work(|charge| {
                                        actual_parameters.next_with_work(charge)
                                    })?;
                                    queries += 1;
                                    match (expected, actual) {
                                        (
                                            Some((expected_label, expected_recipe)),
                                            Some((actual_label, actual_recipe)),
                                        ) => {
                                            assert!(std::ptr::eq(actual_label, expected_label));
                                            let expected = expected_recipe
                                                .node_with_work(&mut expected_charge)?;
                                            let actual = builder.with_shared_work(|charge| {
                                                actual_recipe.node_with_work(charge)
                                            })?;
                                            queries += 1;
                                            let (
                                                RecipeNode::Named {
                                                    name: expected_name,
                                                    ..
                                                },
                                                RecipeNode::Named {
                                                    name: actual_name, ..
                                                },
                                            ) = (expected, actual)
                                            else {
                                                panic!("checked named parameter");
                                            };
                                            assert!(std::ptr::eq(actual_name, expected_name));
                                            parameters += 1;
                                        }
                                        (None, None) => break,
                                        _ => panic!("complete parameter cursor parity"),
                                    }
                                }
                                assert_eq!(parameters, 1);
                                let expected =
                                    expected_result.node_with_work(&mut expected_charge)?;
                                let actual = builder.with_shared_work(|charge| {
                                    actual_result.node_with_work(charge)
                                })?;
                                queries += 1;
                                assert!(matches!(
                                    (expected, actual),
                                    (
                                        RecipeNode::Scalar(ShapeScalar::Bool),
                                        RecipeNode::Scalar(ShapeScalar::Bool)
                                    )
                                ));
                            }
                            (RecipeNode::Scalar(expected), RecipeNode::Scalar(actual)) => {
                                assert_eq!(actual, expected)
                            }
                            _ => panic!("checked argument node parity"),
                        }
                        arguments += 1;
                    }
                    assert_eq!(arguments, 2);
                    let value = builder.empty(0)?;
                    builder.complete_value(value)
                })
                .unwrap();
            assert!(calls > queries);
            assert_eq!(result.work(), empty.work() + work + 2 * queries);
            assert_eq!(result.metadata_bytes(), empty.metadata_bytes());
            assert_eq!(result.peak_metadata_bytes(), empty.peak_metadata_bytes());
            assert!(result.value().empty());
        });
    }

    #[test]
    fn complete_local_records_variants_and_private_content_keep_ordinary_fact_parity() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "mono");
            let incoming = empty_facts(caller);
            let at = at(source);
            let parent = Ty::named(nominal(view, "ParentOnly"), vec![]);
            for ty in [
                parent.clone(),
                Ty::named(nominal(view, "Box"), vec![parent.clone(), Ty::String]),
                Ty::named(nominal(view, "Choice"), vec![parent.clone()]),
                Ty::named("List", vec![parent.clone()]),
                Ty::named("Option", vec![parent.clone()]),
                Ty::named("Outcome", vec![parent, Ty::Int]),
                Ty::Int,
                Ty::Number,
                Ty::String,
                Ty::Bool,
                Ty::Unit,
                Ty::Never,
            ] {
                let expected = ordinary(view, &ty, at);
                let actual = value(
                    caller,
                    &incoming,
                    &ty,
                    retained + size_of::<Value<'_, '_>>() + value_backing(&expected),
                    at,
                );
                assert!(*actual.value() == expected, "{ty:?}");
                assert_eq!(
                    actual.metadata_bytes(),
                    size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(actual.value())
                );
            }
            let boxed = Ty::named(nominal(view, "Box"), vec![Ty::Int, Ty::String]);
            let actual = value(caller, &incoming, &boxed, retained, at);
            assert!(actual.value().fields["tail"].local);
            assert!(!actual.value().fields.contains_key("next"));
            assert_eq!(
                actual
                    .value()
                    .fields
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                ["tail"]
            );
            let variant = Ty::named(
                nominal(view, "Choice"),
                vec![Ty::named("Cell", vec![Ty::Int])],
            );
            let actual = value(
                caller,
                &incoming,
                &variant,
                retained + actual.metadata_bytes(),
                at,
            );
            assert_eq!(actual.value().items.len(), 1);
            assert!(actual.value().items[0].local);
        });
    }

    #[test]
    fn caller_rigids_substitute_once_and_unused_phantom_actuals_keep_raw_authority() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "carry");
            let incoming = vec![local_value(), Value::default()];
            let at = at(source);
            let input_receipt = generic_backing(&incoming);
            for unused in [
                Ty::Var(usize::MAX),
                Ty::rigid(usize::MAX, "foreign"),
                Ty::named("AbsentPhantomActual", vec![]),
            ] {
                // Outer forces a temporary Named recipe; its unused second
                // actual is copied and never expanded as a physical field.
                let ty = Ty::named(
                    nominal(view, "Outer"),
                    vec![rigid(caller, 0), unused.clone()],
                );
                let actual = value(caller, &incoming, &ty, retained, at);
                assert!(actual.value().fields["inner"].fields["item"].local);
                assert!(actual.value().fields["inner"].formals.empty());
                assert_eq!(actual.value().fields["inner"].fields.len(), 1);
                let error = type_value(
                    caller,
                    &incoming,
                    &unused,
                    baseline(retained + actual.metadata_bytes(), &incoming, &unused),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
                assert_eq!(generic_backing(&incoming), input_receipt);
            }
            let recursive = Ty::named(
                nominal(view, "Box"),
                vec![rigid(caller, 0), Ty::Var(usize::MAX)],
            );
            let actual = value(caller, &incoming, &recursive, retained, at);
            assert!(actual.value().fields["item"].local);
            assert!(actual.value().fields["tail"].local);
            assert!(!actual.value().fields.contains_key("next"));
            assert_eq!(generic_backing(&incoming), input_receipt);
        });
    }

    #[test]
    fn empty_early_record_members_still_validate_the_late_member_and_function_signature() {
        local(RECORDS, |view, source, retained| {
            for malformed in [
                Ty::Var(usize::MAX),
                Ty::Function(vec![], Box::new(Ty::Var(usize::MAX)), 0),
            ] {
                let mut checker = view.checker().clone();
                let name = nominal(view, "Box").to_owned();
                let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                    &mut checker.concepts.get_mut(&name).unwrap().members
                else {
                    unreachable!()
                };
                // The scalar item and recursive empty next have already been
                // visited when this final hidden member reaches its refusal.
                fields[2].ty = malformed;
                let view = CheckedRowView::new(&checker);
                let caller = function(view, "mono");
                let incoming = empty_facts(caller);
                let ty = Ty::named(&name, vec![Ty::Int, Ty::String]);
                let at = at(source);
                let mut cursor = Cursor::default();
                let error = type_value(
                    caller,
                    &incoming,
                    &ty,
                    baseline(retained * 2, &incoming, &ty),
                    at,
                    &mut cursor.session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
                assert!(cursor.work > 0);
                assert_eq!(checker.concepts[&name].parameters.len(), 2);
            }
        });
    }

    #[test]
    fn formal_and_actual_vectors_retain_declaration_order_and_parent_only_nominal_authority() {
        local(RECORDS, |parent, source, retained| {
            let caller = function(parent, "carry");
            let at = at(source);
            let mut cursor = Cursor::default();
            let formals = formal_facts(caller, retained, at, &mut cursor.session()).unwrap();
            assert_eq!(formals.value().len(), 2);
            for (ordinal, fact) in formals.value().iter().enumerate() {
                assert_eq!(fact.formals.encounter.len(), 1);
                let atom = fact.formals.encounter[0];
                assert!(atom.function == caller);
                assert_eq!(atom.ordinal, ordinal);
                assert_eq!(atom.rigid, caller.body().signature.rigids[ordinal]);
            }
            assert_eq!(
                formals.metadata_bytes(),
                size_of::<AdmittedTask<GenericFacts<'_, '_>>>() + generic_backing(formals.value())
            );
            let arguments = vec![
                rigid(caller, 1),
                Ty::named(nominal(parent, "ParentOnly"), vec![]),
            ];
            let before = cursor.work;
            local(GENERICS, |child, _, child_retained| {
                let callee = function(child, "carry");
                assert!(caller != callee);
                assert!(
                    !child
                        .checker()
                        .concepts
                        .values()
                        .any(|concept| concept.declaration.name == ["ParentOnly"])
                );
                let full = retained
                    + child_retained
                    + formals.metadata_bytes()
                    + size_of::<Vec<Ty>>()
                    + arguments.capacity() * size_of::<Ty>()
                    + arguments.iter().map(ty_backing).sum::<usize>();
                let actual = actual_facts(
                    caller,
                    formals.value(),
                    callee,
                    &arguments,
                    full,
                    at,
                    &mut cursor.session(),
                )
                .unwrap();
                assert_eq!(actual.value().len(), 2);
                assert!(actual.value()[0].formals.encounter[0].function == caller);
                assert_eq!(actual.value()[0].formals.encounter[0].ordinal, 1);
                assert!(actual.value()[1].fields["hidden"].local);
                assert!(cursor.work > before);
                assert_eq!(
                    actual.metadata_bytes(),
                    size_of::<AdmittedTask<GenericFacts<'_, '_>>>()
                        + generic_backing(actual.value())
                );
                let scalar_arguments = [Ty::Int, Ty::Bool];
                let scalar = actual_facts(
                    caller,
                    formals.value(),
                    callee,
                    &scalar_arguments,
                    full + actual.metadata_bytes() + size_of::<[Ty; 2]>(),
                    at,
                    &mut cursor.session(),
                )
                .unwrap();
                assert_eq!(scalar.value().len(), 2);
                assert!(scalar.value().iter().all(Value::empty));
                let mono = function(child, "mono");
                let empty = formal_facts(
                    mono,
                    full + actual.metadata_bytes() + scalar.metadata_bytes(),
                    at,
                    &mut cursor.session(),
                )
                .unwrap();
                assert!(empty.value().is_empty());
                assert_eq!(
                    empty.metadata_bytes(),
                    size_of::<AdmittedTask<GenericFacts<'_, '_>>>()
                );
                let error = actual_facts(
                    caller,
                    formals.value(),
                    callee,
                    &[],
                    full + actual.metadata_bytes()
                        + scalar.metadata_bytes()
                        + empty.metadata_bytes(),
                    at,
                    &mut cursor.session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            });
        });
    }

    #[test]
    fn rigid_fact_copies_retain_exact_closure_cells_and_parent_formal_atoms() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "carry");
            let parent = function(view, "other");
            let at = at(source);
            let atom = storage::formal(parent, 1, retained, at).unwrap();
            let cell = CellSite {
                allocation: site(at),
                calls: vec![site(at)],
                owner: caller.key().row,
                context: None,
            };
            let mut incoming = Vec::with_capacity(19);
            incoming.push(Value {
                formals: atom.value().formals.clone(),
                cells: BTreeSet::from([cell]),
                closures: vec![Closure {
                    function: parent,
                    captures: BTreeMap::from([(7, local_value())]),
                    generic_facts: vec![Value::default(), atom.value().clone()],
                }],
                ..Value::default()
            });
            incoming.push(Value::default());
            let input = &incoming[0];
            let pointers = (
                input.formals.encounter.as_ptr(),
                input.closures.as_ptr(),
                input.closures[0].generic_facts.as_ptr(),
            );
            let ty = rigid(caller, 0);
            let actual = value(caller, &incoming, &ty, retained + atom.metadata_bytes(), at);
            assert!(*actual.value() == incoming[0]);
            assert!(actual.value().closures[0].function == parent);
            assert!(actual.value().formals.encounter[0].function == parent);
            assert_eq!(actual.value().formals.encounter[0].ordinal, 1);
            assert_eq!(actual.value().closures[0].generic_facts.len(), 2);
            assert!(actual.value().closures[0].generic_facts[0].empty());
            assert!(actual.value().closures[0].captures[&7].local);
            assert!(actual.value().cells == incoming[0].cells);
            assert_eq!(
                actual.metadata_bytes(),
                size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(actual.value())
            );
            assert_eq!(
                pointers,
                (
                    incoming[0].formals.encounter.as_ptr(),
                    incoming[0].closures.as_ptr(),
                    incoming[0].closures[0].generic_facts.as_ptr()
                )
            );
            let function_ty = Ty::Function(vec![("value".into(), ty)], Box::new(Ty::Unit), 0);
            let signature = value(
                caller,
                &incoming,
                &function_ty,
                retained + atom.metadata_bytes() + actual.metadata_bytes(),
                at,
            );
            assert!(signature.value().empty());
            assert!(signature.value().closures.is_empty() && signature.value().formals.empty());
        });
    }

    #[test]
    fn every_resource_narrative_and_tree_family_keeps_complete_structural_facts() {
        standard(|view, retained| {
            let ordinal = view
                .checker()
                .functions
                .iter()
                .position(|entry| {
                    entry.as_ref().is_some_and(|entry| {
                        entry.signature.rigids.is_empty() && entry.source_origin.is_some()
                    })
                })
                .unwrap();
            let function = TaskFunction::new(
                view,
                ordinal,
                view.checker().functions[ordinal].as_ref().unwrap().span,
            )
            .unwrap();
            let at = function.body().span;
            let incoming = empty_facts(function);
            let cell = Ty::named("Cell", vec![Ty::Int]);
            let mut count = 0;
            for resource in crate::elaboration::resources::semantic_shapes() {
                let ty = Ty::named(resource.name, vec![cell.clone(); resource.generics.len()]);
                let expected = ordinary(view, &ty, at);
                let actual = value(
                    function,
                    &incoming,
                    &ty,
                    retained + size_of::<Value<'_, '_>>() + value_backing(&expected),
                    at,
                );
                assert!(*actual.value() == expected, "{}", resource.name);
                assert_eq!(
                    actual.value().local,
                    matches!(resource.name, "Cell" | "Stream")
                );
                assert!(actual.value().cells.is_empty() && actual.value().closures.is_empty());
                assert_eq!(
                    actual.metadata_bytes(),
                    size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(actual.value())
                );
                count += 1;
            }
            assert_eq!(count, rava_core::resources::SHAPES.len());
            for shape in crate::elaboration::narrative::SEMANTIC_SHAPES
                .iter()
                .chain(crate::elaboration::tree::SEMANTIC_SHAPES)
            {
                let ty = Ty::named(shape.name, vec![cell.clone(); shape.arity]);
                let expected = ordinary(view, &ty, at);
                let actual = value(
                    function,
                    &incoming,
                    &ty,
                    retained + size_of::<Value<'_, '_>>() + value_backing(&expected),
                    at,
                );
                assert!(*actual.value() == expected, "{}", shape.name);
                assert!(actual.value().fields.values().all(|child| !child.empty()));
                assert!(actual.value().items.iter().all(|child| !child.empty()));
            }
            let arguments = Ty::named(crate::standard_intrinsics::ARGUMENTS_KERNEL, vec![]);
            assert!(
                value(function, &incoming, &arguments, retained, at)
                    .value()
                    .empty()
            );
            let range = Ty::named(nominal(view, "ScalarRange"), vec![]);
            let range = value(function, &incoming, &range, retained, at);
            assert!(range.value().empty());
        });
    }

    #[test]
    fn installed_private_nominal_and_rule_keep_exact_originals_and_refuse_corruption() {
        use checked_rows::headers::{ImportedNominal, ImportedOriginal, ImportedRule};
        use rava_source::identity::{ModuleIdentity, SymbolKind};
        local(RECORDS, |view, source, retained| {
            let at = at(source);
            let mut checker = view.checker().clone();
            let name = nominal(view, "ParentOnly").to_owned();
            let concept = checker.concepts.remove(&name).unwrap();
            let Declaration::Record(declaration) = checker.declarations.remove(&name).unwrap()
            else {
                unreachable!()
            };
            checker.imported_headers.nominals.push(
                ImportedNominal::from_checked_monomorphic_for_test(
                    concept,
                    name.clone(),
                    false,
                    declaration.name_span,
                ),
            );
            let rule_name = checker.rules.keys().next().unwrap().clone();
            let rule = checker.rules.remove(&rule_name).unwrap();
            let origin =
                &checker.standard_intrinsics.symbols[&(SymbolKind::Rule, rule_name.clone())];
            checker.imported_headers.rules.push(ImportedRule {
                original: ImportedOriginal {
                    name: rule_name.clone(),
                    key: origin.key.clone(),
                    _public: origin.public,
                    name_span: rule.declaration.name_span,
                    declaration_span: rule.declaration.span,
                },
                subject: rule.subject,
                fingerprint: rule.fingerprint,
                dependencies: rule.dependencies,
                selector: rule.selector,
                policy: rule.policy,
                threshold: rule.threshold,
                function: None,
            });
            let imported = CheckedRowView::new(&checker);
            let caller = function(imported, "mono");
            let incoming = empty_facts(caller);
            let ty = Ty::named(&name, vec![]);
            let actual = value(caller, &incoming, &ty, retained * 2, at);
            assert!(actual.value().fields["hidden"].local);
            let validated = Ty::named(&format!("$Validated:{rule_name}"), vec![Ty::Int]);
            let fact = value(
                caller,
                &incoming,
                &validated,
                retained * 2 + actual.metadata_bytes(),
                at,
            );
            assert!(fact.value().empty());
            for changed in [
                {
                    let mut changed = checker.clone();
                    changed.imported_headers.nominals[0]
                        .concept
                        .declaration
                        .module = ModuleIdentity::Project {
                        domain: "App".into(),
                    };
                    changed
                },
                {
                    let mut changed = checker.clone();
                    changed.imported_headers.nominals[0]
                        .concept
                        .declaration_span = at;
                    changed
                },
                {
                    let mut changed = checker.clone();
                    changed.standard_intrinsics.source_ownership = None;
                    changed
                },
            ] {
                let caller = function(CheckedRowView::new(&changed), "mono");
                let error = type_value(
                    caller,
                    &incoming,
                    &ty,
                    baseline(
                        retained * 3 + actual.metadata_bytes() + fact.metadata_bytes(),
                        &incoming,
                        &ty,
                    ),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            }
            for change in 0..4 {
                let mut changed = checker.clone();
                match change {
                    0 => changed.imported_headers.rules[0].fingerprint = "bad".into(),
                    1 => changed.imported_headers.rules[0].original.declaration_span = at,
                    2 => {
                        changed.imported_headers.rules[0].original.key.module =
                            ModuleIdentity::Project {
                                domain: "App".into(),
                            }
                    }
                    _ => changed.standard_intrinsics.source_ownership = None,
                }
                let caller = function(CheckedRowView::new(&changed), "mono");
                let error = type_value(
                    caller,
                    &incoming,
                    &validated,
                    baseline(
                        retained * 3 + actual.metadata_bytes() + fact.metadata_bytes(),
                        &incoming,
                        &validated,
                    ),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            }
            assert_eq!(
                checker.imported_headers.nominals[0].concept.declaration,
                view.checker().concepts[&name].declaration
            );
        });
    }

    #[test]
    fn checked_same_spelling_nominals_precede_sealed_cell_stream_and_element_routes() {
        local(RECORDS, |view, source, retained| {
            let at = at(source);
            for spelling in ["Cell", "Stream", "List", "Option", "Outcome"] {
                let mut checker = view.checker().clone();
                let original_name = nominal(view, "ParentOnly");
                let mut concept = checker.concepts.remove(original_name).unwrap();
                let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                    &mut concept.members
                else {
                    unreachable!()
                };
                // Keep the hidden local carrier on a different sealed spelling
                // when the completed outer nominal shadows Cell itself.
                fields[0].ty = if spelling == "Cell" {
                    Ty::named("Stream", vec![Ty::Int, Ty::Unit])
                } else {
                    Ty::named("Cell", vec![Ty::Int])
                };
                let origin = checker
                    .standard_intrinsics
                    .declarations
                    .remove(original_name)
                    .unwrap();
                checker.concepts.insert(spelling.into(), concept);
                checker
                    .standard_intrinsics
                    .declarations
                    .insert(spelling.into(), origin);
                let caller = function(CheckedRowView::new(&checker), "mono");
                let incoming = empty_facts(caller);
                let ty = Ty::named(spelling, vec![]);
                let actual = value(caller, &incoming, &ty, retained * 2, at);
                assert!(!actual.value().local && actual.value().items.is_empty());
                assert!(actual.value().fields["hidden"].local);
            }
        });
    }

    #[test]
    fn caller_inventory_joins_complete_names_rigids_arity_and_foreign_actuals() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "carry");
            let incoming = vec![local_value(), Value::default()];
            let at = at(source);
            for ty in [
                Ty::rigid(caller.body().signature.rigids[0], "U"),
                Ty::rigid(usize::MAX, "T"),
                Ty::named(nominal(view, "Box"), vec![Ty::Int]),
            ] {
                let error = type_value(
                    caller,
                    &incoming,
                    &ty,
                    baseline(retained, &incoming, &ty),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            }
            for facts in [vec![], vec![Value::default()], vec![Value::default(); 3]] {
                let error = type_value(
                    caller,
                    &facts,
                    &Ty::Int,
                    baseline(retained, &facts, &Ty::Int),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            }
            for mutation in 0..4 {
                let mut checker = view.checker().clone();
                let signature = &mut checker
                    .functions
                    .iter_mut()
                    .flatten()
                    .find(|body| {
                        body.source_origin
                            .as_ref()
                            .is_some_and(|origin| origin.declaration.name == ["carry"])
                    })
                    .unwrap()
                    .signature;
                match mutation {
                    0 => {
                        signature.generic_names.pop();
                    }
                    1 => signature.rigids[1] = signature.rigids[0],
                    2 => signature.generic_names[1] = signature.generic_names[0].clone(),
                    _ => signature.generic_names[0].clear(),
                }
                let changed = function(CheckedRowView::new(&checker), "carry");
                let error = type_value(
                    changed,
                    &incoming,
                    &Ty::Int,
                    baseline(retained * 2, &incoming, &Ty::Int),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
                let error =
                    formal_facts(changed, retained * 2, at, &mut Cursor::default().session())
                        .err()
                        .unwrap();
                validate(&error, source, "E_METADATA", at);
                let mono = function(view, "mono");
                let error = actual_facts(
                    mono,
                    &vec![],
                    changed,
                    &[Ty::Int, Ty::Bool],
                    retained * 2,
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            }
        });
    }

    #[test]
    fn retained_variables_refuse_missing_chase_and_occurrence_cycles_at_original_bytes() {
        for ending in ["\n", "\r\n", "\r"] {
            let text = RECORDS
                .replace("domain App\n", "domain App\n# pré😸\n")
                .replace('\n', ending);
            local(&text, |view, source, retained| {
                let at = at(source);
                let caller = function(view, "mono");
                let original_variables = (
                    view.checker().solver.retained_variables().as_ptr(),
                    view.checker().solver.retained_variables().len(),
                );
                let mut resolved = view.checker().clone();
                resolved
                    .solver
                    .set_retained_variables_for_test(vec![Some(Ty::named("Cell", vec![Ty::Int]))]);
                let changed = function(CheckedRowView::new(&resolved), "mono");
                let incoming = empty_facts(changed);
                let result = value(changed, &incoming, &Ty::Var(0), retained * 2, at);
                assert!(result.value().local);
                for variables in [
                    vec![],
                    vec![None],
                    vec![Some(Ty::Var(0))],
                    vec![Some(Ty::Var(1)), Some(Ty::Var(0))],
                    vec![Some(Ty::named("Option", vec![Ty::Var(0)]))],
                    vec![Some(Ty::Function(vec![], Box::new(Ty::Var(0)), 0))],
                ] {
                    let mut checker = view.checker().clone();
                    checker.solver.set_retained_variables_for_test(variables);
                    let changed = function(CheckedRowView::new(&checker), "mono");
                    let mut cursor = Cursor::default();
                    let error = type_value(
                        changed,
                        &incoming,
                        &Ty::Var(0),
                        baseline(
                            retained * 3 + result.metadata_bytes(),
                            &incoming,
                            &Ty::Var(0),
                        ),
                        at,
                        &mut cursor.session(),
                    )
                    .err()
                    .unwrap();
                    validate(&error, source, "E_METADATA", at);
                    assert!(cursor.work > 0);
                }
                assert!(caller == function(view, "mono"));
                assert_eq!(source.slice(at).unwrap(), "def");
                assert_eq!(
                    original_variables,
                    (
                        view.checker().solver.retained_variables().as_ptr(),
                        view.checker().solver.retained_variables().len()
                    )
                );
            });
        }
    }

    #[test]
    fn changed_recursive_arguments_reach_type_or_work_limit_and_equal_siblings_remain_live() {
        let text = format!(
            "{RECORDS}public type Grow with any T has\n  next of Option of (Grow of (T))\n"
        );
        local(&text, |view, source, retained| {
            // The completed recursive declaration provides the exact source
            // owner. Vary its checked recursive argument to exercise this
            // query's growth bound independently of export's finite summary.
            let mut checker = view.checker().clone();
            let grow_name = nominal(view, "Grow").to_owned();
            let grow = checker.concepts.get_mut(&grow_name).unwrap();
            let parameter = grow.parameters[0];
            let crate::elaboration::concepts::CheckedMembers::Record(fields) = &mut grow.members
            else {
                unreachable!()
            };
            fields[0].ty = Ty::named(
                &grow_name,
                vec![Ty::named("List", vec![Ty::rigid(parameter, "T")])],
            );
            let view = CheckedRowView::new(&checker);
            let caller = function(view, "carry");
            let incoming = vec![local_value(), Value::default()];
            let at = at(source);
            let ty = Ty::named(nominal(view, "Grow"), vec![rigid(caller, 0)]);
            let mut cursor = Cursor::default();
            let error = type_value(
                caller,
                &incoming,
                &ty,
                baseline(retained, &incoming, &ty),
                at,
                &mut cursor.session(),
            )
            .err()
            .unwrap();
            validate(&error, source, "E_LIMIT", at);
            assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(
                &fact.value, FactValue::Budget { name: resource, .. }
                    if resource == "task capture type levels" || resource == "task capture analysis steps"
            )));
            let box_ty = Ty::named(nominal(view, "Box"), vec![rigid(caller, 0), Ty::Int]);
            let ty = Ty::named("Pair", vec![box_ty.clone(), box_ty]);
            let actual = value(caller, &incoming, &ty, retained, at);
            for child in actual.value().fields.values() {
                assert!(child.fields["item"].local && child.fields["tail"].local);
                assert!(!child.fields.contains_key("next"));
            }
            assert_eq!(actual.value().fields.len(), 2);
        });
    }

    #[test]
    fn borrowed_and_materialized_type_depths_preserve_127_128_and_value_offsets_128_129() {
        local(RECORDS, |view, source, retained| {
            let mono = function(view, "mono");
            let incoming = empty_facts(mono);
            let at = at(source);
            let valid = function_term(MAX_TYPE_DEPTH - 1);
            assert!(value(mono, &incoming, &valid, retained, at).value().empty());
            let deep = function_term(MAX_TYPE_DEPTH);
            let error = type_value(
                mono,
                &incoming,
                &deep,
                baseline(retained, &incoming, &deep),
                at,
                &mut Cursor::default().session(),
            )
            .err()
            .unwrap();
            validate(&error, source, "E_LIMIT", at);
            budget_fact(
                &error,
                "task capture type levels",
                MAX_TYPE_DEPTH - 1,
                MAX_TYPE_DEPTH,
            );
            for (ty, accepted) in [(&valid, true), (&deep, false)] {
                let operation = |builder: &mut Builder<'_, '_, '_>| {
                    let mut proofs = EmptyProofs::new(false, builder)?;
                    let temporary = copy_type(ty, 0, &mut proofs, builder)?;
                    assert_eq!(temporary.value, *ty);
                    assert_eq!(ty_backing(&temporary.value), ty_backing(ty));
                    temporary.release(builder)?;
                    proofs.release(builder)?;
                    let empty = builder.empty(0)?;
                    builder.complete_value(empty)
                };
                let result = Cursor::default().session().build_value(
                    baseline(retained, &incoming, ty) + workspace_bytes(),
                    at,
                    operation,
                );
                if accepted {
                    assert!(result.is_ok());
                } else {
                    let error = result.err().unwrap();
                    validate(&error, source, "E_LIMIT", at);
                    budget_fact(
                        &error,
                        "task capture type levels",
                        MAX_TYPE_DEPTH - 1,
                        MAX_TYPE_DEPTH,
                    );
                }
            }
            let generic = function(view, "carry");
            let ty = Ty::named(nominal(view, "Phantom"), vec![rigid(generic, 0), Ty::Int]);
            let valid = vec![nested_value(MAX_TYPE_DEPTH - 1), Value::default()];
            let actual = value(generic, &valid, &ty, retained, at);
            assert!(actual.value().fields.contains_key("item"));
            let invalid = vec![nested_value(MAX_TYPE_DEPTH), Value::default()];
            let error = type_value(
                generic,
                &invalid,
                &ty,
                baseline(retained + actual.metadata_bytes(), &invalid, &ty),
                at,
                &mut Cursor::default().session(),
            )
            .err()
            .unwrap();
            validate(&error, source, "E_LIMIT", at);
            budget_fact(
                &error,
                "task capture type levels",
                MAX_TYPE_DEPTH,
                MAX_TYPE_DEPTH + 1,
            );
        });
    }

    #[test]
    fn borrowed_large_function_signature_exhausts_shared_work_without_materialized_nodes() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "mono");
            let incoming = empty_facts(caller);
            let at = at(source);
            let inner = Ty::Function(
                (0..rava_core::MAX_PARAMETERS)
                    .map(|ordinal| (format!("p{ordinal}"), Ty::Int))
                    .collect(),
                Box::new(Ty::Bool),
                0,
            );
            let ty = Ty::Function(
                (0..65)
                    .map(|ordinal| (format!("outer{ordinal}"), inner.clone()))
                    .collect(),
                Box::new(Ty::Unit),
                0,
            );
            let Ty::Function(outer, _, _) = &ty else {
                unreachable!()
            };
            let observed = 2 + outer
                .iter()
                .map(|(_, child)| {
                    let Ty::Function(parameters, _, _) = child else {
                        unreachable!()
                    };
                    parameters.len() + 2
                })
                .sum::<usize>();
            assert!(observed > MAX_MATERIALIZED_TYPE_NODES);
            let full = baseline(retained, &incoming, &ty);
            let original = (incoming.as_ptr(), ty_backing(&ty));
            let mut probe_cursor = Cursor::default();
            let probe = type_value(
                caller,
                &incoming,
                &ty,
                full,
                at,
                &mut probe_cursor.session(),
            )
            .unwrap();
            assert!(probe.value().empty());
            let work = probe.work();
            assert_eq!(probe_cursor.work, work);
            assert!(work > 0 && work <= TASK_MAX_WORK);
            drop(probe);
            let mut exact = Cursor {
                work: TASK_MAX_WORK - work,
                peak: 0,
            };
            let result =
                type_value(caller, &incoming, &ty, full, at, &mut exact.session()).unwrap();
            assert!(result.value().empty());
            assert_eq!(result.work(), work);
            assert_eq!(exact.work, TASK_MAX_WORK);
            drop(result);
            let mut cursor = Cursor {
                work: TASK_MAX_WORK - work + 1,
                peak: 0,
            };
            let error = type_value(caller, &incoming, &ty, full, at, &mut cursor.session())
                .err()
                .unwrap();
            validate(&error, source, "E_LIMIT", at);
            budget_fact(
                &error,
                "task capture analysis steps",
                TASK_MAX_WORK,
                cursor.work,
            );
            assert_eq!(cursor.work, TASK_MAX_WORK + 1);
            assert_eq!(incoming.len(), 0);
            assert_eq!(original, (incoming.as_ptr(), ty_backing(&ty)));
        });
    }

    #[test]
    fn exact_and_one_short_query_receipts_preserve_inputs_and_shared_cursor() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "carry");
            let incoming = vec![local_value(), Value::default()];
            let ty = Ty::named(nominal(view, "Outer"), vec![rigid(caller, 0), Ty::String]);
            let at = at(source);
            let full = baseline(retained, &incoming, &ty);
            let original = (
                incoming.as_ptr(),
                generic_backing(&incoming),
                ty_backing(&ty),
            );
            let mut probe_cursor = Cursor::default();
            let probe = type_value(
                caller,
                &incoming,
                &ty,
                full,
                at,
                &mut probe_cursor.session(),
            )
            .unwrap();
            let extra = TASK_MAX_METADATA - probe_cursor.peak;
            let work = probe.work();
            let bytes = probe.metadata_bytes();
            drop(probe);
            for prior in [0, 17] {
                let mut exact = Cursor {
                    work: prior,
                    peak: 0,
                };
                let result = type_value(
                    caller,
                    &incoming,
                    &ty,
                    full + extra,
                    at,
                    &mut exact.session(),
                )
                .unwrap();
                assert_eq!(result.metadata_bytes(), bytes);
                assert_eq!(result.work(), work);
                assert_eq!(exact.peak, TASK_MAX_METADATA);
                drop(result);
                let mut short = Cursor {
                    work: prior,
                    peak: 0,
                };
                let error = type_value(
                    caller,
                    &incoming,
                    &ty,
                    full + extra + 1,
                    at,
                    &mut short.session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_LIMIT", at);
                budget_fact(
                    &error,
                    "task summary metadata bytes",
                    TASK_MAX_METADATA,
                    TASK_MAX_METADATA + 1,
                );
                assert!(short.work > prior);
            }
            let mut exact = Cursor {
                work: TASK_MAX_WORK - work,
                peak: 0,
            };
            let result =
                type_value(caller, &incoming, &ty, full, at, &mut exact.session()).unwrap();
            assert_eq!(exact.work, TASK_MAX_WORK);
            drop(result);
            let mut short = Cursor {
                work: TASK_MAX_WORK - work + 1,
                peak: 0,
            };
            let error = type_value(caller, &incoming, &ty, full, at, &mut short.session())
                .err()
                .unwrap();
            validate(&error, source, "E_LIMIT", at);
            budget_fact(
                &error,
                "task capture analysis steps",
                TASK_MAX_WORK,
                TASK_MAX_WORK + 1,
            );
            assert_eq!(short.work, TASK_MAX_WORK + 1);
            assert_eq!(
                original,
                (
                    incoming.as_ptr(),
                    generic_backing(&incoming),
                    ty_backing(&ty)
                )
            );
            assert!(incoming[0].local && incoming[1].empty());
        });
    }

    #[test]
    fn task_result_query_borrows_list_function_heads_and_exact_caller_generic_results() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "carry");
            let incoming = vec![local_value(), Value::default()];
            let at = at(source);
            let jobs = Ty::named(
                "List",
                vec![Ty::Function(vec![], Box::new(rigid(caller, 0)), 0)],
            );
            let result = task_result_value(
                caller,
                &incoming,
                &jobs,
                baseline(retained, &incoming, &jobs),
                at,
                &mut Cursor::default().session(),
            )
            .unwrap();
            assert!(*result.value() == incoming[0]);
            assert!(result.value().closures.is_empty() && result.value().cells.is_empty());
            let ordinary_type = value(
                caller,
                &incoming,
                &jobs,
                retained + result.metadata_bytes(),
                at,
            );
            assert!(ordinary_type.value().empty());
            let formals = formal_facts(
                caller,
                retained + result.metadata_bytes() + ordinary_type.metadata_bytes(),
                at,
                &mut Cursor::default().session(),
            )
            .unwrap();
            let symbolic = task_result_value(
                caller,
                formals.value(),
                &jobs,
                baseline(
                    retained
                        + result.metadata_bytes()
                        + ordinary_type.metadata_bytes()
                        + formals.metadata_bytes(),
                    formals.value(),
                    &jobs,
                ),
                at,
                &mut Cursor::default().session(),
            )
            .unwrap();
            let formal = symbolic.value().formals.encounter[0];
            assert!(formal.function == caller);
            assert_eq!(formal.ordinal, 0);
            assert_eq!(formal.rigid, caller.body().signature.rigids[0]);

            let mut checker = view.checker().clone();
            checker.solver.set_retained_variables_for_test(vec![
                Some(Ty::named("List", vec![Ty::Var(1)])),
                Some(Ty::Function(vec![], Box::new(Ty::Var(2)), 0)),
                Some(Ty::named(nominal(view, "ParentOnly"), vec![])),
            ]);
            let resolved = function(CheckedRowView::new(&checker), "carry");
            let result = task_result_value(
                resolved,
                &incoming,
                &Ty::Var(0),
                baseline(
                    retained * 2
                        + result.metadata_bytes()
                        + ordinary_type.metadata_bytes()
                        + formals.metadata_bytes()
                        + symbolic.metadata_bytes(),
                    &incoming,
                    &Ty::Var(0),
                ),
                at,
                &mut Cursor::default().session(),
            )
            .unwrap();
            assert!(result.value().fields["hidden"].local);
            assert_eq!(
                result.metadata_bytes(),
                size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(result.value())
            );
        });
    }

    #[test]
    fn task_result_query_refuses_wrong_or_unknown_heads_and_retained_occurrence_cycles() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "carry");
            let incoming = empty_facts(caller);
            let at = at(source);
            let callback = Ty::Function(vec![], Box::new(Ty::Int), 0);
            for ty in [
                Ty::Int,
                callback.clone(),
                Ty::named("Option", vec![callback]),
                Ty::named("List", vec![Ty::Int]),
                Ty::named("List", vec![]),
                rigid(caller, 0),
                Ty::named("List", vec![rigid(caller, 0)]),
                Ty::Var(usize::MAX),
            ] {
                let error = task_result_value(
                    caller,
                    &incoming,
                    &ty,
                    baseline(retained, &incoming, &ty),
                    at,
                    &mut Cursor::default().session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
            }
            let mut shadow = view.checker().clone();
            let name = nominal(view, "ParentOnly");
            let concept = shadow.concepts.remove(name).unwrap();
            let origin = shadow
                .standard_intrinsics
                .declarations
                .remove(name)
                .unwrap();
            shadow.concepts.insert("List".into(), concept);
            shadow
                .standard_intrinsics
                .declarations
                .insert("List".into(), origin);
            let head = Ty::named("List", vec![]);
            let error = task_result_value(
                function(CheckedRowView::new(&shadow), "carry"),
                &incoming,
                &head,
                baseline(retained * 2, &incoming, &head),
                at,
                &mut Cursor::default().session(),
            )
            .err()
            .unwrap();
            validate(&error, source, "E_METADATA", at);
            for variables in [
                vec![None],
                vec![Some(Ty::Var(0))],
                vec![Some(Ty::named("List", vec![Ty::Var(0)]))],
                vec![
                    Some(Ty::named("List", vec![Ty::Var(1)])),
                    Some(Ty::Function(vec![], Box::new(Ty::Var(0)), 0)),
                ],
            ] {
                let mut checker = view.checker().clone();
                checker.solver.set_retained_variables_for_test(variables);
                let caller = function(CheckedRowView::new(&checker), "carry");
                let mut cursor = Cursor::default();
                let error = task_result_value(
                    caller,
                    &incoming,
                    &Ty::Var(0),
                    baseline(retained * 2, &incoming, &Ty::Var(0)),
                    at,
                    &mut cursor.session(),
                )
                .err()
                .unwrap();
                validate(&error, source, "E_METADATA", at);
                assert!(cursor.work > 0);
            }
        });
    }

    #[test]
    fn task_result_query_retains_exact_and_one_step_short_shared_work() {
        local(RECORDS, |view, source, retained| {
            let caller = function(view, "mono");
            let incoming = empty_facts(caller);
            let at = at(source);
            let jobs = Ty::named(
                "List",
                vec![Ty::Function(
                    vec![],
                    Box::new(Ty::named("Stream", vec![Ty::Int, Ty::String])),
                    0,
                )],
            );
            let full = baseline(retained, &incoming, &jobs);
            let mut probe = Cursor::default();
            let result =
                task_result_value(caller, &incoming, &jobs, full, at, &mut probe.session())
                    .unwrap();
            assert!(result.value().local);
            let work = result.work();
            drop(result);
            let mut exact = Cursor {
                work: TASK_MAX_WORK - work,
                peak: 0,
            };
            let result =
                task_result_value(caller, &incoming, &jobs, full, at, &mut exact.session())
                    .unwrap();
            assert_eq!(exact.work, TASK_MAX_WORK);
            assert_eq!(result.work(), work);
            drop(result);
            let mut short = Cursor {
                work: TASK_MAX_WORK - work + 1,
                peak: 0,
            };
            let error = task_result_value(caller, &incoming, &jobs, full, at, &mut short.session())
                .err()
                .unwrap();
            validate(&error, source, "E_LIMIT", at);
            budget_fact(
                &error,
                "task capture analysis steps",
                TASK_MAX_WORK,
                TASK_MAX_WORK + 1,
            );
            assert_eq!(short.work, TASK_MAX_WORK + 1);
        });
    }

    const EMPTY_COMPONENTS: &str = "domain App\ntype A has\n  b of B\ntype B has\n  a of A\npublic def mono() ret Int =\n  return 42\n";

    #[test]
    fn completed_empty_internal_cycles_reuse_their_full_root_proof() {
        local(EMPTY_COMPONENTS, |view, source, retained| {
            let function = function(view, "mono");
            let incoming = empty_facts(function);
            let ty = Ty::named(nominal(view, "A"), vec![]);
            let result = Cursor::default()
                .session()
                .build_value(
                    baseline(retained, &incoming, &ty) + workspace_bytes(),
                    at(source),
                    |builder| {
                        let caller = caller_authority(function, &incoming, at(source), builder)?;
                        let mut proofs = EmptyProofs::new(true, builder)?;
                        let first = visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                        assert!(builder.empty_fact(&first)?);
                        assert_eq!(proofs.entries.values.len(), 1);
                        assert_eq!(proofs.entries.values[0].name, nominal(view, "A"));
                        builder.discard_value(first)?;
                        let second = visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                        assert!(builder.empty_fact(&second)?);
                        assert_eq!(proofs.hits, 1);
                        proofs.release(builder)?;
                        builder.complete_value(second)
                    },
                )
                .unwrap();
            assert!(result.value().empty());
        });
    }

    #[test]
    fn an_external_ancestor_cut_cannot_publish_an_empty_sibling_proof() {
        let text = "domain App\ntype A has\n  b of B\n  and cell of Cell of (Int)\ntype B has\n  a of A\npublic def mono() ret Int =\n  return 42\n";
        local(text, |view, source, retained| {
            let function = function(view, "mono");
            let incoming = empty_facts(function);
            let queries = [
                Ty::named(nominal(view, "A"), vec![]),
                Ty::named(nominal(view, "B"), vec![]),
            ];
            let baseline = retained
                + size_of_val(&incoming)
                + generic_backing(&incoming)
                + size_of_val(&queries)
                + queries.iter().map(ty_backing).sum::<usize>()
                + size_of::<Cursor>()
                + workspace_bytes();
            let result = Cursor::default()
                .session()
                .build_value(baseline, at(source), |builder| {
                    let caller = caller_authority(function, &incoming, at(source), builder)?;
                    let mut proofs = EmptyProofs::new(true, builder)?;
                    for ty in &queries {
                        let result = visit(&caller, ty, None, 0, 0, &mut proofs, builder)?;
                        assert!(!builder.empty_fact(&result)?);
                        assert!(proofs.entries.values.is_empty());
                        builder.discard_value(result)?;
                    }
                    assert_eq!(proofs.hits, 0);
                    proofs.release(builder)?;
                    let result = builder.empty(0)?;
                    builder.complete_value(result)
                })
                .unwrap();
            assert!(result.value().empty());
        });
    }

    #[test]
    fn cold_repeated_closed_service_shapes_keep_full_traversal_fact_parity() {
        let text = "domain App\ntype Details has\n  first of Int\n  and second of String\n  and third of Option of (String)\ntype Summary has\n  first of Details\n  and second of Details\ntype ServiceIssue is either\n  Missing with String\n  or Invalid with String\npublic def mono() ret Int =\n  return 42\n";
        let repeated = "domain App\ntype Details has\n  first of Int\n  and second of String\n  and third of Option of (String)\ntype Summary has\n  first of Details\n  and second of Details\n  and third of Details\n  and fourth of Details\n  and fifth of Details\n  and sixth of Details\ntype ServiceIssue is either\n  Missing with String\n  or Invalid with String\npublic def mono() ret Int =\n  return 42\n";
        for (text, cheaper) in [(text, false), (repeated, true)] {
            local(text, |view, source, retained| {
                let caller = function(view, "mono");
                let incoming = empty_facts(caller);
                let outcome = Ty::named(
                    "Outcome",
                    vec![
                        Ty::named(nominal(view, "Summary"), vec![]),
                        Ty::named(nominal(view, "ServiceIssue"), vec![]),
                    ],
                );
                let jobs = Ty::named("List", vec![Ty::Function(vec![], Box::new(outcome), 0)]);
                let full = baseline(retained, &incoming, &jobs);
                let ordinary = task_result_value_mode::<false>(
                    caller,
                    &incoming,
                    &jobs,
                    full,
                    at(source),
                    &mut Cursor::default().session(),
                )
                .unwrap();
                let fast = task_result_value(
                    caller,
                    &incoming,
                    &jobs,
                    full + ordinary.metadata_bytes(),
                    at(source),
                    &mut Cursor::default().session(),
                )
                .unwrap();
                assert!(*fast.value() == *ordinary.value());
                assert!(fast.value().empty());
                if cheaper {
                    assert!(
                        fast.work() < ordinary.work(),
                        "{} >= {}",
                        fast.work(),
                        ordinary.work()
                    );
                }
            });
        }
    }

    #[test]
    fn discarded_function_signatures_with_variables_and_rigids_never_publish_proofs() {
        let text = "domain App\ntype Holder has\n  callback of Int\npublic def carry with any T(first of T) ret T =\n  return first\n";
        local(text, |view, source, retained| {
            for variable_in_parameter in [false, true] {
                let original = function(view, "carry");
                let mut checker = view.checker().clone();
                checker
                    .solver
                    .set_retained_variables_for_test(vec![Some(Ty::Int)]);
                let name = nominal(view, "Holder");
                let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                    &mut checker.concepts.get_mut(name).unwrap().members
                else {
                    unreachable!()
                };
                fields[0].ty = if variable_in_parameter {
                    Ty::Function(
                        vec![("ignored".into(), Ty::Var(0))],
                        Box::new(rigid(original, 0)),
                        0,
                    )
                } else {
                    Ty::Function(
                        vec![("ignored".into(), rigid(original, 0))],
                        Box::new(Ty::Var(0)),
                        0,
                    )
                };
                let function = function(CheckedRowView::new(&checker), "carry");
                let incoming = empty_facts(function);
                let ty = Ty::named(name, vec![]);
                let result = Cursor::default()
                    .session()
                    .build_value(
                        baseline(retained * 2, &incoming, &ty) + workspace_bytes(),
                        at(source),
                        |builder| {
                            let caller =
                                caller_authority(function, &incoming, at(source), builder)?;
                            let mut proofs = EmptyProofs::new(true, builder)?;
                            for _ in 0..2 {
                                let value = visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                                assert!(builder.empty_fact(&value)?);
                                assert!(proofs.entries.values.is_empty());
                                builder.discard_value(value)?;
                            }
                            assert_eq!(proofs.hits, 0);
                            proofs.release(builder)?;
                            let value = builder.empty(0)?;
                            builder.complete_value(value)
                        },
                    )
                    .unwrap();
                assert!(result.value().empty());
            }
        });
    }

    #[test]
    fn empty_proofs_remain_query_local_and_generic_arguments_keep_their_actual_facts() {
        local(RECORDS, |view, source, retained| {
            let mut checker = view.checker().clone();
            let name = nominal(view, "ParentOnly");
            let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                &mut checker.concepts.get_mut(name).unwrap().members
            else {
                unreachable!()
            };
            fields[0].ty = Ty::Int;
            let ty = Ty::named(name, vec![]);
            let safe = function(CheckedRowView::new(&checker), "mono");
            let incoming = empty_facts(safe);
            let empty = value(safe, &incoming, &ty, retained * 2, at(source));
            assert!(empty.value().empty());
            drop(empty);
            let original = function(view, "mono");
            let local = value(original, &incoming, &ty, retained * 2, at(source));
            assert!(local.value().fields["hidden"].local);
            drop(local);
            for (actual, expected) in [(Ty::Int, false), (Ty::named("Cell", vec![Ty::Int]), true)] {
                let ty = Ty::named(nominal(view, "Phantom"), vec![actual, Ty::Int]);
                let result = value(original, &incoming, &ty, retained * 2, at(source));
                assert_eq!(!result.value().empty(), expected);
            }
        });
    }

    #[test]
    fn completed_early_empty_proofs_do_not_hide_a_malformed_late_signature() {
        let text = "domain App\ntype Safe has\n  item of Int\ntype Holder has\n  first of Safe\n  and late of Int\npublic def mono() ret Int =\n  return 42\n";
        local(text, |view, source, retained| {
            let mut checker = view.checker().clone();
            let name = nominal(view, "Holder");
            let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                &mut checker.concepts.get_mut(name).unwrap().members
            else {
                unreachable!()
            };
            fields[1].ty = Ty::Function(vec![], Box::new(Ty::Var(usize::MAX)), 0);
            let caller = function(CheckedRowView::new(&checker), "mono");
            let incoming = empty_facts(caller);
            let ty = Ty::named(name, vec![]);
            let error = type_value(
                caller,
                &incoming,
                &ty,
                baseline(retained * 2, &incoming, &ty),
                at(source),
                &mut Cursor::default().session(),
            )
            .err()
            .unwrap();
            validate(&error, source, "E_METADATA", at(source));
        });
    }

    #[test]
    fn empty_proof_type_profiles_include_signature_only_and_materialized_depth() {
        let text = "domain App\ntype Holder has\n  callback of Int\npublic def mono() ret Int =\n  return 42\n";
        local(text, |view, source, retained| {
            let mut checker = view.checker().clone();
            let name = nominal(view, "Holder");
            let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                &mut checker.concepts.get_mut(name).unwrap().members
            else {
                unreachable!()
            };
            fields[0].ty = function_term(3);
            let function = function(CheckedRowView::new(&checker), "mono");
            let incoming = empty_facts(function);
            let ty = Ty::named(name, vec![]);
            let result = Cursor::default().session().build_value(
                baseline(retained * 2, &incoming, &ty) + workspace_bytes(),
                at(source),
                |builder| {
                    let caller = caller_authority(function, &incoming, at(source), builder)?;
                    let mut proofs = EmptyProofs::new(true, builder)?;
                    let value = visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                    assert!(builder.empty_fact(&value)?);
                    builder.discard_value(value)?;
                    assert_eq!(proofs.entries.values.len(), 1);
                    let profile = proofs.entries.values[0].profile;
                    assert!(profile.type_levels >= 4);
                    assert_eq!(profile.value_levels, 1);
                    let depth = MAX_TYPE_DEPTH - profile.type_levels;
                    assert!(
                        proofs
                            .lookup(name, CanonicalHead::Unavailable, depth, 0, builder)?
                            .is_none()
                    );
                    visit(&caller, &ty, None, depth, 0, &mut proofs, builder)?;
                    panic!("ordinary signature inspection must report its original depth");
                },
            );
            let error = result.err().unwrap();
            validate(&error, source, "E_LIMIT", at(source));
            budget_fact(
                &error,
                "task capture type levels",
                MAX_TYPE_DEPTH - 1,
                MAX_TYPE_DEPTH,
            );
        });
    }

    #[test]
    fn empty_proof_profiles_miss_at_type_value_and_cumulative_node_boundaries() {
        local(EMPTY_COMPONENTS, |view, source, retained| {
            let function = function(view, "mono");
            let incoming = empty_facts(function);
            let ty = Ty::named(nominal(view, "A"), vec![]);
            let full = baseline(retained, &incoming, &ty) + workspace_bytes();
            for resource in ["type", "value", "nodes"] {
                let result = Cursor::default()
                    .session()
                    .build_value(full, at(source), |builder| {
                        let caller = caller_authority(function, &incoming, at(source), builder)?;
                        let mut proofs = EmptyProofs::new(true, builder)?;
                        let first = visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                        builder.discard_value(first)?;
                        assert_eq!(proofs.entries.values.len(), 1);
                        let profile = proofs.entries.values[0].profile;
                        assert!(
                            profile.type_levels > 0
                                && profile.value_levels > 0
                                && profile.nodes > 1
                        );
                        match resource {
                            "type" => {
                                assert!(
                                    proofs
                                        .lookup(
                                            nominal(view, "A"),
                                            CanonicalHead::Unavailable,
                                            MAX_TYPE_DEPTH - 1,
                                            0,
                                            builder,
                                        )?
                                        .is_none()
                                );
                                visit(
                                    &caller,
                                    &ty,
                                    None,
                                    MAX_TYPE_DEPTH - 1,
                                    0,
                                    &mut proofs,
                                    builder,
                                )?;
                            }
                            "value" => {
                                assert!(
                                    proofs
                                        .lookup(
                                            nominal(view, "A"),
                                            CanonicalHead::Unavailable,
                                            0,
                                            MAX_TYPE_DEPTH,
                                            builder,
                                        )?
                                        .is_none()
                                );
                                visit(&caller, &ty, None, 0, MAX_TYPE_DEPTH, &mut proofs, builder)?;
                            }
                            _ => {
                                let nodes = builder.materialized_nodes()?;
                                for _ in nodes..MAX_MATERIALIZED_TYPE_NODES - profile.nodes + 1 {
                                    builder.type_node(0)?;
                                }
                                assert!(
                                    proofs
                                        .lookup(
                                            nominal(view, "A"),
                                            CanonicalHead::Unavailable,
                                            0,
                                            0,
                                            builder,
                                        )?
                                        .is_none()
                                );
                                visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                            }
                        }
                        panic!("ordinary traversal must report its original boundary");
                    });
                let error = result.err().unwrap();
                validate(&error, source, "E_LIMIT", at(source));
                match resource {
                    "type" => budget_fact(
                        &error,
                        "task capture type levels",
                        MAX_TYPE_DEPTH - 1,
                        MAX_TYPE_DEPTH,
                    ),
                    "value" => budget_fact(
                        &error,
                        "task capture type levels",
                        MAX_TYPE_DEPTH,
                        MAX_TYPE_DEPTH + 1,
                    ),
                    _ => budget_fact(
                        &error,
                        "task capture nodes",
                        MAX_MATERIALIZED_TYPE_NODES,
                        MAX_MATERIALIZED_TYPE_NODES + 1,
                    ),
                }
            }
        });
    }

    #[test]
    fn admitted_empty_proof_publication_keeps_prior_keys_on_exact_short_metadata() {
        local(GENERICS, |view, source, retained| {
            let incoming = empty_facts(function(view, "mono"));
            let next_name = "z".repeat(8192);
            let run = |padding: &Vec<u8>, cursor: &mut Cursor| {
                cursor.session().build_value(
                    retained
                        + size_of_val(&incoming)
                        + generic_backing(&incoming)
                        + size_of_val(&next_name)
                        + next_name.capacity()
                        + size_of_val(padding)
                        + padding.capacity()
                        + size_of::<Cursor>()
                        + workspace_bytes(),
                    at(source),
                    |builder| {
                        let mut proofs = EmptyProofs::new(true, builder)?;
                        let first = proofs.begin(0, 0, 0, builder)?;
                        let value = builder.empty(0)?;
                        proofs.finish(
                            first,
                            "first",
                            CanonicalHead::Unavailable,
                            &value,
                            builder,
                        )?;
                        builder.discard_value(value)?;
                        let old = (
                            proofs.entries.values[0].name.as_ptr(),
                            proofs.entries.values[0].profile.nodes,
                        );
                        let next = proofs.begin(0, 0, 0, builder)?;
                        let value = builder.empty(0)?;
                        if let Err(error) = proofs.finish(
                            next,
                            &next_name,
                            CanonicalHead::Unavailable,
                            &value,
                            builder,
                        ) {
                            assert_eq!(proofs.entries.values.len(), 1);
                            assert_eq!(proofs.entries.values[0].name, "first");
                            assert_eq!(
                                (
                                    proofs.entries.values[0].name.as_ptr(),
                                    proofs.entries.values[0].profile.nodes
                                ),
                                old
                            );
                            return Err(error);
                        }
                        assert_eq!(proofs.entries.values.len(), 2);
                        assert_eq!(
                            (
                                proofs.entries.values[0].name.as_ptr(),
                                proofs.entries.values[0].profile.nodes
                            ),
                            old
                        );
                        proofs.release(builder)?;
                        builder.complete_value(value)
                    },
                )
            };
            let mut padding = Vec::new();
            let (extra, work) = {
                let mut cursor = Cursor::default();
                let probe = run(&padding, &mut cursor).unwrap();
                (TASK_MAX_METADATA - cursor.peak, probe.work())
            };
            padding.try_reserve_exact(extra).unwrap();
            assert_eq!(padding.capacity(), extra);
            let mut exact = Cursor::default();
            let result = run(&padding, &mut exact).unwrap();
            assert_eq!(exact.peak, TASK_MAX_METADATA);
            assert_eq!(result.work(), work);
            drop(result);
            drop(padding);
            let mut padding = Vec::new();
            padding.try_reserve_exact(extra + 1).unwrap();
            assert_eq!(padding.capacity(), extra + 1);
            let error = run(&padding, &mut Cursor::default()).err().unwrap();
            validate(&error, source, "E_LIMIT", at(source));
            budget_fact(
                &error,
                "task summary metadata bytes",
                TASK_MAX_METADATA,
                TASK_MAX_METADATA + 1,
            );
        });
    }
}
