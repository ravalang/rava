//! Closed Empty certificates derived only from the original priority winners.
//!
//! Each root gets an independent traversal. The arena interns ground terms, not
//! traversal results: a child visited under an ancestor cut is never a proof for
//! that child as a new root. All bounds below restrict optimization eligibility.
use super::{
    CATALOGS, Catalogs, Diagnostic, ENTRY_CAPACITY, Entry, INDEX, Index, LENGTH_COUNT, Provider,
    Selection, basic_shapes, narrative_shapes, resources, size_of, tree_shapes,
};
use crate::elaboration::types::shape::{FixedShape, RecipeDefinition, ShapeKind, ShapeScalar};

mod syntax;

const DEPTH_LIMIT: usize = 128;
const NODE_LIMIT: usize = 16_384;
const TERM_LIMIT: usize = 1_024;
const HASH_SLOTS: usize = 2_048;
const WORK_LIMIT: usize = 200_000;
const ABSENT: usize = usize::MAX;

const fn maximum_arity(catalogs: Catalogs) -> usize {
    let mut maximum = 0;
    let inventories = [catalogs.basic, catalogs.tree, catalogs.narrative];
    let mut provider = 0;
    while provider < inventories.len() {
        let mut ordinal = 0;
        while ordinal < inventories[provider].len() {
            if inventories[provider][ordinal].arity > maximum {
                maximum = inventories[provider][ordinal].arity;
            }
            ordinal += 1;
        }
        provider += 1;
    }
    let mut ordinal = 0;
    while ordinal < catalogs.resources.len() {
        if catalogs.resources[ordinal].generics.len() > maximum {
            maximum = catalogs.resources[ordinal].generics.len();
        }
        ordinal += 1;
    }
    maximum
}

const ARITY_LIMIT: usize = maximum_arity(CATALOGS);
const SYNTAX_CAPACITIES: (usize, usize) = syntax::capacities(CATALOGS.resources);
type OriginalSyntax =
    syntax::Plan<{ CATALOGS.resources.len() }, { SYNTAX_CAPACITIES.0 }, { SYNTAX_CAPACITIES.1 }>;
static SYNTAX: OriginalSyntax = syntax::Plan::derive(CATALOGS.resources);

/// Relative bounds for a complete independently rooted ordinary traversal.
/// Nodes include every Value and every nonroot ground Ty tree, with repeated
/// child occurrences counted separately. The already admitted root Ty is absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::elaboration) struct Profile {
    pub(in crate::elaboration) type_depth: usize,
    pub(in crate::elaboration) value_depth: usize,
    pub(in crate::elaboration) nodes: usize,
}
impl Profile {
    const EMPTY: Self = Self {
        type_depth: 0,
        value_depth: 0,
        nodes: 0,
    };
}

#[derive(Clone, Copy)]
enum Head {
    Scalar(ShapeScalar),
    // The exact selected original provider/ordinal, not a normalized spelling.
    Named(usize),
}
impl Head {
    const fn key(self) -> usize {
        match self {
            Self::Scalar(scalar) => match scalar {
                ShapeScalar::Int => 0,
                ShapeScalar::Number => 1,
                ShapeScalar::String => 2,
                ShapeScalar::Bool => 3,
                ShapeScalar::Unit => 4,
                ShapeScalar::Never => 5,
            },
            Self::Named(winner) => winner + 6,
        }
    }
}

#[derive(Clone, Copy)]
struct Term {
    head: Head,
    arguments: [usize; ARITY_LIMIT],
    arity: usize,
    size: usize,
    height: usize,
}
impl Term {
    const EMPTY: Self = Self {
        head: Head::Scalar(ShapeScalar::Unit),
        arguments: [ABSENT; ARITY_LIMIT],
        arity: 0,
        size: 1,
        height: 0,
    };
}

#[derive(Clone, Copy)]
enum Descriptor {
    Nat,
    Fixed(&'static FixedShape),
    Resource(&'static rava_core::resources::Shape),
}

const fn descriptor(catalogs: Catalogs, entry: Entry) -> Option<Descriptor> {
    match entry.provider {
        Provider::Nat => Some(Descriptor::Nat),
        Provider::Basic if entry.ordinal < catalogs.basic.len() => {
            Some(Descriptor::Fixed(&catalogs.basic[entry.ordinal]))
        }
        Provider::Tree if entry.ordinal < catalogs.tree.len() => {
            Some(Descriptor::Fixed(&catalogs.tree[entry.ordinal]))
        }
        Provider::Narrative if entry.ordinal < catalogs.narrative.len() => {
            Some(Descriptor::Fixed(&catalogs.narrative[entry.ordinal]))
        }
        Provider::Resource if entry.ordinal < catalogs.resources.len() => {
            Some(Descriptor::Resource(&catalogs.resources[entry.ordinal]))
        }
        _ => None,
    }
}

const fn equal_range(text: &str, start: usize, end: usize, expected: &str) -> bool {
    if end - start != expected.len() {
        return false;
    }
    let mut index = 0;
    while index < expected.len() {
        if text.as_bytes()[start + index] != expected.as_bytes()[index] {
            return false;
        }
        index += 1;
    }
    true
}

const fn equal(left: &str, right: &str) -> bool {
    equal_range(left, 0, left.len(), right)
}

/// Every bundled carrier's public name and private kernel binding.
const fn forbidden_name(text: &str, start: usize, end: usize) -> bool {
    let carriers = rava_core::standard::CARRIERS;
    let mut index = 0;
    while index < carriers.len() {
        if equal_range(text, start, end, carriers[index].public) {
            return true;
        }
        index += 1;
    }
    let bindings = crate::standard_intrinsics::KERNEL_BINDINGS;
    let mut index = 0;
    while index < bindings.len() {
        if equal_range(text, start, end, bindings[index].1) {
            return true;
        }
        index += 1;
    }
    end - start >= "$Validated:".len()
        && equal_range(text, start, start + "$Validated:".len(), "$Validated:")
}

const fn descriptor_shape(value: Descriptor) -> Option<(usize, ShapeKind)> {
    match value {
        Descriptor::Nat => Some((0, ShapeKind::Scalar)),
        Descriptor::Fixed(fixed) => match fixed.kind {
            ShapeKind::Function => None,
            kind => Some((fixed.arity, kind)),
        },
        Descriptor::Resource(resource) => {
            // Local carriers must not become Empty, including as raw arguments
            // beneath a currently opaque wrapper or a recursion-cut term.
            if equal(resource.name, "Cell") || equal(resource.name, "Stream") {
                return None;
            }
            let kind = if equal(resource.kind, "record") {
                ShapeKind::Record
            } else if equal(resource.kind, "variant") {
                ShapeKind::Variant
            } else if equal(resource.kind, "opaque") {
                ShapeKind::Opaque
            } else {
                return None;
            };
            Some((resource.generics.len(), kind))
        }
    }
}

struct Derivation<
    'a,
    const E: usize,
    const L: usize,
    const R: usize,
    const F: usize,
    const N: usize,
> {
    catalogs: Catalogs,
    index: &'a Index<E, L>,
    syntax: &'a syntax::Plan<R, F, N>,
    terms: [Term; TERM_LIMIT],
    slots: [usize; HASH_SLOTS],
    term_count: usize,
    work: usize,
    profile: Profile,
}

impl<const E: usize, const L: usize, const R: usize, const F: usize, const N: usize>
    Derivation<'_, E, L, R, F, N>
{
    const fn step(&mut self, count: usize) -> bool {
        if count > WORK_LIMIT - self.work {
            return false;
        }
        self.work += count;
        true
    }

    const fn find(&mut self, text: &str, start: usize, end: usize) -> Option<usize> {
        let length = end - start;
        if !self.step(length + 1) || length >= L || forbidden_name(text, start, end) {
            return None;
        }
        let mut low = self.index.buckets[length].start;
        let mut high = self.index.buckets[length].end;
        while low < high {
            if !self.step(length + 1) {
                return None;
            }
            let middle = low + (high - low) / 2;
            let name = self.index.entries[middle].name.as_bytes();
            let mut byte = 0;
            while byte < length && text.as_bytes()[start + byte] == name[byte] {
                byte += 1;
            }
            if byte == length {
                return Some(middle);
            }
            if text.as_bytes()[start + byte] < name[byte] {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        None
    }

    const fn intern(
        &mut self,
        head: Head,
        arguments: [usize; ARITY_LIMIT],
        arity: usize,
    ) -> Option<usize> {
        if !self.step(1) || arity > ARITY_LIMIT {
            return None;
        }
        if let Head::Named(winner) = head {
            let entry = self.index.entries[winner];
            let Some(value) = descriptor(self.catalogs, entry) else {
                return None;
            };
            let Some((expected, _)) = descriptor_shape(value) else {
                return None;
            };
            if expected != arity || forbidden_name(entry.name, 0, entry.name.len()) {
                return None;
            }
        } else if arity != 0 {
            return None;
        }
        let mut size = 1;
        let mut height = 0;
        let mut hash = head.key().wrapping_add(1).wrapping_mul(1_000_003);
        let mut argument = 0;
        while argument < arity {
            if !self.step(1) || arguments[argument] >= self.term_count {
                return None;
            }
            let child = self.terms[arguments[argument]];
            if child.size > NODE_LIMIT - size {
                return None;
            }
            // Repeated child IDs still contribute a complete repeated Ty tree.
            size += child.size;
            if child.height + 1 > height {
                height = child.height + 1;
            }
            hash = hash
                .wrapping_mul(1_000_003)
                .wrapping_add(arguments[argument] + 1);
            argument += 1;
        }
        if height >= DEPTH_LIMIT {
            return None;
        }
        let mut slot = hash % HASH_SLOTS;
        let mut probe = 0;
        while probe < HASH_SLOTS {
            if !self.step(1) {
                return None;
            }
            let existing = self.slots[slot];
            if existing == ABSENT {
                if self.term_count == TERM_LIMIT {
                    return None;
                }
                let result = self.term_count;
                self.terms[result] = Term {
                    head,
                    arguments,
                    arity,
                    size,
                    height,
                };
                self.term_count += 1;
                self.slots[slot] = result;
                return Some(result);
            }
            let term = self.terms[existing];
            if term.head.key() == head.key() && term.arity == arity {
                argument = 0;
                while argument < arity && term.arguments[argument] == arguments[argument] {
                    if !self.step(1) {
                        return None;
                    }
                    argument += 1;
                }
                if argument == arity {
                    return Some(existing);
                }
            }
            slot = (slot + 1) % HASH_SLOTS;
            probe += 1;
        }
        None
    }

    const fn fixed_recipe(
        &mut self,
        recipe: &RecipeDefinition,
        root: usize,
        depth: usize,
    ) -> Option<usize> {
        if !self.step(1) || depth >= DEPTH_LIMIT {
            return None;
        }
        match recipe {
            RecipeDefinition::Scalar(scalar) => {
                self.intern(Head::Scalar(*scalar), [ABSENT; ARITY_LIMIT], 0)
            }
            RecipeDefinition::Argument(ordinal) => {
                let term = self.terms[root];
                if *ordinal < term.arity {
                    Some(term.arguments[*ordinal])
                } else {
                    None
                }
            }
            RecipeDefinition::Root => Some(root),
            RecipeDefinition::Function(_, _, _) => None,
            RecipeDefinition::Named(name, values) => {
                let Some(winner) = self.find(name, 0, name.len()) else {
                    return None;
                };
                if values.len() > ARITY_LIMIT {
                    return None;
                }
                let mut arguments = [ABSENT; ARITY_LIMIT];
                let mut ordinal = 0;
                while ordinal < values.len() {
                    let Some(child) = self.fixed_recipe(&values[ordinal], root, depth + 1) else {
                        return None;
                    };
                    arguments[ordinal] = child;
                    ordinal += 1;
                }
                self.intern(Head::Named(winner), arguments, values.len())
            }
        }
    }

    const fn pattern_recipe(
        &mut self,
        text: &str,
        base: usize,
        node_id: usize,
        parameters: &[&str],
        root: usize,
        depth: usize,
    ) -> Option<usize> {
        if !self.step(1) || depth >= DEPTH_LIMIT {
            return None;
        }
        let node = self.syntax.nodes[base + node_id];
        if !self.step(node.name_end - node.start + parameters.len()) {
            return None;
        }
        let term = self.terms[root];
        if parameters.len() != term.arity {
            return None;
        }
        let mut ordinal = 0;
        while ordinal < parameters.len() {
            if !self.step(parameters[ordinal].len()) {
                return None;
            }
            if equal_range(text, node.start, node.name_end, parameters[ordinal]) {
                return if node.first_child.is_none() {
                    Some(term.arguments[ordinal])
                } else {
                    None
                };
            }
            ordinal += 1;
        }
        // Keep exactly the ordinary generic-before-scalar precedence. Never is
        // deliberately not one of the pattern parser's scalar spellings.
        let scalar = if equal_range(text, node.start, node.name_end, "Int") {
            Some(ShapeScalar::Int)
        } else if equal_range(text, node.start, node.name_end, "Number") {
            Some(ShapeScalar::Number)
        } else if equal_range(text, node.start, node.name_end, "String") {
            Some(ShapeScalar::String)
        } else if equal_range(text, node.start, node.name_end, "Bool") {
            Some(ShapeScalar::Bool)
        } else if equal_range(text, node.start, node.name_end, "Unit") {
            Some(ShapeScalar::Unit)
        } else {
            None
        };
        if let Some(scalar) = scalar {
            return if node.first_child.is_none() {
                self.intern(Head::Scalar(scalar), [ABSENT; ARITY_LIMIT], 0)
            } else {
                None
            };
        }
        let Some(winner) = self.find(text, node.start, node.name_end) else {
            return None;
        };
        let mut arguments = [ABSENT; ARITY_LIMIT];
        ordinal = 0;
        let mut next = node.first_child;
        while let Some(child) = next {
            if ordinal == ARITY_LIMIT {
                return None;
            }
            let Some(value) = self.pattern_recipe(text, base, child, parameters, root, depth + 1)
            else {
                return None;
            };
            arguments[ordinal] = value;
            ordinal += 1;
            next = self.syntax.nodes[base + child].next_sibling;
        }
        self.intern(Head::Named(winner), arguments, ordinal)
    }

    const fn visit(
        &mut self,
        id: usize,
        depth: usize,
        ancestors: &mut [usize; DEPTH_LIMIT],
    ) -> bool {
        if !self.step(1) || depth >= DEPTH_LIMIT {
            return false;
        }
        let term = self.terms[id];
        let nodes = 1 + if depth == 0 { 0 } else { term.size };
        if nodes > NODE_LIMIT - self.profile.nodes || depth + term.height >= DEPTH_LIMIT {
            return false;
        }
        self.profile.nodes += nodes;
        if depth + term.height > self.profile.type_depth {
            self.profile.type_depth = depth + term.height;
        }
        if depth > self.profile.value_depth {
            self.profile.value_depth = depth;
        }
        let Head::Named(winner) = term.head else {
            return true;
        };
        let entry = self.index.entries[winner];
        let Some(value) = descriptor(self.catalogs, entry) else {
            return false;
        };
        let Some((_, kind)) = descriptor_shape(value) else {
            return false;
        };
        if matches!(kind, ShapeKind::Scalar | ShapeKind::Opaque) {
            return true;
        }
        let mut ancestor = 0;
        while ancestor < depth {
            if !self.step(1) {
                return false;
            }
            if ancestors[ancestor] == id {
                return true;
            }
            ancestor += 1;
        }
        ancestors[depth] = id;
        match value {
            Descriptor::Nat => true,
            Descriptor::Fixed(fixed) => {
                // Task's sealed original fixed carriers inspect their actual
                // arguments, not their presentation members (notably List).
                if equal(fixed.name, "List")
                    || equal(fixed.name, "Option")
                    || equal(fixed.name, "Outcome")
                {
                    let mut argument = 0;
                    while argument < term.arity {
                        if !self.visit(term.arguments[argument], depth + 1, ancestors) {
                            return false;
                        }
                        argument += 1;
                    }
                    return true;
                }
                let mut member = 0;
                while member < fixed.members.len() {
                    if !self.step(1) {
                        return false;
                    }
                    if let Some(recipe) = &fixed.members[member].payload {
                        let Some(child) = self.fixed_recipe(recipe, id, 0) else {
                            return false;
                        };
                        if !self.visit(child, depth + 1, ancestors) {
                            return false;
                        }
                    }
                    member += 1;
                }
                true
            }
            Descriptor::Resource(resource) => {
                if entry.ordinal >= R {
                    return false;
                }
                let range = self.syntax.resources[entry.ordinal];
                if range.count != resource.fields.len() {
                    return false;
                }
                let mut member = 0;
                while member < resource.fields.len() {
                    if !self.step(1) {
                        return false;
                    }
                    let text = resource.fields[member].1;
                    if !text.is_empty() {
                        let field = self.syntax.fields[range.start + member];
                        if field.bytes != text.len() || field.nodes.count == 0 {
                            return false;
                        }
                        let Some(child) = self.pattern_recipe(
                            text,
                            field.nodes.start,
                            0,
                            resource.generics,
                            id,
                            0,
                        ) else {
                            return false;
                        };
                        if !self.visit(child, depth + 1, ancestors) {
                            return false;
                        }
                    }
                    member += 1;
                }
                true
            }
        }
    }
}

const fn derive_one<
    const E: usize,
    const L: usize,
    const R: usize,
    const F: usize,
    const N: usize,
>(
    catalogs: Catalogs,
    index: &Index<E, L>,
    syntax: &syntax::Plan<R, F, N>,
    winner: usize,
) -> Option<Profile> {
    if winner >= index.count {
        return None;
    }
    let Some(value) = descriptor(catalogs, index.entries[winner]) else {
        return None;
    };
    let Some((arity, kind)) = descriptor_shape(value) else {
        return None;
    };
    if arity != 0 || !matches!(kind, ShapeKind::Record | ShapeKind::Variant) {
        return None;
    }
    let mut derivation = Derivation {
        catalogs,
        index,
        syntax,
        terms: [Term::EMPTY; TERM_LIMIT],
        slots: [ABSENT; HASH_SLOTS],
        term_count: 0,
        work: 0,
        profile: Profile::EMPTY,
    };
    let Some(root) = derivation.intern(Head::Named(winner), [ABSENT; ARITY_LIMIT], 0) else {
        return None;
    };
    if derivation.visit(root, 0, &mut [ABSENT; DEPTH_LIMIT]) {
        Some(derivation.profile)
    } else {
        None
    }
}

const fn derive() -> [Option<Profile>; ENTRY_CAPACITY] {
    let mut profiles = [None; ENTRY_CAPACITY];
    let mut winner = 0;
    while winner < INDEX.count {
        profiles[winner] = derive_one(CATALOGS, &INDEX, &SYNTAX, winner);
        winner += 1;
    }
    profiles
}

static PROFILES: [Option<Profile>; ENTRY_CAPACITY] = derive();

/// Only original selected descriptors can borrow a published root certificate.
/// The caller separately qualifies the current same-row universal catalog scope,
/// and checks root arity/kind and nominal recursion before applying the result.
pub(in crate::elaboration::types::shape::query) fn profile_for(
    name: &str,
    selected: &Selection,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<Profile>, Diagnostic> {
    let position = INDEX.find_position(name, charge)?;
    // Optional branch, entry fetch and provider dispatch are admitted first.
    charge(4)?;
    let Some(position) = position else {
        return Ok(None);
    };
    let entry = &INDEX.entries[position];
    // Original-provider selection, slice/bounds/fetch and descriptor identity.
    charge(8)?;
    let matches = match (entry.provider, selected) {
        (Provider::Basic, Selection::Fixed(fixed)) => basic_shapes()
            .get(entry.ordinal)
            .is_some_and(|original| std::ptr::eq(original, *fixed)),
        (Provider::Tree, Selection::Fixed(fixed)) => tree_shapes()
            .get(entry.ordinal)
            .is_some_and(|original| std::ptr::eq(original, *fixed)),
        (Provider::Narrative, Selection::Fixed(fixed)) => narrative_shapes()
            .get(entry.ordinal)
            .is_some_and(|original| std::ptr::eq(original, *fixed)),
        (Provider::Resource, Selection::Resource(resource)) => resources::semantic_shapes()
            .get(entry.ordinal)
            .is_some_and(|original| std::ptr::eq(original, *resource)),
        _ => false,
    };
    // Identity branch, static profile fetch and optional/result publication,
    // including every copied machine word of the fixed-size optional profile.
    charge(4 + size_of::<Option<Profile>>().div_ceil(size_of::<usize>()))?;
    Ok(if matches { PROFILES[position] } else { None })
}

type LookupWorkspace<'a> = (
    &'a str,
    &'a Selection,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    &'static Index<ENTRY_CAPACITY, LENGTH_COUNT>,
    &'static Entry,
    Provider,
    (Provider, &'a Selection),
    &'static [FixedShape],
    [&'static FixedShape; 2],
    Option<&'static FixedShape>,
    &'static [rava_core::resources::Shape],
    [&'static rava_core::resources::Shape; 2],
    Option<&'static rava_core::resources::Shape>,
    usize,
    Option<usize>,
    bool,
    Profile,
    Option<Profile>,
    Result<Option<usize>, Diagnostic>,
    Result<Option<Profile>, Diagnostic>,
    Result<(), Diagnostic>,
);

pub(in crate::elaboration::types::shape::query) fn workspace_bytes() -> usize {
    size_of::<LookupWorkspace<'_>>()
}

#[cfg(test)]
pub(in crate::elaboration) fn published() -> Vec<(&'static str, Profile)> {
    INDEX.entries[..INDEX.count]
        .iter()
        .zip(PROFILES.iter())
        .filter_map(|(entry, profile)| profile.map(|profile| (entry.name, profile)))
        .collect()
}

#[cfg(test)]
mod tests;
