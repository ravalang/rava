//! Public identities use the profile retained by the checked compiler model.
use super::*;
use rava_source::identity::{IdentityError, IdentityWireContext};

pub(super) trait WireIdentity {
    fn length(
        &self,
        context: IdentityWireContext<'_>,
        maximum: usize,
    ) -> Result<usize, IdentityError>;
    fn bytes(
        &self,
        context: IdentityWireContext<'_>,
        maximum: usize,
    ) -> Result<Vec<u8>, IdentityError>;
}
macro_rules! wire_identity {
    ($ty:ty, $length:ident, $bytes:ident) => {
        impl WireIdentity for $ty {
            fn length(
                &self,
                context: IdentityWireContext<'_>,
                maximum: usize,
            ) -> Result<usize, IdentityError> {
                context.$length(self, maximum)
            }
            fn bytes(
                &self,
                context: IdentityWireContext<'_>,
                maximum: usize,
            ) -> Result<Vec<u8>, IdentityError> {
                context.$bytes(self, maximum)
            }
        }
    };
}
wire_identity!(ModuleIdentity, module_len, encode_module);
wire_identity!(SymbolKey, key_len, encode_key);
wire_identity!(InlineType, type_len, encode_type);

fn failure(checked: &CheckedMetadata, failure: IdentityError) -> Diagnostic {
    if failure == IdentityError::Limit {
        budget_error(
            checked,
            "canonical identity bytes",
            MAX_EXPORT_BYTES,
            MAX_EXPORT_BYTES + 1,
        )
    } else {
        error(
            checked,
            Reason::MetadataReference,
            "A metadata identity differs from its checked package profile or module inventory.",
        )
    }
}
pub(super) fn context(checked: &CheckedMetadata) -> Result<IdentityWireContext<'_>, Diagnostic> {
    checked.wire_context().map_err(|e| failure(checked, e))
}
pub(super) fn length(
    checked: &CheckedMetadata,
    value: &impl WireIdentity,
    maximum: usize,
) -> Result<usize, Diagnostic> {
    value
        .length(context(checked)?, maximum)
        .map_err(|e| failure(checked, e))
}
pub(super) fn bytes(
    checked: &CheckedMetadata,
    value: &impl WireIdentity,
) -> Result<Vec<u8>, Diagnostic> {
    value
        .bytes(context(checked)?, MAX_EXPORT_BYTES)
        .map_err(|e| failure(checked, e))
}

pub(super) fn source_key(
    checked: &CheckedMetadata,
    module: &ModuleIdentity,
    path: Option<&str>,
    memory: &mut Memory,
) -> Result<String, Diagnostic> {
    let key = context(checked)?
        .source_key(module, path, MAX_EXPORT_BYTES)
        .map_err(|error| failure(checked, error))?;
    let mut result = memory.string(key.len())?;
    result.extend(key.into_iter().map(char::from));
    Ok(result)
}
