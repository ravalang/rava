//! Native compilation receives the Configuration of the Package it compiled.
use super::{
    CheckedAnalysisBinding, CheckedExample, Package, PreparedExample, diagnostics as d,
    interface::admission::{Budget, MAXIMUM},
    local,
};
use rava_core::VerifiedProgram;
use rava_source::{
    Diagnostic, SourceSnapshot,
    configuration::CheckedConfiguration,
    diagnostic::{Explanation, FactValue, Reason},
    identity::SymbolKey,
};
use std::{mem::size_of, sync::Arc};

/// A verified selected program and the exact configured Package that produced it.
///
/// Package compilation owns construction; the Package remains borrowed through
/// native preparation and execution.
pub struct ConfiguredProgram<'a> {
    program: VerifiedProgram,
    _base: &'a Package,
    configuration: &'a CheckedConfiguration,
    additional_metadata_bytes: usize,
    generated_source: Option<(Arc<SourceSnapshot>, usize)>,
}
impl ConfiguredProgram<'_> {
    pub fn program(&self) -> &VerifiedProgram {
        &self.program
    }
    /// Bind the program's adapter calls to one composed adapter set (Design
    /// 111); core verifies the table against every call.
    pub fn with_adapters(
        self,
        table: rava_core::adapters::AdapterTable,
    ) -> Result<Self, rava_core::VerificationError> {
        let program = self.program.with_adapters(table)?;
        Ok(Self { program, ..self })
    }
    pub fn configuration(&self) -> &CheckedConfiguration {
        self.configuration
    }
    /// Retained wrapper and program metadata beyond the borrowed Package.
    ///
    /// For examples this includes the generated snapshot after preparation,
    /// binding and checked-example inputs are dropped. A retained evidence
    /// context adds only `additional_metadata_bytes()`, sharing that snapshot.
    /// Native callers count Package + this receipt + their other retained owners.
    pub fn additional_metadata_bytes(&self) -> usize {
        self.additional_metadata_bytes
    }
    /// The shared generated allocation whose receipt transferred to this wrapper.
    ///
    /// Native callers may transfer this amount from an export that retains the
    /// same Arc after dropping preparation, binding and checked-example inputs.
    /// Base sources and separate equal-content snapshots return `None`.
    pub fn shared_generated_source_metadata_bytes(
        &self,
        source: &Arc<SourceSnapshot>,
    ) -> Option<usize> {
        self.generated_source
            .as_ref()
            .filter(|(generated, _)| Arc::ptr_eq(generated, source))
            .map(|(_, bytes)| *bytes)
    }
}
impl Package {
    /// Compile the selected entry under this Package's admitted Configuration.
    /// `extra` excludes the Package receipt and includes other live caller metadata.
    pub fn compile_configured_with_retained(
        &self,
        entry: Option<&str>,
        extra: usize,
    ) -> Result<ConfiguredProgram<'_>, Vec<Diagnostic>> {
        let configuration = begin(self, &self.manifest_source, extra, 0)?;
        let program = self
            .compile_with_retained(entry, extra.saturating_add(size_of::<ConfiguredProgram>()))?;
        finish(
            self,
            configuration,
            program,
            &self.manifest_source,
            extra,
            0,
            0,
        )
    }
    /// Compile one canonical Application function under the same Configuration.
    pub fn compile_configured_entry_with_retained(
        &self,
        key: &SymbolKey,
        extra: usize,
    ) -> Result<ConfiguredProgram<'_>, Vec<Diagnostic>> {
        let configuration = begin(self, &self.manifest_source, extra, 0)?;
        let program = self.compile_entry_with_retained(
            key,
            extra.saturating_add(size_of::<ConfiguredProgram>()),
        )?;
        finish(
            self,
            configuration,
            program,
            &self.manifest_source,
            extra,
            0,
            0,
        )
    }
}
impl<'a> PreparedExample<'a> {
    /// Compile this generated source with its checked binding and evidence.
    /// `extra` excludes Package, preparation, binding and checked-example receipts.
    /// The returned value borrows the base Package, allowing those inputs to drop.
    pub fn compile_configured_with_evidence_retained(
        &self,
        binding: &CheckedAnalysisBinding<'_>,
        checked: &CheckedExample<'_>,
        extra: usize,
    ) -> Result<ConfiguredProgram<'a>, Vec<Diagnostic>> {
        let inputs = self
            .metadata_bytes()
            .saturating_add(binding.metadata_bytes())
            .saturating_add(checked.metadata_bytes());
        let configuration = begin(self.base, self.source(), extra, inputs)?;
        let program = self.compile_with_evidence_retained(
            binding,
            checked,
            extra.saturating_add(size_of::<ConfiguredProgram>()),
        )?;
        // Preparation already admits this snapshot and Arc control. Transfer its
        // receipt to the program that retains it after temporary inputs drop.
        let snapshot =
            local::snapshot_metadata(self.source()).saturating_add(2 * size_of::<usize>());
        finish(
            self.base,
            configuration,
            program,
            self.source(),
            extra,
            inputs,
            snapshot,
        )
    }
}
fn begin<'a>(
    base: &'a Package,
    source: &SourceSnapshot,
    extra: usize,
    inputs: usize,
) -> Result<&'a CheckedConfiguration, Vec<Diagnostic>> {
    base.require_saved_configuration("prepare a configured native program")
        .map_err(|error| vec![error])?;
    budget(base, source, extra, inputs).map_err(|e| vec![e])?;
    base.configuration().map(|c| c.as_ref()).ok_or_else(|| {
        let span = source.span(0..0).expect("retained compiler input");
        let detail = "Native configured compilation needs this Package's admitted Configuration.";
        let mut explanation = Explanation::new(Reason::PackageInput);
        explanation.fact(FactValue::Operation("compile configured package".into()), Some(span));
        explanation.fact(FactValue::Source { name: source.name().into(), byte_offset: None, byte_length: None }, Some(span));
        d::requirement(&mut explanation, "R065", detail, Some(span));
        vec![d::finish("E_MANIFEST", "R065", detail, Some(span), explanation,
            "Capture or restore the package with its selected Configuration, then compile that package.")]
    })
}
fn budget(
    base: &Package,
    source: &SourceSnapshot,
    extra: usize,
    inputs: usize,
) -> Result<Budget, Diagnostic> {
    let mut budget = Budget::package(
        MAXIMUM,
        source.span(0..0).expect("retained compiler input"),
        "configured program metadata bytes",
    );
    budget.reserve(
        base.metadata_bytes()
            .saturating_add(extra)
            .saturating_add(inputs)
            .saturating_add(size_of::<ConfiguredProgram>()),
    )?;
    Ok(budget)
}
fn program_metadata(program: &VerifiedProgram) -> usize {
    program
        .concepts()
        .map_or(0, |c| {
            c.ownership()
                .metadata_bytes()
                .saturating_add(2 * size_of::<usize>())
        })
        .saturating_add(program.example_evidence().map_or(0, |e| e.metadata_bytes()))
}
fn finish<'a>(
    base: &'a Package,
    configuration: &'a CheckedConfiguration,
    program: VerifiedProgram,
    source: &Arc<SourceSnapshot>,
    extra: usize,
    inputs: usize,
    transferred_snapshot: usize,
) -> Result<ConfiguredProgram<'a>, Vec<Diagnostic>> {
    let owned = program_metadata(&program);
    let mut admission = budget(base, source, extra, inputs).map_err(|e| vec![e])?;
    admission.reserve(owned).map_err(|e| vec![e])?;
    Ok(ConfiguredProgram {
        generated_source: (transferred_snapshot != 0)
            .then(|| (source.clone(), transferred_snapshot)),
        program,
        _base: base,
        configuration,
        additional_metadata_bytes: size_of::<ConfiguredProgram>()
            .saturating_add(owned)
            .saturating_add(transferred_snapshot),
    })
}

#[cfg(test)]
mod tests;
