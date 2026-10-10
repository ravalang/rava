//! Generic ownership facts remain in the actual argument's checked authority.
use super::*;
use crate::metadata::admission::Allocation;
use rava_source::identity::InlineType;
use std::ops::Deref;

pub(super) struct Actual {
    pub(super) form: InlineType,
    pub(super) paths: instances::Paths,
    pub(super) display: String,
    pub(super) _receipt: instances::Receipt,
}
pub(super) struct Specialization<'a> {
    pub(super) signature: &'a Signature,
    pub(super) owner: &'a rava_source::identity::SymbolKey,
    pub(super) actuals: &'a [Actual],
    pub(super) ledger: &'a instances::Ledger,
    pub(super) state_bytes: usize,
}
pub(super) struct Context<'a, 's, 'm> {
    pub(super) checker: &'a Checker<'m>,
    pub(super) specialization: Option<Specialization<'s>>,
}
impl<'m> Deref for Context<'_, '_, 'm> {
    type Target = Checker<'m>;
    fn deref(&self) -> &Self::Target {
        self.checker
    }
}
impl<'a, 'm> Context<'a, '_, 'm> {
    pub(super) fn ordinary(checker: &'a Checker<'m>) -> Self {
        Self {
            checker,
            specialization: None,
        }
    }
}
impl Context<'_, '_, '_> {
    // This borrowed visit admits the legacy cost, resolution and formatting
    // passes before any of them inspect source bytes or solver edges. The
    // ledger also covers a cost walk which reaches its bound and returns None.
    pub(super) fn admit_resolution(
        &self,
        ty: &Ty,
        at: Span,
    ) -> Result<instances::Receipt, Diagnostic> {
        type Frame<'a> = (
            &'a Ty,
            std::slice::Iter<'a, Ty>,
            std::slice::Iter<'a, (String, Ty)>,
            [usize; 5],
            Result<(), Diagnostic>,
        );
        fn visit(
            c: &Context<'_, '_, '_>,
            ty: &Ty,
            at: Span,
            depth: usize,
            nodes: &mut usize,
        ) -> Result<(), Diagnostic> {
            c.step(64, at)?;
            // The legacy cost visitor stops before inspecting a node at this
            // depth. Preserve its existing None result after this admission.
            if depth >= MAX_TYPE_DEPTH {
                return Ok(());
            }
            *nodes = nodes.saturating_add(1);
            if *nodes > MAX_MATERIALIZED_TYPE_NODES {
                return Err(type_diagnostics::limit(
                    "expanded type nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    *nodes,
                    "R015",
                    at,
                ));
            }
            match ty {
                Ty::Var(index) => {
                    if let Some(Some(value)) = c.solver.retained_variables().get(*index) {
                        visit(c, value, at, depth + 1, nodes)?;
                    }
                }
                Ty::Named(name, arguments) => {
                    c.step(32 + name.len().saturating_mul(20), at)?;
                    for argument in arguments {
                        c.step(3, at)?;
                        visit(c, argument, at, depth + 1, nodes)?;
                    }
                }
                Ty::Function(parameters, result, _) => {
                    for (label, value) in parameters {
                        c.step(64 + label.len().saturating_mul(20), at)?;
                        visit(c, value, at, depth + 1, nodes)?;
                    }
                    visit(c, result, at, depth + 1, nodes)?;
                }
                Ty::Rigid { name, .. } => {
                    c.step(32 + name.len().saturating_mul(20), at)?;
                }
                _ => {}
            }
            Ok(())
        }
        let ledger = self
            .specialization
            .as_ref()
            .expect("affine resolution")
            .ledger;
        let receipt = ledger.ticket((MAX_TYPE_DEPTH + 1) * std::mem::size_of::<Frame<'_>>())?;
        visit(self, ty, at, 0, &mut 0)?;
        Ok(receipt)
    }
    pub(super) fn borrowed(
        &self,
        function: &str,
        label: &str,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        if self.specialization.is_some() {
            let comparisons = crate::package::interface::admission::btree_comparisons(
                self.borrowed_parameters.len(),
            );
            self.step(3 + comparisons.saturating_mul(4 + 2 * function.len()), at)?;
        }
        let labels = self.borrowed_parameters.get(function);
        if self.specialization.is_some() {
            let comparisons = crate::package::interface::admission::btree_comparisons(
                labels.map_or(0, BTreeSet::len),
            );
            self.step(3 + comparisons.saturating_mul(2 + 2 * label.len()), at)?;
        }
        Ok(labels.is_some_and(|labels| labels.contains(label)))
    }
    pub(super) fn step(&self, count: usize, at: Span) -> Result<(), Diagnostic> {
        if let Some(specialization) = &self.specialization {
            specialization.ledger.step(count, at)?;
        }
        Ok(())
    }
    pub(super) fn state_receipt(&self, at: Span) -> Result<Option<instances::Receipt>, Diagnostic> {
        let Some(specialization) = &self.specialization else {
            return Ok(None);
        };
        self.step(5, at)?;
        specialization
            .ledger
            .ticket(specialization.state_bytes)
            .map(Some)
    }
    pub(super) fn actual(
        &self,
        id: usize,
        name: &str,
        at: Span,
    ) -> Result<Option<&Actual>, Diagnostic> {
        let Some(specialization) = &self.specialization else {
            return Ok(None);
        };
        for (ordinal, parameter) in specialization.signature.rigids.iter().enumerate() {
            self.step(3, at)?;
            if *parameter != id {
                continue;
            }
            self.step(name.len().saturating_add(2), at)?;
            if specialization
                .signature
                .generic_names
                .get(ordinal)
                .map(String::as_str)
                != Some(name)
            {
                return Err(instances::invalid(
                    at,
                    "An affine actual keeps its exact declared rigid name and ordinal.",
                ));
            }
            return specialization
                .actuals
                .get(ordinal)
                .map(Some)
                .ok_or_else(|| {
                    instances::invalid(
                        at,
                        "Every affine generic ordinal needs its complete actual.",
                    )
                });
        }
        Err(instances::invalid(
            at,
            "An affine rigid needs the exact current function's generic declaration.",
        ))
    }
    pub(super) fn display_type(
        &self,
        ty: &Ty,
        at: Span,
    ) -> Result<(String, instances::Receipt), Diagnostic> {
        let specialization = self.specialization.as_ref().expect("affine display");
        let ledger = specialization.ledger;
        let _resolution = self.admit_resolution(ty, at)?;
        let cost = self
            .solver
            .resolution_cost(ty, ledger.remaining() / 512)
            .ok_or_else(|| ledger.failure())?;
        let maximum_actual = specialization
            .actuals
            .iter()
            .map(|actual| actual.display.len())
            .max()
            .unwrap_or(0);
        // The resolver cost includes each owned source byte and Ty/label header.
        // Each source node may additionally print an actual and a projected
        // owner label. This scratch keeps both formatting passes, the resolved
        // Ty, presentation indexes and the result live beside the old facts.
        let scratch = ledger.ticket(
            cost.saturating_mul(512 + 2 * maximum_actual)
                .saturating_add(
                    (MAX_TYPE_DEPTH + 1)
                        * std::mem::size_of::<(
                            &Ty,
                            &[Ty],
                            &[(String, Ty)],
                            std::fmt::Arguments<'_>,
                            [usize; 4],
                        )>(),
                ),
        )?;
        ledger.step(cost.saturating_mul(4 + specialization.actuals.len()), at)?;
        let resolved = self.solver.resolve_checked(ty, at)?;
        let (mut actuals, inventory) = ledger.vector(specialization.actuals.len())?;
        for (&rigid, actual) in specialization
            .signature
            .rigids
            .iter()
            .zip(specialization.actuals)
        {
            ledger.step(actual.display.len() + 3, at)?;
            let compound = match &actual.form {
                InlineType::Named { arguments, .. } => !arguments.is_empty(),
                InlineType::Function { .. } | InlineType::Validated { .. } => true,
                _ => false,
            };
            actuals.push((rigid, actual.display.as_str(), compound));
        }
        let display = self
            .checker
            .presentation(at, &[&resolved], &[])?
            .affine_type(&resolved, &actuals)?;
        ledger.step(display.len() + 2, at)?;
        let receipt = ledger.ticket(display.capacity())?;
        drop(actuals);
        drop(inventory);
        drop(resolved);
        drop(scratch);
        Ok((display, receipt))
    }
    pub(super) fn binding_diagnostic(
        &self,
        mut diagnostic: Diagnostic,
        binding: &Binding,
    ) -> Diagnostic {
        if self.specialization.is_none() {
            return diagnostic;
        }
        let (display, _receipt) = match self.display_type(&binding.ty, binding.span) {
            Ok(display) => display,
            Err(error) => return error,
        };
        let Some(explanation) = &mut diagnostic.explanation else {
            return diagnostic;
        };
        let ledger = self.specialization.as_ref().unwrap().ledger;
        let copies = explanation
            .facts
            .len()
            .saturating_add(diagnostic.labels.len());
        let _copies = match ledger.ticket(copies.saturating_mul(display.capacity())) {
            Ok(receipt) => receipt,
            Err(error) => return error,
        };
        if let Err(error) = ledger.step(copies.saturating_mul(display.len() + 3), binding.span) {
            return error;
        }
        let mut original = None;
        for fact in &mut explanation.facts {
            if let rava_source::diagnostic::FactValue::Binding { value_type, .. } = &mut fact.value
            {
                original = Some(std::mem::replace(value_type, display.clone()));
            }
        }
        if let Some(original) = original {
            for label in &mut diagnostic.labels {
                if label.span == binding.span && label.message.ends_with(&format!(" as {original}"))
                {
                    label.message.truncate(label.message.len() - original.len());
                    label.message.push_str(&display);
                }
            }
        }
        diagnostic
    }
    pub(super) fn type_diagnostic(
        &self,
        mut diagnostic: Diagnostic,
        ty: &Ty,
        at: Span,
    ) -> Diagnostic {
        if self.specialization.is_none() {
            return diagnostic;
        }
        let (display, _receipt) = match self.display_type(ty, at) {
            Ok(display) => display,
            Err(error) => return error,
        };
        if let Some(explanation) = &mut diagnostic.explanation {
            let ledger = self.specialization.as_ref().unwrap().ledger;
            let copies = explanation.facts.len();
            let _copies = match ledger.ticket(copies.saturating_mul(display.capacity())) {
                Ok(receipt) => receipt,
                Err(error) => return error,
            };
            if let Err(error) = ledger.step(copies.saturating_mul(display.len() + 3), at) {
                return error;
            }
            for fact in &mut explanation.facts {
                if let rava_source::diagnostic::FactValue::ActualType(value) = &mut fact.value {
                    *value = display.clone();
                    fact.knowledge = rava_source::diagnostic::Knowledge::Established;
                }
            }
        }
        diagnostic
    }
}
