//! Exact original-key queries charge inspected prefixes before returning borrowed views.
use super::*;
use std::cmp::Ordering;

type DeclarationWorkspace<'a> = (
    [&'a SourceOwnershipTable; 2],
    [&'a SymbolKey; 2],
    &'a [(usize, usize)],
    [usize; 5],
    [&'a SourceOwnership; 2],
    [&'a SourceDeclaration; 2],
    &'a mut (),
);
type ModuleWorkspace<'a> = (
    [&'a SourceOwnershipTable; 2],
    [&'a ModuleIdentity; 2],
    &'a [SourceOwnership],
    [usize; 3],
    [&'a SourceOwnership; 2],
    [&'a mut (); 2],
);

impl SourceOwnershipTable {
    /// Borrows one entry in this table's exact canonical-key order.
    /// The ordinal belongs to this immutable table; callers join its returned key.
    pub fn declaration_at_with_work<E>(
        &self,
        ordinal: usize,
        charge: &mut impl FnMut(usize) -> Result<(), E>,
    ) -> Result<Option<CheckedSourceDeclaration<'_>>, E> {
        charge(3)?;
        let Some(&(source, declaration)) = self.declarations.get(ordinal) else {
            return Ok(None);
        };
        charge(12)?;
        let owner = &self.sources[source];
        let declaration = &owner.declarations[declaration];
        charge(5)?;
        Ok(Some(CheckedSourceDeclaration {
            owner,
            declaration,
            snapshot: &owner.snapshot,
            span: declaration.declaration_span,
        }))
    }

    /// Queries the retained declaration index without encoding or allocating a key.
    pub fn declaration_with_work<'a, E>(
        &'a self,
        key: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), E>,
    ) -> Result<Option<CheckedSourceDeclaration<'a>>, E> {
        charge(3)?;
        let (mut start, mut end) = (0, self.declarations.len());
        loop {
            charge(1)?;
            if start >= end {
                return Ok(None);
            }
            // Loop arithmetic, index tuple and the borrowed owner/declaration headers.
            charge(12)?;
            let middle = start + (end - start) / 2;
            let (source, declaration) = self.declarations[middle];
            let owner = &self.sources[source];
            let declaration = &owner.declarations[declaration];
            match index_work::key(&declaration.key, key, charge)? {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => {
                    charge(5)?;
                    return Ok(Some(CheckedSourceDeclaration {
                        owner,
                        declaration,
                        snapshot: &owner.snapshot,
                        span: declaration.declaration_span,
                    }));
                }
            }
        }
    }

    /// Simultaneous logical query, comparison, callback and returned-view frames.
    /// Callback captures and the retained table belong to the caller's baseline.
    pub fn query_work_metadata_bytes<E>() -> usize {
        size_of::<DeclarationWorkspace<'_>>().max(size_of::<ModuleWorkspace<'_>>())
            + index_work::query_workspace::<E>()
            + size_of::<Option<CheckedSourceDeclaration<'_>>>()
            + size_of::<Option<CheckedSourceModule<'_>>>()
            + size_of::<Result<Option<CheckedSourceDeclaration<'_>>, E>>()
            + size_of::<Result<Option<CheckedSourceModule<'_>>, E>>()
            + size_of::<Result<Option<&SourceOwnership>, E>>()
    }
}

pub(super) fn module_source_with_work<'a, E>(
    table: &'a SourceOwnershipTable,
    owner: &ModuleIdentity,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Option<&'a SourceOwnership>, E> {
    charge(3)?;
    let mut index = 0;
    loop {
        charge(1)?;
        if index >= table.sources.len() {
            return Ok(None);
        }
        charge(4)?;
        let source = &table.sources[index];
        if index_work::owner(&source.module, owner, charge)? == Ordering::Equal {
            charge(1)?;
            return Ok(Some(source));
        }
        index += 1;
    }
}
