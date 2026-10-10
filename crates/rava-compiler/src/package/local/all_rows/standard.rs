//! One complete parsed Standard union borrows the original configured capture.
use crate::{
    elaboration::checked_rows::syntax_receipt::complete_syntax_receipt,
    package::{
        diagnostics,
        interface::{
            admission::{Budget, MAXIMUM},
            common::CommonSource,
        },
        local::{
            PhysicalModuleSource, PhysicalSourceId, SourceRole,
            configured_modules::ConfiguredModuleSet,
        },
    },
    standard::StandardContext,
};
use rava_source::{Diagnostic, SourceSnapshot, Span, identity::ModuleIdentity};
use rava_syntax::CompleteModule;
use std::mem::size_of;

pub(crate) struct ParsedStandard<'captured> {
    modules: &'captured ConfiguredModuleSet,
    _context: &'captured StandardContext,
    entries: Vec<StandardOriginal<'captured>>,
    metadata_bytes: usize,
    _peak_metadata_bytes: usize,
}
pub(crate) struct StandardOriginal<'captured> {
    captured: &'captured PhysicalModuleSource,
    syntax: CompleteModule,
}
pub(crate) struct StandardPlan<'parsed, 'captured> {
    parsed: &'parsed ParsedStandard<'captured>,
    sources: Vec<CommonSource<'parsed>>,
    order: Vec<usize>,
    metadata_bytes: usize,
    _peak_metadata_bytes: usize,
}
#[derive(Clone, Copy, Default)]
struct Frame {
    module: usize,
    next: usize,
}
const RESOURCE: &str = "captured Standard metadata bytes";
const PARSE_WORKSPACE: usize = size_of::<Budget>()
    + size_of::<CompleteModule>()
    + size_of::<sha2::Sha256>()
    + size_of::<[u8; 32]>()
    + 128;
const CLOSURE_BYTES: usize =
    rava_stdlib::CATALOG_BYTES.len() * 4 + crate::standard::MAX_MODULES * 256;

fn invalid(detail: &str, at: Span) -> Diagnostic {
    crate::elaboration::interface_concepts::reference_failure(
        "captured Standard originals",
        detail,
        at,
    )
}
fn fallback(modules: &ConfiguredModuleSet) -> &SourceSnapshot {
    modules.discovery().nodes()[0].manifest_source()
}
fn standard(source: &PhysicalModuleSource) -> bool {
    source.role() == SourceRole::Standard
        || matches!(source.module(), ModuleIdentity::Standard { .. })
}
pub(crate) fn validate_original(source: &PhysicalModuleSource, at: Span) -> Result<(), Diagnostic> {
    let ModuleIdentity::Standard {
        bundle_digest,
        domain,
    } = source.module()
    else {
        return Err(invalid(
            "A captured Standard source needs its Standard module owner.",
            at,
        ));
    };
    let snapshot = source.snapshot();
    let at = snapshot.span(0..0).expect("captured Standard span");
    let entry = crate::standard::captured_entry(domain).ok_or_else(|| {
        invalid(
            "The Standard module must belong to this compiler's catalog.",
            at,
        )
    })?;
    let payload = rava_stdlib::PAYLOAD_FILES
        .iter()
        .find(|file| file.path == entry.path);
    if source.role() != SourceRole::Standard
        || source.node().is_some()
        || bundle_digest != rava_stdlib::BUNDLE_DIGEST
        || source.representative() != PhysicalSourceId::of(snapshot)
        || source.relative_path() != entry.path
        || snapshot.text().len() != entry.bytes
        || !crate::standard::admits_captured(
            domain,
            source.relative_path(),
            snapshot.text().as_bytes(),
        )
        || payload.is_none_or(|file| file.bytes != snapshot.text().as_bytes())
    {
        return Err(invalid(
            "The Standard original must retain its compiled bundle, domain, path and exact payload.",
            at,
        ));
    }
    Ok(())
}
impl<'captured> ParsedStandard<'captured> {
    pub(crate) fn new(
        modules: &'captured ConfiguredModuleSet,
        context: &'captured StandardContext,
        additional_retained: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::capture(modules, context, additional_retained).map_err(|failure| match failure {
            ParseFailure::One(error) => vec![error],
            ParseFailure::Syntax(errors) => errors,
        })
    }
    fn capture(
        modules: &'captured ConfiguredModuleSet,
        context: &'captured StandardContext,
        additional_retained: usize,
    ) -> Result<Self, ParseFailure> {
        let at = fallback(modules).span(0..0).expect("manifest start");
        let baseline = modules.metadata_bytes().saturating_add(additional_retained);
        let mut budget = Budget::package(MAXIMUM, at, RESOURCE);
        budget.reserve(baseline)?;
        budget.reserve(size_of::<Self>() + PARSE_WORKSPACE)?;
        // The compiled catalog bounds the temporary closure before it is copied.
        budget.reserve(CLOSURE_BYTES)?;
        let closure =
            crate::standard::captured_closure(modules.normalized().standard_requirements())?;
        let count = modules
            .sources()
            .iter()
            .filter(|source| standard(source))
            .count();
        if count != closure.len() || count > crate::standard::MAX_MODULES {
            return Err(invalid(
                "The complete captured Standard inventory must equal the admitted catalog closure.",
                at,
            )
            .into());
        }
        budget.reserve(size_of::<Vec<&PhysicalModuleSource>>())?;
        let mut inventory = budget.vector(count)?;
        inventory.extend(modules.sources().iter().filter(|source| standard(source)));
        inventory.sort_unstable_by(|a, b| a.module().cmp(b.module()));
        let mut total = 0usize;
        for (source, domain) in inventory.iter().zip(&closure) {
            validate_original(source, at)?;
            if source.module().domain() != Some(domain.as_str()) {
                return Err(invalid(
                    "Every catalog module needs one exact captured Standard original.",
                    at,
                )
                .into());
            }
            total = total.saturating_add(source.snapshot().text().len());
        }
        if total > crate::standard::MAX_SOURCE_BYTES {
            return Err(diagnostics::limit(
                "captured Standard source bytes",
                crate::standard::MAX_SOURCE_BYTES as u64,
                total as u64,
                Some(at),
            )
            .into());
        }
        if inventory.windows(2).any(|p| p[0].module() == p[1].module())
            || inventory.iter().enumerate().any(|(i, a)| {
                inventory[..i].iter().any(|b| {
                    PhysicalSourceId::of(a.snapshot()) == PhysicalSourceId::of(b.snapshot())
                })
            })
        {
            return Err(invalid("Standard originals need distinct canonical modules and original snapshot identities.", at).into());
        }
        drop(closure);
        budget.release(CLOSURE_BYTES);
        let mut entries = budget.vector(count)?;
        for captured in &inventory {
            let source = captured.snapshot();
            #[cfg(test)]
            PARSE_COUNT.with(|count| count.set(count.get() + 1));
            let syntax = rava_syntax::parse_complete(source).map_err(ParseFailure::Syntax)?;
            if syntax.module().domain.as_deref() != captured.module().domain() {
                return Err(invalid(
                    "The parsed Standard domain must match its captured catalog owner.",
                    syntax.module().domain_span.unwrap_or(at),
                )
                .into());
            }
            let receipt = complete_syntax_receipt(&syntax, source, budget.remaining())?;
            budget.reserve(receipt.peak_bytes)?;
            budget.release(receipt.peak_bytes - receipt.heap_bytes);
            entries.push(StandardOriginal { captured, syntax });
        }
        let inventory_bytes = size_of::<Vec<&PhysicalModuleSource>>()
            + inventory.capacity() * size_of::<&PhysicalModuleSource>();
        drop(inventory);
        budget.release(inventory_bytes);
        let peak_metadata_bytes = budget.peak() - baseline;
        budget.release(PARSE_WORKSPACE);
        Ok(Self {
            modules,
            _context: context,
            entries,
            metadata_bytes: budget.used() - baseline,
            _peak_metadata_bytes: peak_metadata_bytes,
        })
    }
    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[StandardOriginal<'captured>] {
        &self.entries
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
impl<'captured> StandardOriginal<'captured> {
    pub(crate) fn captured(&self) -> &'captured PhysicalModuleSource {
        self.captured
    }
    pub(crate) fn owner(&self) -> &'captured ModuleIdentity {
        self.captured.module()
    }
    pub(crate) fn syntax(&self) -> &CompleteModule {
        &self.syntax
    }
}
impl<'parsed, 'captured: 'parsed> StandardPlan<'parsed, 'captured> {
    pub(crate) fn new(
        parsed: &'parsed ParsedStandard<'captured>,
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        let at = fallback(parsed.modules).span(0..0).expect("manifest start");
        let baseline = parsed
            .modules
            .metadata_bytes()
            .saturating_add(parsed.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = Budget::package(MAXIMUM, at, RESOURCE);
        budget.reserve(baseline)?;
        budget.reserve(size_of::<Self>() + size_of::<Budget>())?;
        let mut sources = budget.vector(parsed.entries.len())?;
        for entry in &parsed.entries {
            sources.push(CommonSource {
                owner: entry.owner(),
                source: entry.captured.snapshot(),
                declarations: entry.syntax.module(),
            });
        }
        let mut order = budget.vector(parsed.entries.len())?;
        let workspace = crate::standard::MAX_MODULES * (size_of::<u8>() + size_of::<Frame>());
        budget.reserve(workspace)?;
        let mut state = [0u8; crate::standard::MAX_MODULES];
        let mut stack = [Frame::default(); crate::standard::MAX_MODULES];
        // Validate every source import before entering the iterative ordering walk.
        for source in &sources {
            for (index, import) in source.declarations.imports.iter().enumerate() {
                if import.alias == "Core"
                    || source.declarations.imports[..index]
                        .iter()
                        .any(|other| other.alias == import.alias)
                {
                    return Err(crate::package::diagnostics::alias(
                        &import.alias,
                        import.alias_span,
                        None,
                        "Each Standard import needs one distinct ordinary alias.",
                    ));
                }
                if !sources
                    .iter()
                    .any(|target| target.owner.domain() == Some(import.domain.as_str()))
                {
                    return Err(invalid(
                        "A Standard source import must resolve within the same complete captured catalog closure.",
                        import.domain_span,
                    ));
                }
            }
        }
        for start in 0..sources.len() {
            if state[start] == 2 {
                continue;
            }
            let mut depth = 1usize;
            stack[0] = Frame {
                module: start,
                next: 0,
            };
            state[start] = 1;
            while depth > 0 {
                let frame = &mut stack[depth - 1];
                let current = frame.module;
                let imports = &sources[current].declarations.imports;
                if let Some(import) = imports.get(frame.next) {
                    frame.next += 1;
                    let target = sources
                        .iter()
                        .position(|source| source.owner.domain() == Some(import.domain.as_str()))
                        .expect("complete imports checked");
                    match state[target] {
                        2 => continue,
                        1 => {
                            return Err(invalid(
                                "Captured Standard imports must preserve an acyclic initialization order.",
                                import.domain_span,
                            ));
                        }
                        _ => {}
                    }
                    state[target] = 1;
                    stack[depth] = Frame {
                        module: target,
                        next: 0,
                    };
                    depth += 1;
                } else {
                    depth -= 1;
                    state[current] = 2;
                    order.push(current);
                }
            }
        }
        let peak_metadata_bytes = budget.peak() - baseline;
        budget.release(workspace + size_of::<Budget>());
        Ok(Self {
            parsed,
            sources,
            order,
            metadata_bytes: budget.used() - baseline,
            _peak_metadata_bytes: peak_metadata_bytes,
        })
    }
    pub(crate) fn sources(&self) -> &[CommonSource<'parsed>] {
        &self.sources
    }
    pub(crate) fn entries(&self) -> &'parsed [StandardOriginal<'captured>] {
        &self.parsed.entries
    }
    pub(crate) fn order(&self) -> &[usize] {
        &self.order
    }
    pub(crate) fn modules(&self) -> &'captured ConfiguredModuleSet {
        self.parsed.modules
    }
    #[cfg(test)]
    pub(crate) fn context(&self) -> &'captured StandardContext {
        self.parsed._context
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self._peak_metadata_bytes
    }
    pub(crate) fn parsed_metadata_bytes(&self) -> usize {
        self.parsed.metadata_bytes()
    }
    pub(crate) fn validate(&self, at: Span) -> Result<(), Diagnostic> {
        if self.sources.len() != self.parsed.entries.len()
            || self.order.len() != self.sources.len()
            || self
                .order
                .iter()
                .enumerate()
                .any(|(i, &index)| index >= self.sources.len() || self.order[..i].contains(&index))
        {
            return Err(invalid(
                "The Standard plan needs complete original and module-order coverage.",
                at,
            ));
        }
        for (source, original) in self.sources.iter().zip(&self.parsed.entries) {
            validate_original(original.captured, at)?;
            if !std::ptr::eq(source.owner, original.owner())
                || !std::ptr::eq(source.source, original.captured.snapshot().as_ref())
                || !std::ptr::eq(source.declarations, original.syntax.module())
                || !original.syntax.belongs_to(source.source)
            {
                return Err(invalid(
                    "The Standard plan must borrow its exact captured owner, syntax and original snapshot.",
                    at,
                ));
            }
        }
        Ok(())
    }
}
#[cfg(test)]
thread_local! { pub(crate) static PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
