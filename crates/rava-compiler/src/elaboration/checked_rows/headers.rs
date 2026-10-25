//! Successful source-header resolution retained in its originating checker.
use super::super::*;
use rava_source::FileId;
mod projection;
pub(super) use projection::AdmittedHeaderType;
mod roots;
mod slots;
mod state;
#[cfg(test)]
pub(in crate::elaboration) use projection::{AdmittedHeader, HeaderKind};
#[cfg(test)]
pub(in crate::elaboration::checked_rows) use projection::{
    HeaderComparison, HeaderMembers, HeaderNominal, HeaderSignature,
};
pub(super) use roots::OperationRoots;
pub(in crate::elaboration) use slots::ImportedFunctionSlots;
#[cfg(test)]
pub(in crate::elaboration::checked_rows) use slots::install_for_test;
pub(in crate::elaboration) use state::ImportedHeaderState;
#[cfg(test)]
pub(in crate::elaboration) use state::{ImportedNominal, ImportedOriginal, ImportedRule};
mod inventory;
mod prepared;
pub(crate) use inventory::{CommonHeaderInventory, CommonHeaderRef, StandardHeaderInventory};
pub(in crate::elaboration::checked_rows) use prepared::CallableIdentityRef;
#[cfg(test)]
pub(crate) use prepared::PREPARED_IMPORT_WORK;
pub(crate) use prepared::{PreparedImports, PreparedModuleRef};

#[derive(Clone, Default)]
pub(in crate::elaboration) struct CheckedHeaderTypes {
    pub(in crate::elaboration) aliases: BTreeMap<String, Ty>,
    pub(in crate::elaboration) nouns: BTreeMap<(FileId, String), CheckedNoun>,
    pub(in crate::elaboration) members: BTreeMap<(FileId, String), CheckedMembersHeader>,
}
#[derive(Clone)]
pub(in crate::elaboration) struct CheckedNoun {
    pub(in crate::elaboration) subject: Ty,
    pub(in crate::elaboration) name_span: Span,
    pub(in crate::elaboration) declaration_span: Span,
}
#[derive(Clone)]
pub(in crate::elaboration) struct CheckedMembersHeader {
    pub(in crate::elaboration) subject: Ty,
    pub(in crate::elaboration) selector: CheckedMembersSelector,
    pub(in crate::elaboration) name_span: Span,
    pub(in crate::elaboration) declaration_span: Span,
}

#[derive(Clone)]
pub(in crate::elaboration) enum CheckedMembersSelector {
    Function {
        function: usize,
        signature: Signature,
    },
    Field {
        name: String,
        collection: Ty,
    },
}
impl CheckedMembersSelector {
    pub(in crate::elaboration) fn collection(&self) -> &Ty {
        match self {
            Self::Function { signature, .. } => &signature.result,
            Self::Field { collection, .. } => collection,
        }
    }
    pub(in crate::elaboration::checked_rows) fn add_storage(
        &self,
        size: &mut super::storage::RetainedSize<'_>,
    ) -> Result<(), Diagnostic> {
        match self {
            Self::Function { signature, .. } => {
                super::typed_storage::add_signature(signature, size)
            }
            Self::Field { name, collection } => {
                size.text(name)?;
                super::typed_storage::add_type(collection, size)
            }
        }
    }
}

#[cfg(test)]
impl CheckedMembersHeader {
    pub(in crate::elaboration) fn function(&self) -> usize {
        let CheckedMembersSelector::Function { function, .. } = &self.selector else {
            panic!("function selector expected")
        };
        *function
    }
    pub(in crate::elaboration) fn signature(&self) -> &Signature {
        let CheckedMembersSelector::Function { signature, .. } = &self.selector else {
            panic!("function selector expected")
        };
        signature
    }
}
#[cfg(test)]
mod tests;
