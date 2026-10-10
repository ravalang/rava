//! Concrete callable provenance follows specialization without display-name inference.
use super::*;
use crate::elaboration::source_origins::{CheckedOrigin, NormalizedOrigin};

impl Normalizer<'_, '_> {
    pub(super) fn retain_source_origin(
        &mut self,
        name: &str,
        origin: Option<&CheckedOrigin>,
        substitution: &Substitution,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some(origin) = origin else {
            return Ok(());
        };
        let mut arguments = Vec::with_capacity(origin.rigids.len());
        for rigid in &origin.rigids {
            let ty = self.concrete(&self.checker.rigid(*rigid), substitution, span)?;
            arguments.push(self.syntax_type(&ty, span)?);
        }
        self.function_origins.insert(
            name.into(),
            NormalizedOrigin::Source {
                origin: origin.clone(),
                arguments,
            },
        );
        Ok(())
    }
}
