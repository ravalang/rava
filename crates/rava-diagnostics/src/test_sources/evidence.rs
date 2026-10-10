//! Borrowed compiler-checked identity proof for a retained documentation example.
use super::*;
use rava_source::identity::IdentityError;

/// Trusted Rust adapter over a checked generated-example context. The consumer
/// constructs this adapter after binding the checked export and example input.
pub trait EvidenceIdentityContext {
    fn base_snapshot(&self) -> &str;
    fn generated_source(&self) -> &SourceSnapshot;
    fn check_type(&self, value: &PublicTypeIdentity) -> Result<(), IdentityError>;
    fn check_case(&self, value: &PublicCaseIdentity) -> Result<(), IdentityError>;
    fn check_operation(&self, value: &PublicOperationIdentity) -> Result<(), IdentityError>;
}
/// One checked example and the immutable source map retaining its original.
pub struct EvidenceSources<'a> {
    pub(super) sources: &'a SourceMap,
    pub(super) context: &'a dyn EvidenceIdentityContext,
}
impl SourceMap {
    pub fn with_evidence<'a>(
        &'a self,
        context: &'a dyn EvidenceIdentityContext,
    ) -> Result<EvidenceSources<'a>, WireError> {
        if context.base_snapshot() != self.snapshot {
            return Err(invalid(
                "example base snapshot differs from retained export",
            ));
        }
        let generated = context.generated_source();
        let aliases = self
            .alias_targets((generated.file().number(), generated.revision().number()))
            .ok_or_else(|| invalid("example original source is not bound"))?;
        let digest = Sha256::digest(generated.text().as_bytes());
        let mut encoded = [0u8; 64];
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for (index, byte) in digest.iter().copied().enumerate() {
            encoded[index * 2] = HEX[usize::from(byte >> 4)];
            encoded[index * 2 + 1] = HEX[usize::from(byte & 15)];
        }
        let mut matched = aliases
            .filter_map(|id| self.physical_get(id))
            .filter(|row| {
                row.snapshot.name() == generated.name()
                    && row.snapshot.text() == generated.text()
                    && row.digest.as_bytes() == encoded
            });
        let row = matched
            .next()
            .ok_or_else(|| invalid("example source differs from its retained original"))?;
        if matched.any(|other| other.key != row.key) {
            return Err(invalid(
                "example original maps to different logical sources",
            ));
        }
        Ok(EvidenceSources {
            sources: self,
            context,
        })
    }
}
impl EvidenceSources<'_> {
    pub fn into_portable(&self, value: &mut Value) -> Result<(), WireError> {
        self.sources.portable_with(value, Some(self.context))
    }
    pub fn into_local_at(
        &self,
        value: &mut Value,
        selection: &[SourceSelection<'_>],
    ) -> Result<(), WireError> {
        self.sources
            .local_with(value, selection, Some(self.context))
    }
    pub fn restore_at(
        &self,
        portable: &Value,
        code: &'static str,
        rule: Option<&'static str>,
        selection: &[SourceSelection<'_>],
    ) -> Result<Diagnostic, WireError> {
        self.sources
            .restore_with(portable, code, rule, selection, Some(self.context))
    }
}
#[cfg(test)]
pub(super) mod tests;
