//! A callable view is sealed by one predeclared row and its fresh rigid range.
use super::*;
use crate::package::local::LinkedSymbols;

pub(in crate::elaboration::checked_rows) struct CallableIdentityRef<'identity, 'store> {
    header: &'identity AdmittedHeader<'store>,
    family: &'identity StoredFamilyId,
    #[cfg(test)]
    name: &'identity str,
    parameters: &'identity [Ty],
    rigids: &'identity [ReceivingRigid],
    ordinal: usize,
}

type Workspace<'a> = (
    &'a Identities<'a, 'a>,
    &'a Identity<'a, 'a>,
    &'a Ty,
    &'a ReceivingRigid,
    CallableIdentityRef<'a, 'a>,
    Range<usize>,
    Span,
    [usize; 8],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<Option<CallableIdentityRef<'a, 'a>>, Diagnostic>,
);

pub(in crate::elaboration::checked_rows) fn callable_identity_workspace_bytes() -> usize {
    size_of::<Workspace<'_>>() + LinkedSymbols::query_work_metadata_bytes()
}

impl<'prepared, 'store> Identities<'prepared, 'store> {
    /// The caller admits the named workspace and retains this complete owner.
    /// Construction borrows only this row's already predeclared authority.
    pub(in crate::elaboration::checked_rows) fn callable_identity<'identity>(
        &'identity self,
        index: usize,
        at: Span,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<CallableIdentityRef<'identity, 'store>>, Diagnostic> {
        charge(10)?;
        let row = self
            .rows
            .get(index)
            .ok_or_else(|| invalid("A callable identity needs its exact predeclared row.", at))?;
        let (family, ordinal) = match (row.family, row.ordinal) {
            (None, None) => return Ok(None),
            (Some(family), Some(ordinal)) => (family, ordinal),
            _ => {
                return Err(invalid(
                    "A callable identity retains its family and reserved ordinal together.",
                    row.header.declaration_span(),
                ));
            }
        };
        let generics = match row.header.kind() {
            HeaderKind::Function(signature) => signature.generics,
            HeaderKind::Rule(_) | HeaderKind::Constant(_) => &[],
            _ => {
                return Err(invalid(
                    "A callable identity needs its checked function, rule or initializer header.",
                    row.header.declaration_span(),
                ));
            }
        };
        charge(10)?;
        if ordinal >= self.next_ordinal
            || ordinal >= rava_core::MAX_FUNCTIONS
            || generics.len() > rava_core::MAX_PARAMETERS
            || row.parameters.len() != generics.len()
        {
            return Err(invalid(
                "A callable identity keeps its reserved ordinal and complete generic range.",
                row.header.declaration_span(),
            ));
        }
        let rigids = self.rigids.get(row.parameters.clone()).ok_or_else(|| {
            invalid(
                "The callable's fresh rigid range belongs to its predeclared owner.",
                row.header.declaration_span(),
            )
        })?;
        let parameters = self.parameters.get(row.parameters.clone()).ok_or_else(|| {
            invalid(
                "The callable's parameter types belong to its predeclared rigid range.",
                row.header.declaration_span(),
            )
        })?;
        for (offset, ((rigid, parameter), written)) in
            rigids.iter().zip(parameters).zip(generics).enumerate()
        {
            charge(10)?;
            let Ty::Rigid { id, name } = parameter else {
                return Err(invalid(
                    "A predeclared callable parameter retains its exact fresh rigid.",
                    rigid.span,
                ));
            };
            if *id != rigid.id
                || !Arc::ptr_eq(name, &rigid.name)
                || rigid.id >= self.next_rigid
                || offset > 0 && rigids[offset - 1].id.checked_add(1) != Some(rigid.id)
                || LinkedSymbols::compare_text_with_work(
                    rigid.name.as_ref(),
                    written,
                    &mut |count| charge(count),
                )? != Ordering::Equal
            {
                return Err(invalid(
                    "A callable identity keeps its fresh declared-order rigid names and types.",
                    rigid.span,
                ));
            }
        }
        charge(7)?;
        Ok(Some(CallableIdentityRef {
            header: row.header,
            family,
            #[cfg(test)]
            name: row.name,
            parameters,
            rigids,
            ordinal,
        }))
    }
}

impl<'identity, 'store> CallableIdentityRef<'identity, 'store> {
    pub(in crate::elaboration::checked_rows) fn header(&self) -> &'identity AdmittedHeader<'store> {
        self.header
    }
    pub(in crate::elaboration::checked_rows) fn family(&self) -> &'identity StoredFamilyId {
        self.family
    }
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows) fn name(&self) -> &'identity str {
        self.name
    }
    pub(in crate::elaboration::checked_rows) fn parameters(&self) -> &'identity [Ty] {
        self.parameters
    }
    pub(in crate::elaboration::checked_rows) fn rigids(&self) -> &'identity [ReceivingRigid] {
        self.rigids
    }
    pub(in crate::elaboration::checked_rows) fn ordinal(&self) -> usize {
        self.ordinal
    }
}
