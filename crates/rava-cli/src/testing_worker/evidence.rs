//! A checked example context joined to the exact selected export input.
use super::*;
use rava_compiler::package::CheckedExampleEvidenceContext;
use rava_diagnostics::test_sources::EvidenceIdentityContext;
use rava_source::identity::{
    IdentityError, PublicCaseIdentity, PublicOperationIdentity, PublicTypeIdentity,
};

pub(crate) struct ExampleEvidence<'a> {
    context: &'a CheckedExampleEvidenceContext,
    export: &'a Export,
    input: &'a export::ExampleInput,
}
const EVIDENCE_MISMATCH: &str =
    "The checked example evidence differs from its selected export input.";
impl<'a> ExampleEvidence<'a> {
    pub(super) fn new(
        context: &'a CheckedExampleEvidenceContext,
        export: &'a Export,
        selected: &'a export::ExampleInput,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::new_checked(context, export, selected).map_err(|_| vec![fault(EVIDENCE_MISMATCH)])
    }
    pub(super) fn new_checked(
        context: &'a CheckedExampleEvidenceContext,
        export: &'a Export,
        selected: &'a export::ExampleInput,
    ) -> Result<Self, rava_diagnostics::wire::WireError> {
        let generated = context.generated_source();
        if context.base_snapshot() != export.snapshot()
            || !export
                .examples()
                .iter()
                .any(|input| std::ptr::eq(input, selected))
            || !selected.selected
            || selected.example.mode != rava_tooling::metadata::parser::ExampleMode::Test
            || generated.file() != selected.generated.file()
            || generated.revision() != selected.generated.revision()
            || generated.name() != selected.generated.name()
            || generated.text() != selected.generated.text()
        {
            return Err(rava_diagnostics::wire::WireError::Invalid(
                EVIDENCE_MISMATCH,
            ));
        }
        Ok(Self {
            context,
            export,
            input: selected,
        })
    }
}
impl ExampleEvidence<'_> {
    pub(super) fn projection<'a>(
        &'a self,
        capsule: &capsule::Capsule2,
        sources: &'a rava_diagnostics::test_sources::SourceMap,
    ) -> Result<
        rava_diagnostics::test_sources::example::ExampleProjection<'a>,
        rava_diagnostics::wire::WireError,
    > {
        use rava_diagnostics::{test_sources::example::ExampleProjection, wire::WireError};
        let invalid = || {
            WireError::Invalid("example projection differs from the selected prepared originals")
        };
        let binding = &capsule.binding;
        let TestIdentity::Example(selected) = &binding.test else {
            return Err(invalid());
        };
        if sources.snapshot() != self.export.snapshot()
            || binding.snapshot != self.export.snapshot()
            || binding.export_digest != self.export.digest()
            || selected.owner.snapshot != self.export.snapshot()
            || selected.owner.key != self.input.owner
            || selected.example != self.input.example.id
        {
            return Err(invalid());
        }
        let declaration = binding.declaration.as_ref().ok_or_else(invalid)?;
        let recorded = self
            .export
            .sources
            .physical_source((self.input.original.file(), self.input.original.revision()))
            .ok_or_else(invalid)?;
        let authored_row = binding.original(declaration.original).ok_or_else(invalid)?;
        let authored = sources
            .resolved_original(declaration.original.file, declaration.original.revision)
            .ok_or_else(invalid)?;
        if declaration.source != recorded.key
            || declaration.digest != recorded.digest
            || declaration.start != self.input.example.origin.range().start as u64
            || declaration.end != self.input.example.origin.range().end as u64
            || authored_row.kind != capsule::SourceKind2::Module
            || authored.key != declaration.source
            || authored.digest != declaration.digest
            || authored_row.key != authored.key
            || authored_row.digest != authored.digest
            || authored_row.name != authored.snapshot.name()
            || authored_row.text != authored.snapshot.text()
        {
            return Err(invalid());
        }
        let mut examples = binding
            .sources
            .rows()
            .iter()
            .filter(|row| row.kind == capsule::SourceKind2::Example);
        let row = examples.next().ok_or_else(invalid)?;
        if examples.next().is_some() {
            return Err(invalid());
        }
        let key = capsule::resolved_example_key(
            self.export.snapshot(),
            &self.input.owner,
            &self.input.example.id,
        )
        .map_err(|_| invalid())?;
        let generated = sources
            .resolved_original(row.original.file, row.original.revision)
            .ok_or_else(invalid)?;
        let payload = binding.example_input.as_ref().ok_or_else(invalid)?;
        if row.key.as_bytes() != key
            || row.key != generated.key
            || row.digest != generated.digest
            || row.name != generated.snapshot.name()
            || row.text != generated.snapshot.text()
            || payload.sha256 != row.digest
            || payload.text != row.text
        {
            return Err(invalid());
        }
        ExampleProjection::new(
            &self.input.original,
            &self.input.generated,
            &self.input.example.segments,
            self.input.example.origin,
            &authored.snapshot,
            &generated.snapshot,
        )
        .ok_or_else(invalid)
    }
}
impl EvidenceIdentityContext for ExampleEvidence<'_> {
    fn base_snapshot(&self) -> &str {
        self.context.base_snapshot()
    }
    fn generated_source(&self) -> &SourceSnapshot {
        self.context.generated_source()
    }
    fn check_type(&self, identity: &PublicTypeIdentity) -> Result<(), IdentityError> {
        self.context.check_public_type(identity)
    }
    fn check_case(&self, identity: &PublicCaseIdentity) -> Result<(), IdentityError> {
        self.context.check_public_case(identity)
    }
    fn check_operation(&self, identity: &PublicOperationIdentity) -> Result<(), IdentityError> {
        self.context.check_public_operation(identity)
    }
}
