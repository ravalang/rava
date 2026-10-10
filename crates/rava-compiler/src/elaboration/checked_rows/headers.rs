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
    pub(in crate::elaboration) function: usize,
    pub(in crate::elaboration) signature: Signature,
    pub(in crate::elaboration) name_span: Span,
    pub(in crate::elaboration) declaration_span: Span,
}

#[cfg(test)]
mod tests;
