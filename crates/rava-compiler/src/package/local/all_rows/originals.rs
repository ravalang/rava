//! Immutable parsed originals outlive every configuration's borrowed source plan.
use super::schedule::{RowOriginal, RowOriginals, RowSchedule, input, source_order, vector};
use crate::{
    elaboration::checked_rows::syntax_receipt::complete_syntax_receipt,
    package::{
        interface::common::CommonSource,
        local::{
            configured_modules::ConfiguredModuleSet, diagnostics, inputs::LocalMetadataBudget,
        },
    },
};
use rava_source::{
    Diagnostic, SourceSnapshot,
    identity::ModuleIdentity,
    package_identity::{ContentModule, ModuleOwner},
};
use rava_syntax::CompleteModule;
use std::mem::size_of;

pub(crate) struct ParsedOriginals<'captured> {
    modules: &'captured ConfiguredModuleSet,
    entries: Vec<ParsedOriginal<'captured>>,
    metadata_bytes: usize,
    _peak_metadata_bytes: usize,
}
pub(crate) struct ParsedOriginal<'captured> {
    original: RowOriginal<'captured>,
    owner: ModuleIdentity,
    syntax: CompleteModule,
}
pub(crate) struct RowPlans<'parsed, 'captured> {
    plans: Vec<RowPlan<'parsed, 'captured>>,
    metadata_bytes: usize,
    _peak_metadata_bytes: usize,
}
pub(crate) struct RowPlan<'parsed, 'captured> {
    originals: RowOriginals<'captured>,
    sources: Vec<CommonSource<'parsed>>,
}

fn text(
    value: &str,
    budget: &mut LocalMetadataBudget,
    source: &SourceSnapshot,
) -> Result<String, Diagnostic> {
    let at = source.span(0..0).ok();
    budget.reserve(value.len(), at)?;
    let mut copy = String::new();
    copy.try_reserve_exact(value.len()).map_err(|_| {
        input(
            source,
            "The host could not reserve the parsed source identity.",
        )
    })?;
    budget.reserve(copy.capacity().saturating_sub(value.len()), at)?;
    copy.push_str(value);
    Ok(copy)
}

impl<'captured> ParsedOriginals<'captured> {
    pub(crate) fn new(
        schedule: &RowSchedule<'captured>,
        additional_retained: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::capture(schedule, additional_retained).map_err(|failure| match failure {
            ParseFailure::One(error) => vec![error],
            ParseFailure::Syntax(errors) => errors,
        })
    }
    fn capture(
        schedule: &RowSchedule<'captured>,
        additional_retained: usize,
    ) -> Result<Self, ParseFailure> {
        let modules = schedule.modules();
        let fallback = modules.discovery().nodes()[0].manifest_source();
        let baseline = modules
            .metadata_bytes()
            .saturating_add(schedule.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = LocalMetadataBudget::from_retained(baseline, fallback.span(0..0).ok())?;
        budget.reserve(size_of::<Self>(), fallback.span(0..0).ok())?;
        let mut entries = vector(schedule.sources().len(), &mut budget, fallback)?;
        let mut peak = budget.used();
        for content in schedule.sources() {
            let original = schedule.original_for(content)?;
            let source = original.captured().source();
            let ModuleOwner::Local { instance } = &content.module().owner else {
                return Err(input(
                    source,
                    "A parsed local source needs its admitted instance owner.",
                )
                .into());
            };
            let owner = ModuleIdentity::Local {
                instance: text(instance.as_str(), &mut budget, source)?,
                domain: text(&content.module().domain, &mut budget, source)?,
            };
            let syntax = rava_syntax::parse_complete(source).map_err(ParseFailure::Syntax)?;
            let declarations = syntax.module();
            if declarations.domain.as_deref() != Some(content.module().domain.as_str()) {
                return Err(diagnostics::input(
                    Some(source),
                    declarations.domain_span.or_else(|| source.span(0..0).ok()),
                    "parse every declared source alternative",
                    "The source domain must match its original manifest mapping.",
                )
                .into());
            }
            // Parser working storage follows the source/token/depth limits. This
            // receipt admits the complete retained result before it joins the inventory.
            let receipt = complete_syntax_receipt(&syntax, source, budget.remaining())?;
            peak = peak.max(budget.used().saturating_add(receipt.peak_bytes));
            budget.reserve(receipt.heap_bytes, source.span(0..0).ok())?;
            entries.push(ParsedOriginal {
                original,
                owner,
                syntax,
            });
        }
        Ok(Self {
            modules,
            entries,
            metadata_bytes: budget.used() - baseline,
            _peak_metadata_bytes: peak - baseline,
        })
    }
    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[ParsedOriginal<'captured>] {
        &self.entries
    }
    pub(crate) fn get(&self, content: &ContentModule) -> Option<&ParsedOriginal<'captured>> {
        self.entries
            .binary_search_by(|entry| source_order(entry.original.content(), content))
            .ok()
            .map(|index| &self.entries[index])
            .filter(|entry| std::ptr::eq(entry.original.content(), content))
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self._peak_metadata_bytes
    }
}
enum ParseFailure {
    One(Diagnostic),
    Syntax(Vec<Diagnostic>),
}
impl From<Diagnostic> for ParseFailure {
    fn from(error: Diagnostic) -> Self {
        Self::One(error)
    }
}
impl<'captured> ParsedOriginal<'captured> {
    #[cfg(test)]
    pub(crate) fn original(&self) -> &RowOriginal<'captured> {
        &self.original
    }
    #[cfg(test)]
    pub(crate) fn owner(&self) -> &ModuleIdentity {
        &self.owner
    }
    #[cfg(test)]
    pub(crate) fn syntax(&self) -> &CompleteModule {
        &self.syntax
    }
    fn common(&self) -> CommonSource<'_> {
        CommonSource {
            owner: &self.owner,
            source: self.original.captured().source(),
            declarations: self.syntax.module(),
        }
    }
}
impl<'parsed, 'captured: 'parsed> RowPlans<'parsed, 'captured> {
    pub(crate) fn new(
        schedule: &RowSchedule<'captured>,
        parsed: &'parsed ParsedOriginals<'captured>,
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        let modules = schedule.modules();
        let fallback = modules.discovery().nodes()[0].manifest_source();
        let at = fallback.span(0..0).ok();
        if !std::ptr::eq(parsed.modules, modules) {
            return Err(input(
                fallback,
                "The parsed originals and row plans must share their exact captured graph.",
            ));
        }
        let baseline = modules
            .metadata_bytes()
            .saturating_add(schedule.metadata_bytes())
            .saturating_add(parsed.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = LocalMetadataBudget::from_retained(baseline, at)?;
        let count = schedule.instances().try_fold(0usize, |count, instance| {
            Ok::<_, Diagnostic>(count.saturating_add(schedule.row_names(instance)?.count()))
        })?;
        budget.reserve(size_of::<Self>(), at)?;
        let mut plans = vector(count, &mut budget, fallback)?;
        let mut peak = budget.used();
        for instance in schedule.instances() {
            for name in schedule.row_names(instance)? {
                let additional = additional_retained
                    .saturating_add(parsed.metadata_bytes())
                    .saturating_add(budget.used() - baseline);
                let originals = schedule.originals(instance, name, additional)?;
                peak = peak.max(
                    budget
                        .used()
                        .saturating_add(originals.peak_metadata_bytes()),
                );
                budget.reserve(originals.metadata_bytes(), at)?;
                // These standalone headers coexist with their containing plan slot
                // until the originals and vector are moved into that slot.
                budget.reserve(size_of::<Vec<CommonSource<'_>>>(), at)?;
                let mut sources = vector(originals.sources().len(), &mut budget, fallback)?;
                for original in originals.sources() {
                    let entry = parsed.get(original.content()).ok_or_else(|| {
                        input(
                            original.captured().source(),
                            "The selected source needs its exact parsed original.",
                        )
                    })?;
                    let actual = original.captured().source();
                    let expected = entry.original.captured().source();
                    if actual.file() != expected.file()
                        || actual.revision() != expected.revision()
                        || !std::ptr::eq(actual.text(), expected.text())
                        || !entry.syntax.belongs_to(actual)
                    {
                        return Err(input(
                            actual,
                            "The parsed source must retain the selected original file, revision and bytes.",
                        ));
                    }
                    sources.push(entry.common());
                }
                peak = peak.max(budget.used());
                plans.push(RowPlan { originals, sources });
                budget.release(size_of::<RowOriginals<'_>>() + size_of::<Vec<CommonSource<'_>>>());
            }
        }
        Ok(Self {
            plans,
            metadata_bytes: budget.used() - baseline,
            _peak_metadata_bytes: peak - baseline,
        })
    }
    pub(crate) fn plans(&self) -> &[RowPlan<'parsed, 'captured>] {
        &self.plans
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self._peak_metadata_bytes
    }
}
impl<'parsed, 'captured> RowPlan<'parsed, 'captured> {
    pub(crate) fn originals(&self) -> &RowOriginals<'captured> {
        &self.originals
    }
    pub(crate) fn sources(&self) -> &[CommonSource<'parsed>] {
        &self.sources
    }
}

#[cfg(test)]
mod tests;
