//! A derived spelling index returns the original immutable catalog descriptor.
use super::{Diagnostic, FixedShape, ShapeKind, basic, binary_name, narrative, resources, tree};
use std::{cmp::Ordering, mem::size_of};

const NAT_NAME: &str = "Nat";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    Basic,
    Nat,
    Tree,
    Resource,
    Narrative,
}

#[derive(Clone, Copy)]
struct Entry {
    name: &'static str,
    provider: Provider,
    ordinal: usize,
}

#[derive(Clone, Copy)]
struct Bucket {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct Catalogs {
    basic: &'static [FixedShape],
    tree: &'static [FixedShape],
    resources: &'static [rava_core::resources::Shape],
    narrative: &'static [FixedShape],
}

const CATALOGS: Catalogs = Catalogs {
    basic: basic::SHAPES,
    tree: tree::SEMANTIC_SHAPES,
    resources: rava_core::resources::SHAPES,
    narrative: narrative::SEMANTIC_SHAPES,
};

const ENTRY_CAPACITY: usize = CATALOGS.basic.len()
    + 1
    + CATALOGS.tree.len()
    + CATALOGS.resources.len()
    + CATALOGS.narrative.len();

const fn max_name_bytes(catalogs: Catalogs) -> usize {
    let mut maximum = NAT_NAME.len();
    let inventories = [catalogs.basic, catalogs.tree, catalogs.narrative];
    let mut provider = 0;
    while provider < inventories.len() {
        let inventory = inventories[provider];
        let mut ordinal = 0;
        while ordinal < inventory.len() {
            if inventory[ordinal].name.len() > maximum {
                maximum = inventory[ordinal].name.len();
            }
            ordinal += 1;
        }
        provider += 1;
    }
    let mut ordinal = 0;
    while ordinal < catalogs.resources.len() {
        if catalogs.resources[ordinal].name.len() > maximum {
            maximum = catalogs.resources[ordinal].name.len();
        }
        ordinal += 1;
    }
    maximum
}

const LENGTH_COUNT: usize = max_name_bytes(CATALOGS) + 1;

struct Index<const ENTRIES: usize, const LENGTHS: usize> {
    entries: [Entry; ENTRIES],
    count: usize,
    buckets: [Bucket; LENGTHS],
}

const fn name_order(left: &str, right: &str) -> Ordering {
    if left.len() < right.len() {
        return Ordering::Less;
    }
    if left.len() > right.len() {
        return Ordering::Greater;
    }
    let left = left.as_bytes();
    let right = right.as_bytes();
    let mut index = 0;
    while index < left.len() {
        if left[index] < right[index] {
            return Ordering::Less;
        }
        if left[index] > right[index] {
            return Ordering::Greater;
        }
        index += 1;
    }
    Ordering::Equal
}

const fn first_tree_declaration(shapes: &[FixedShape], ordinal: usize) -> bool {
    let mut previous = 0;
    while previous < ordinal {
        if let Ordering::Equal = name_order(shapes[previous].name, shapes[ordinal].name) {
            return false;
        }
        previous += 1;
    }
    true
}

impl<const ENTRIES: usize, const LENGTHS: usize> Index<ENTRIES, LENGTHS> {
    const fn insert(&mut self, entry: Entry) {
        assert!(
            entry.name.len() < LENGTHS,
            "Every catalog name has a length bucket."
        );
        let mut position = 0;
        while position < self.count {
            match name_order(self.entries[position].name, entry.name) {
                Ordering::Less => position += 1,
                // Providers are inserted in ordinary priority order. An exact
                // spelling keeps its first provider and original ordinal.
                Ordering::Equal => return,
                Ordering::Greater => break,
            }
        }
        assert!(
            self.count < ENTRIES,
            "The derived catalog index has bounded capacity."
        );
        let mut end = self.count;
        while end > position {
            self.entries[end] = self.entries[end - 1];
            end -= 1;
        }
        self.entries[position] = entry;
        self.count += 1;
    }

    const fn derive(catalogs: Catalogs) -> Self {
        let mut index = Self {
            entries: [Entry {
                name: NAT_NAME,
                provider: Provider::Nat,
                ordinal: 0,
            }; ENTRIES],
            count: 0,
            buckets: [Bucket { start: 0, end: 0 }; LENGTHS],
        };
        let mut ordinal = 0;
        while ordinal < catalogs.basic.len() {
            index.insert(Entry {
                name: catalogs.basic[ordinal].name,
                provider: Provider::Basic,
                ordinal,
            });
            ordinal += 1;
        }
        index.insert(Entry {
            name: NAT_NAME,
            provider: Provider::Nat,
            ordinal: 0,
        });
        ordinal = 0;
        while ordinal < catalogs.tree.len() {
            // The prior selector inspects the first same-spelling tree row
            // before testing its kind. A later variant cannot bypass a record.
            if first_tree_declaration(catalogs.tree, ordinal)
                && matches!(catalogs.tree[ordinal].kind, ShapeKind::Variant)
            {
                index.insert(Entry {
                    name: catalogs.tree[ordinal].name,
                    provider: Provider::Tree,
                    ordinal,
                });
            }
            ordinal += 1;
        }
        ordinal = 0;
        while ordinal < catalogs.resources.len() {
            index.insert(Entry {
                name: catalogs.resources[ordinal].name,
                provider: Provider::Resource,
                ordinal,
            });
            ordinal += 1;
        }
        ordinal = 0;
        while ordinal < catalogs.narrative.len() {
            index.insert(Entry {
                name: catalogs.narrative[ordinal].name,
                provider: Provider::Narrative,
                ordinal,
            });
            ordinal += 1;
        }
        ordinal = 0;
        while ordinal < catalogs.tree.len() {
            index.insert(Entry {
                name: catalogs.tree[ordinal].name,
                provider: Provider::Tree,
                ordinal,
            });
            ordinal += 1;
        }
        let mut length = 0;
        let mut end = 0;
        while length < LENGTHS {
            let start = end;
            while end < index.count && index.entries[end].name.len() == length {
                end += 1;
            }
            index.buckets[length] = Bucket { start, end };
            length += 1;
        }
        assert!(
            end == index.count,
            "All catalog winners belong to a length bucket."
        );
        index
    }

    fn find(
        &self,
        name: &str,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&Entry>, Diagnostic> {
        // Admit the input length, static bounds and borrowed bucket before use.
        charge(5)?;
        let Some(bucket) = self.buckets.get(name.len()) else {
            return Ok(None);
        };
        let ordinal = binary_name(
            bucket.end - bucket.start,
            name,
            |ordinal| self.entries[bucket.start + ordinal].name,
            charge,
        )?;
        // The optional result retains only a borrow of an already indexed row.
        charge(3)?;
        Ok(ordinal.map(|ordinal| &self.entries[bucket.start + ordinal]))
    }
    fn find_position(
        &self,
        name: &str,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<usize>, Diagnostic> {
        // Admit the input length, static bounds and borrowed bucket before use.
        charge(5)?;
        let Some(bucket) = self.buckets.get(name.len()) else {
            return Ok(None);
        };
        let ordinal = binary_name(
            bucket.end - bucket.start,
            name,
            |ordinal| self.entries[bucket.start + ordinal].name,
            charge,
        )?;
        // Publish the exact existing winner position, never a source descriptor copy.
        charge(3)?;
        Ok(ordinal.map(|ordinal| bucket.start + ordinal))
    }
}

// Source descriptors are not copied into the index. Resolve the original
// provider at its retained declaration ordinal after the charged name search.
#[derive(Clone, Copy)]
pub(in crate::elaboration::types::shape) enum Selection {
    Fixed(&'static FixedShape),
    Nat,
    Resource(&'static rava_core::resources::Shape),
}

fn basic_shapes() -> &'static [FixedShape] {
    basic::SHAPES
}
fn tree_shapes() -> &'static [FixedShape] {
    tree::SEMANTIC_SHAPES
}
fn narrative_shapes() -> &'static [FixedShape] {
    narrative::SEMANTIC_SHAPES
}

static INDEX: Index<ENTRY_CAPACITY, LENGTH_COUNT> = Index::derive(CATALOGS);

/// The immutable derived priority-winner index, never a copied spelling table.
#[derive(Clone, Copy)]
pub(super) struct Identity(&'static Index<ENTRY_CAPACITY, LENGTH_COUNT>);
impl Identity {
    pub(super) fn new(
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        charge(2)?;
        Ok(Self(&INDEX))
    }
    pub(super) fn current(
        self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        charge(2)?;
        Ok(std::ptr::eq(self.0, &INDEX))
    }
    pub(super) fn excludes(
        self,
        name: &str,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        let entry = self.0.find(name, charge)?;
        charge(2)?;
        Ok(entry.is_none())
    }
    pub(super) fn lookup(
        self,
        name: &str,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<Selection>, Diagnostic> {
        lookup_index(self.0, name, charge)
    }
}

pub(super) fn lookup(
    name: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<Selection>, Diagnostic> {
    lookup_index(&INDEX, name, charge)
}

fn lookup_index(
    index: &Index<ENTRY_CAPACITY, LENGTH_COUNT>,
    name: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<Selection>, Diagnostic> {
    let entry = index.find(name, charge)?;
    charge(4)?;
    Ok(entry.map(|entry| match entry.provider {
        Provider::Basic => Selection::Fixed(&basic_shapes()[entry.ordinal]),
        Provider::Nat => Selection::Nat,
        Provider::Tree => Selection::Fixed(&tree_shapes()[entry.ordinal]),
        Provider::Resource => Selection::Resource(&resources::semantic_shapes()[entry.ordinal]),
        Provider::Narrative => Selection::Fixed(&narrative_shapes()[entry.ordinal]),
    }))
}

pub(super) fn workspace_bytes() -> usize {
    empty::workspace_bytes()
        + size_of::<(
            Identity,
            Result<Identity, Diagnostic>,
            Result<bool, Diagnostic>,
            &Index<ENTRY_CAPACITY, LENGTH_COUNT>,
            &Bucket,
            Option<&Bucket>,
            &Entry,
            Option<&Entry>,
            Provider,
            Option<Selection>,
            [&'static FixedShape; 2],
            &'static rava_core::resources::Shape,
            [usize; 6],
            (&Index<ENTRY_CAPACITY, LENGTH_COUNT>, &Bucket),
            Result<Option<&Entry>, Diagnostic>,
            Result<Option<Selection>, Diagnostic>,
        )>()
}

#[cfg(test)]
mod tests;

mod empty;
pub(in crate::elaboration) use empty::Profile as ClosedEmptyProfile;
pub(super) use empty::profile_for as closed_empty_profile;

#[cfg(test)]
pub(in crate::elaboration) use empty::published as published_closed_empty;
