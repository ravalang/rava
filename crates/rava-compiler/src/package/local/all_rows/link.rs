//! A linked row owns local syntax and the canonical checked import attestations.
use super::routes::RowRoutes;
use crate::{elaboration::checked_rows::headers::PreparedImports, standard_intrinsics::Calls};
use rava_source::Diagnostic;

pub(crate) struct LinkedRow {
    module: rava_syntax::Module,
    calls: Calls,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl LinkedRow {
    /// Modules, routes and preparation are counted by this producer. The caller
    /// supplies every other live owner through `additional_retained`.
    #[cfg(test)]
    pub(crate) fn new(
        routes: &RowRoutes<'_, '_, '_>,
        imports: &mut PreparedImports<'_, '_>,
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        Self::with_bridges(routes, imports, additional_retained, None)
    }
    /// A row whose owner modules may reserve native bridge bindings.
    pub(crate) fn with_bridges(
        routes: &RowRoutes<'_, '_, '_>,
        imports: &mut PreparedImports<'_, '_>,
        additional_retained: usize,
        bridges: Option<&crate::package::bridges::BridgeTable>,
    ) -> Result<Self, Diagnostic> {
        let (module, calls, metadata_bytes, peak_metadata_bytes) =
            crate::package::resolve::row::link(routes, imports, additional_retained, bridges)?;
        Ok(Self {
            module,
            calls,
            metadata_bytes,
            peak_metadata_bytes,
        })
    }
    #[cfg(test)]
    pub(crate) fn module(&self) -> &rava_syntax::Module {
        &self.module
    }
    #[cfg(test)]
    pub(crate) fn calls(&self) -> &Calls {
        &self.calls
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(crate) fn into_parts(self) -> (rava_syntax::Module, Calls) {
        (self.module, self.calls)
    }
}

#[cfg(test)]
pub(crate) mod tests;
