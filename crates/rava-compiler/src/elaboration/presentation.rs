//! Authored names projected from checked owners and original caller routes.
use super::*;
use crate::package::local::{CheckedSourceGraph, LinkedSymbols, PhysicalSourceId};
use rava_core::source_ownership::SourceOwnershipTable;
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
use std::{
    cell::{Cell, RefCell},
    fmt::{self, Write},
    mem::size_of,
    sync::{Arc, Mutex},
};

const MAX_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
mod row;

/// A render shares the current checker's work allowance, including trial work.
#[derive(Clone, Copy, Default)]
pub(super) struct Context<'a> {
    pub(super) names: Option<&'a NamePresentation>,
    pub(super) work: Option<&'a Cell<usize>>,
    pub(super) checking_work: usize,
    pub(super) maximum_work: Option<usize>,
}

/// Shared identities are immutable. The ledger covers coexisting presentation
/// buffers and retained outputs throughout this checked analysis.
#[derive(Debug)]
pub(crate) struct NamePresentation {
    graph: Option<Arc<CheckedSourceGraph>>,
    symbols: Arc<LinkedSymbols>,
    owners: Arc<SourceOwnershipTable>,
    routes: Vec<usize>,
    example_imports: Option<Arc<Vec<crate::package::local::CheckedImport>>>,
    row_routes: Vec<row::OwnedRoute>,
    aliases: Vec<(String, String)>,
    exported: Vec<String>,
    bytes: Mutex<PresentationBytes>,
    external_bytes: usize,
}

#[derive(Debug)]
struct PresentationBytes {
    total: usize,
    scoped_external: usize,
}

fn invalid(at: Span) -> Diagnostic {
    crate::failures::internal(
        crate::failures::Check::MissingSourceTypeDeclaration,
        "R068",
        at,
    )
}
fn limit(resource: &str, maximum: usize, observed: usize, at: Span) -> Diagnostic {
    type_diagnostics::limit(resource, maximum, observed, "R068", at)
}
pub(crate) struct RetainedDependencies<'a> {
    pub graph: Option<&'a Arc<CheckedSourceGraph>>,
    pub example_imports: Option<&'a Arc<Vec<crate::package::local::CheckedImport>>>,
    pub symbols: &'a Arc<LinkedSymbols>,
    pub owners: &'a Arc<SourceOwnershipTable>,
}
impl NamePresentation {
    pub(crate) fn retained_dependencies(&self) -> RetainedDependencies<'_> {
        RetainedDependencies {
            graph: self.graph.as_ref(),
            example_imports: self.example_imports.as_ref(),
            symbols: &self.symbols,
            owners: &self.owners,
        }
    }
    pub(crate) fn new(
        graph: Arc<CheckedSourceGraph>,
        symbols: Arc<LinkedSymbols>,
        owners: Arc<SourceOwnershipTable>,
        extra_retained_bytes: usize,
        public: &BTreeSet<String>,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        Self::new_with_example(
            graph,
            symbols,
            owners,
            extra_retained_bytes,
            public,
            at,
            None,
        )
    }
    pub(crate) fn new_with_example(
        graph: Arc<CheckedSourceGraph>,
        symbols: Arc<LinkedSymbols>,
        owners: Arc<SourceOwnershipTable>,
        extra_retained_bytes: usize,
        public: &BTreeSet<String>,
        at: Span,
        example_imports: Option<Arc<Vec<crate::package::local::CheckedImport>>>,
    ) -> Result<Self, Diagnostic> {
        let baseline = graph.metadata_bytes();
        Self::with_inputs(
            Some(graph),
            baseline,
            symbols,
            owners,
            extra_retained_bytes,
            public,
            at,
            example_imports,
        )
    }
    pub(crate) fn standalone_example(
        baseline: usize,
        symbols: Arc<LinkedSymbols>,
        owners: Arc<SourceOwnershipTable>,
        extra_retained_bytes: usize,
        public: &BTreeSet<String>,
        at: Span,
        imports: Arc<Vec<crate::package::local::CheckedImport>>,
    ) -> Result<Self, Diagnostic> {
        Self::with_inputs(
            None,
            baseline,
            symbols,
            owners,
            extra_retained_bytes,
            public,
            at,
            Some(imports),
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn with_inputs(
        graph: Option<Arc<CheckedSourceGraph>>,
        baseline: usize,
        symbols: Arc<LinkedSymbols>,
        owners: Arc<SourceOwnershipTable>,
        extra_retained_bytes: usize,
        public: &BTreeSet<String>,
        at: Span,
        example_imports: Option<Arc<Vec<crate::package::local::CheckedImport>>>,
    ) -> Result<Self, Diagnostic> {
        let base_imports = graph.as_ref().map_or(&[][..], |g| g.imports());
        let route_count = base_imports
            .len()
            .saturating_add(example_imports.as_ref().map_or(0, |rows| rows.len()));
        let route = |index: usize| {
            if index < base_imports.len() {
                &base_imports[index]
            } else {
                &example_imports.as_ref().expect("admitted example routes")
                    [index - base_imports.len()]
            }
        };
        let external_bytes = baseline
            .saturating_add(symbols.metadata_bytes())
            .saturating_add(owners.metadata_bytes())
            .saturating_add(2 * size_of::<usize>())
            .saturating_add(extra_retained_bytes);
        let mut bytes = external_bytes
            .saturating_add(size_of::<Self>() + 2 * size_of::<usize>())
            .saturating_add(route_count.saturating_mul(size_of::<usize>()));
        bytes = public.iter().fold(
            bytes.saturating_add(public.len().saturating_mul(size_of::<String>())),
            |bytes, name| {
                bytes.saturating_add(name.split_once(':').map_or(0, |(_, name)| name.len()))
            },
        );
        let mut alias_count = 0usize;
        for (spelling, key) in symbols.entries() {
            let alias_bytes = match (key.kind, key.name.as_slice()) {
                (SymbolKind::Case, [owner, case]) => {
                    let owner = symbols
                        .spelling_for(&key.module, SymbolKind::Variant, owner)
                        .ok_or_else(|| invalid(at))?;
                    Some(owner.len().saturating_add(1 + case.len()))
                }
                (SymbolKind::Constant, [_]) => Some("$init:".len() + spelling.len()),
                _ => None,
            };
            if let Some(alias_bytes) = alias_bytes {
                alias_count += 1;
                bytes = bytes
                    .saturating_add(size_of::<(String, String)>())
                    .saturating_add(alias_bytes)
                    .saturating_add(spelling.len());
            }
        }
        if bytes > MAX_BYTES {
            return Err(limit("name presentation bytes", MAX_BYTES, bytes, at));
        }
        let mut exported = Vec::new();
        exported
            .try_reserve_exact(public.len())
            .map_err(|_| invalid(at))?;
        for entry in public {
            let (_, spelling) = entry.split_once(':').ok_or_else(|| invalid(at))?;
            let mut copy = String::new();
            copy.try_reserve_exact(spelling.len())
                .map_err(|_| invalid(at))?;
            copy.push_str(spelling);
            exported.push(copy);
        }
        exported.sort_unstable();
        let mut routes = Vec::new();
        routes
            .try_reserve_exact(route_count)
            .map_err(|_| limit("name presentation allocation", MAX_BYTES, bytes, at))?;
        routes.extend(0..route_count);
        routes.sort_unstable_by(|&a, &b| {
            let a = route(a);
            let b = route(b);
            a.physical_source()
                .cmp(&b.physical_source())
                .then(a.target().cmp(b.target()))
                .then(a.alias().cmp(b.alias()))
        });
        let mut aliases = Vec::new();
        aliases
            .try_reserve_exact(alias_count)
            .map_err(|_| invalid(at))?;
        for (spelling, key) in symbols.entries() {
            let parts = match (key.kind, key.name.as_slice()) {
                (SymbolKind::Case, [owner, case]) => Some((
                    symbols
                        .spelling_for(&key.module, SymbolKind::Variant, owner)
                        .ok_or_else(|| invalid(at))?,
                    ".",
                    case.as_str(),
                )),
                (SymbolKind::Constant, [_]) => Some(("$init:", "", spelling)),
                _ => None,
            };
            if let Some((first, separator, last)) = parts {
                let mut alias = String::new();
                alias
                    .try_reserve_exact(first.len() + separator.len() + last.len())
                    .map_err(|_| invalid(at))?;
                alias.push_str(first);
                alias.push_str(separator);
                alias.push_str(last);
                let mut target = String::new();
                target
                    .try_reserve_exact(spelling.len())
                    .map_err(|_| invalid(at))?;
                target.push_str(spelling);
                aliases.push((alias, target));
            }
        }
        aliases.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Ok(Self {
            graph,
            symbols,
            owners,
            routes,
            example_imports,
            row_routes: Vec::new(),
            aliases,
            exported,
            bytes: Mutex::new(PresentationBytes {
                total: bytes,
                scoped_external: 0,
            }),
            external_bytes,
        })
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.bytes.lock().map_or(MAX_BYTES, |bytes| {
            bytes
                .total
                .saturating_sub(self.external_bytes)
                .saturating_sub(bytes.scoped_external)
        })
    }
    fn key(&self, name: &str) -> Option<&SymbolKey> {
        self.symbols.key(name).or_else(|| {
            let i = self
                .aliases
                .binary_search_by(|row| row.0.as_str().cmp(name))
                .ok()?;
            self.symbols.key(&self.aliases[i].1)
        })
    }
    fn reserve(&self, bytes: usize, at: Span) -> Result<(), Diagnostic> {
        let mut retained = self.bytes.lock().map_err(|_| invalid(at))?;
        let observed = retained.total.saturating_add(bytes);
        if observed > MAX_BYTES {
            return Err(limit("name presentation bytes", MAX_BYTES, observed, at));
        }
        retained.total = observed;
        Ok(())
    }
    fn release(&self, bytes: usize) {
        if let Ok(mut retained) = self.bytes.lock() {
            retained.total = retained.total.saturating_sub(bytes);
        }
    }
    /// Scoped interface storage shares the rendering ceiling while remaining
    /// distinct from presentation-owned strings and lookup records.
    pub(crate) fn reserve_external(&self, bytes: usize, at: Span) -> Result<(), Diagnostic> {
        let mut retained = self.bytes.lock().map_err(|_| invalid(at))?;
        let observed = retained.total.saturating_add(bytes);
        if observed > MAX_BYTES {
            return Err(limit("name presentation bytes", MAX_BYTES, observed, at));
        }
        retained.total = observed;
        retained.scoped_external += bytes;
        Ok(())
    }
    pub(crate) fn release_external(&self, bytes: usize) {
        if let Ok(mut retained) = self.bytes.lock() {
            retained.total = retained
                .total
                .checked_sub(bytes)
                .expect("admitted presentation total");
            retained.scoped_external = retained
                .scoped_external
                .checked_sub(bytes)
                .expect("admitted external storage");
        }
    }
    fn route(&self, index: usize) -> row::Route<'_> {
        let base_imports = self.graph.as_ref().map_or(&[][..], |g| g.imports());
        if index < base_imports.len() {
            row::Route::checked(&base_imports[index])
        } else if !self.row_routes.is_empty() {
            self.row_routes[index].borrowed(&self.owners)
        } else {
            row::Route::checked(
                &self
                    .example_imports
                    .as_ref()
                    .expect("admitted example routes")[index - base_imports.len()],
            )
        }
    }
    fn caller(&self, at: Span) -> Result<&ModuleIdentity, Diagnostic> {
        self.owners
            .snapshot(at.file(), at.revision())
            .ok_or_else(|| invalid(at))?
            .span(at.range())
            .map_err(|_| invalid(at))?;
        self.owners
            .owner(at.file(), at.revision())
            .ok_or_else(|| invalid(at))
    }
    fn prefix<'a>(&'a self, key: &'a SymbolKey, at: Span) -> Result<&'a str, Diagnostic> {
        if self.caller(at)? == &key.module {
            return Ok("");
        }
        let original = PhysicalSourceId {
            file: at.file(),
            revision: at.revision(),
        };
        let start = self.routes.partition_point(|&i| {
            let r = self.route(i);
            (r.physical_source(), r.target()) < (original, &key.module)
        });
        let candidates = self.routes[start..]
            .iter()
            .map(|&i| self.route(i))
            .take_while(|r| r.physical_source() == original && r.target() == &key.module);
        // Only already checked routes participate. The original occurrence
        // selects among aliases for the same canonical target.
        let text = self
            .owners
            .snapshot(at.file(), at.revision())
            .and_then(|source| source.text().get(at.range()))
            .unwrap_or("");
        let preferred = candidates
            .clone()
            .find(|r| crate::package::local::route_matches(text, r.alias()))
            .or_else(|| candidates.into_iter().next());
        Ok(preferred.map_or_else(|| key.module.domain().unwrap_or("Core"), |r| r.alias()))
    }
    fn package<'a>(
        &'a self,
        key: &SymbolKey,
    ) -> Option<(&'a str, Option<&'a rava_source::package_identity::Version>)> {
        let declaration = self.owners.declaration(key)?;
        if matches!(key.module, ModuleIdentity::Standalone { .. }) {
            let generated = self
                .owners
                .example()
                .is_some_and(|example| example.owner() == &key.module);
            return Some((
                if generated {
                    "documentation example"
                } else {
                    "standalone"
                },
                None,
            ));
        }
        let original = PhysicalSourceId::of(declaration.snapshot());
        let graph = self.graph.as_ref()?;
        let physical = graph.source(original)?;
        let node = physical.node()?;
        let manifest = graph
            .discovery()
            .nodes()
            .get(node.number() as usize)?
            .manifest();
        Some(match &manifest.package {
            Some(package) => (package.name.as_str(), Some(&package.version)),
            None => ("application", None),
        })
    }
}

#[derive(Clone, Copy)]
struct PackageLabel<'a>(&'a str, Option<&'a rava_source::package_identity::Version>);
impl fmt::Display for PackageLabel<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)?;
        if let Some(version) = self.1 {
            write!(f, " {version}")?;
        }
        Ok(())
    }
}
struct Row<'a> {
    key: &'a SymbolKey,
    lookup: &'a str,
    base: String,
    label: String,
    package: PackageLabel<'a>,
    digest: Option<&'a str>,
    prefix: usize,
    ambiguous: bool,
}
fn digest(module: &ModuleIdentity) -> Option<&str> {
    match module {
        ModuleIdentity::Local { instance, .. } | ModuleIdentity::Published { instance, .. } => {
            Some(instance)
        }
        ModuleIdentity::Standard { bundle_digest, .. } => Some(bundle_digest),
        ModuleIdentity::Core { catalog_digest } => Some(catalog_digest),
        _ => None,
    }
}
struct Base<'a> {
    prefix: &'a str,
    parts: &'a [String],
}
impl fmt::Display for Base<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.prefix.is_empty() {
            write!(f, "{}.", self.prefix)?;
        }
        for (i, part) in self.parts.iter().enumerate() {
            if i != 0 {
                f.write_char('.')?;
            }
            f.write_str(part)?;
        }
        Ok(())
    }
}
struct LabelText<'a, 'b>(&'a Row<'b>);
impl fmt::Display for LabelText<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let row = self.0;
        f.write_str(&row.base)?;
        if row.ambiguous {
            write!(f, " (from {}", row.package)?;
            if row.prefix != 0 {
                write!(f, ", {})", &row.digest.ok_or(fmt::Error)?[..row.prefix])?;
            } else {
                f.write_char(')')?;
            }
        }
        Ok(())
    }
}
#[derive(Default)]
struct Measure(usize);
impl Write for Measure {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0 = self.0.checked_add(s.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}
fn encoded_len(args: fmt::Arguments<'_>, at: Span) -> Result<usize, Diagnostic> {
    let mut measure = Measure::default();
    measure.write_fmt(args).map_err(|_| invalid(at))?;
    Ok(measure.0)
}

/// One comparison/description batch. All compared nominal keys are admitted
/// together before disambiguated labels are retained.
pub(super) struct Presentation<'a> {
    context: Option<&'a NamePresentation>,
    admitted: Option<&'a RefCell<crate::package::interface::admission::Budget>>,
    at: Span,
    rows: Vec<Row<'a>>,
    temporary: Cell<usize>,
    admitted_temporary: Cell<usize>,
    work: Cell<usize>,
    maximum_work: usize,
    caller_work: Option<&'a Cell<usize>>,
    checking_work: usize,
}
impl Drop for Presentation<'_> {
    fn drop(&mut self) {
        self.rows = Vec::new();
        if let Some(context) = self.context {
            context.release(self.temporary.get());
        }
        if let Some(budget) = self.admitted {
            budget.borrow_mut().release(self.admitted_temporary.get());
        }
    }
}
impl<'a> Presentation<'a> {
    pub(super) fn prepare(
        context: Context<'a>,
        at: Span,
        types: &[&Ty],
        names: &[&str],
    ) -> Result<Self, Diagnostic> {
        Self::prepare_iter(context, at, types.iter().copied(), names.iter().copied())
    }
    pub(super) fn prepare_iter<'b>(
        context: Context<'a>,
        at: Span,
        types: impl Iterator<Item = &'b Ty> + Clone,
        names: impl Iterator<Item = &'b str> + Clone,
    ) -> Result<Self, Diagnostic> {
        Self::prepare_iter_admitted(context, at, types, names, None)
    }
    pub(super) fn prepare_admitted(
        context: Context<'a>,
        at: Span,
        types: &[&Ty],
        names: &[&str],
        budget: &'a RefCell<crate::package::interface::admission::Budget>,
    ) -> Result<Self, Diagnostic> {
        Self::prepare_iter_admitted(
            context,
            at,
            types.iter().copied(),
            names.iter().copied(),
            Some(budget),
        )
    }
    fn prepare_iter_admitted<'b>(
        context: Context<'a>,
        at: Span,
        types: impl Iterator<Item = &'b Ty> + Clone,
        names: impl Iterator<Item = &'b str> + Clone,
        admitted: Option<&'a RefCell<crate::package::interface::admission::Budget>>,
    ) -> Result<Self, Diagnostic> {
        let mut result = Self {
            context: context.names,
            admitted,
            at,
            rows: Vec::new(),
            temporary: Cell::new(0),
            admitted_temporary: Cell::new(0),
            work: Cell::new(0),
            maximum_work: context.maximum_work.unwrap_or(MAX_INFERENCE_WORK),
            caller_work: context.work,
            checking_work: context.checking_work,
        };
        let Some(context) = context.names else {
            return Ok(result);
        };
        context.caller(at)?;
        let mut count = 0usize;
        for ty in types.clone() {
            result.visit(ty, 0, &mut 0, &mut |name| {
                if context.key(name).is_some() {
                    count = count.saturating_add(1);
                }
                Ok(())
            })?;
        }
        for name in names.clone() {
            result.charge(1 + name.len().div_ceil(8))?;
            count = count.saturating_add(1);
        }
        let bytes = count.saturating_mul(size_of::<&SymbolKey>());
        result.temporary(bytes)?;
        let mut keys = Vec::new();
        keys.try_reserve_exact(count).map_err(|_| invalid(at))?;
        result.temporary_extra((keys.capacity() - count) * size_of::<&SymbolKey>())?;
        for ty in types {
            result.visit(ty, 0, &mut 0, &mut |name| {
                if let Some(key) = context.key(name) {
                    keys.push(key);
                }
                Ok(())
            })?;
        }
        for name in names {
            if let Some(key) = context.key(name) {
                keys.push(key);
            }
        }
        let key_work = keys.iter().fold(0usize, |work, key| {
            work.saturating_add(
                8 + key.module.domain().map_or(0, |name| name.len().div_ceil(8))
                    + key
                        .name
                        .iter()
                        .map(|name| name.len().div_ceil(8))
                        .sum::<usize>(),
            )
        });
        result.charge(key_work.saturating_mul(1 + keys.len().max(1).ilog2() as usize))?;
        keys.sort_unstable();
        keys.dedup();
        let row_count = keys.len();
        result.temporary(row_count.saturating_mul(size_of::<Row>()))?;
        result
            .rows
            .try_reserve_exact(row_count)
            .map_err(|_| invalid(at))?;
        result.temporary_extra((result.rows.capacity() - row_count) * size_of::<Row>())?;
        for key in keys {
            let prefix = context.prefix(key, at)?;
            let base_args = Base {
                prefix,
                parts: &key.name,
            };
            let bytes = encoded_len(format_args!("{base_args}"), at)?;
            result.charge(1 + bytes.div_ceil(8))?;
            result.temporary(bytes)?;
            let mut base = String::new();
            base.try_reserve_exact(bytes).map_err(|_| invalid(at))?;
            result.temporary_extra(base.capacity() - bytes)?;
            write!(base, "{base_args}").map_err(|_| invalid(at))?;
            let (package, version) = context.package(key).unwrap_or(("Standard", None));
            result.rows.push(Row {
                key,
                lookup: context.symbols.spelling(key).ok_or_else(|| invalid(at))?,
                base,
                label: String::new(),
                package: PackageLabel(package, version),
                digest: digest(&key.module),
                prefix: 0,
                ambiguous: false,
            });
        }
        let sort_work = result
            .rows
            .iter()
            .fold(0usize, |work, row| {
                work.saturating_add(
                    8 + row.base.len().div_ceil(8) + row.package.0.len().div_ceil(8),
                )
            })
            .saturating_mul(1 + result.rows.len().max(1).ilog2() as usize);
        result.charge(sort_work)?;
        result.rows.sort_unstable_by(|a, b| {
            a.base
                .cmp(&b.base)
                .then(a.package.0.cmp(b.package.0))
                .then(a.package.1.cmp(&b.package.1))
                .then(a.digest.cmp(&b.digest))
                .then(a.key.cmp(b.key))
        });
        let mut start = 0;
        while start < result.rows.len() {
            let mut end = start + 1;
            while end < result.rows.len() && result.rows[end].base == result.rows[start].base {
                end += 1;
            }
            if end - start > 1 {
                for i in start..end {
                    result.rows[i].ambiguous = true;
                    let mut prefix = 0usize;
                    for j in [
                        i.checked_sub(1).filter(|j| *j >= start),
                        (i + 1 < end).then_some(i + 1),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if result.rows[i].package.0 == result.rows[j].package.0
                            && result.rows[i].package.1 == result.rows[j].package.1
                        {
                            let a = result.rows[i].digest.ok_or_else(|| invalid(at))?;
                            let b = result.rows[j].digest.ok_or_else(|| invalid(at))?;
                            if a != b {
                                prefix = prefix.max(12).max(
                                    a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count()
                                        + 1,
                                );
                            }
                        }
                    }
                    result.rows[i].prefix = prefix;
                }
            }
            start = end;
        }
        // Reserve every final label as one batch while base strings and indexes
        // are still live, then commit those strings.
        let bytes = result.rows.iter().try_fold(0usize, |sum, row| {
            encoded_len(format_args!("{}", LabelText(row)), at).map(|n| sum.saturating_add(n))
        })?;
        result.charge(bytes.div_ceil(8))?;
        result.temporary(bytes)?;
        for index in 0..result.rows.len() {
            let bytes = encoded_len(format_args!("{}", LabelText(&result.rows[index])), at)?;
            let mut label = String::new();
            label.try_reserve_exact(bytes).map_err(|_| invalid(at))?;
            result.temporary_extra(label.capacity() - bytes)?;
            write!(label, "{}", LabelText(&result.rows[index])).map_err(|_| invalid(at))?;
            result.rows[index].label = label;
        }
        result.rows.sort_unstable_by(|a, b| a.lookup.cmp(b.lookup));
        Ok(result)
    }
    fn charge(&self, units: usize) -> Result<(), Diagnostic> {
        if self.context.is_none() && self.admitted.is_none() {
            return Ok(());
        }
        let work = self.work.get().saturating_add(units);
        self.work.set(work);
        let observed = if let Some(caller_work) = self.caller_work {
            caller_work.set(caller_work.get().saturating_add(units));
            self.checking_work.saturating_add(caller_work.get())
        } else {
            work
        };
        if observed > self.maximum_work {
            return Err(limit(
                "name presentation work",
                self.maximum_work,
                observed,
                self.at,
            ));
        }
        Ok(())
    }
    fn temporary(&self, bytes: usize) -> Result<(), Diagnostic> {
        if let Some(budget) = self.admitted {
            budget.borrow_mut().reserve(bytes)?;
            self.admitted_temporary
                .set(self.admitted_temporary.get().saturating_add(bytes));
        }
        if let Some(context) = self.context {
            context.reserve(bytes, self.at)?;
            self.temporary
                .set(self.temporary.get().saturating_add(bytes));
        }
        Ok(())
    }
    fn temporary_extra(&self, bytes: usize) -> Result<(), Diagnostic> {
        if let Some(budget) = self.admitted {
            budget.borrow_mut().reserve(bytes)?;
            self.admitted_temporary
                .set(self.admitted_temporary.get().saturating_add(bytes));
        }
        Ok(())
    }
    fn retained(&self, bytes: usize) -> Result<(), Diagnostic> {
        if let Some(budget) = self.admitted {
            budget.borrow_mut().reserve(bytes)?;
        }
        if let Some(context) = self.context {
            context.reserve(bytes, self.at)?;
        }
        Ok(())
    }
    fn retained_extra(&self, bytes: usize) -> Result<(), Diagnostic> {
        if let Some(budget) = self.admitted {
            budget.borrow_mut().reserve(bytes)?;
        }
        Ok(())
    }
    pub(super) fn work(&self) -> usize {
        self.work.get()
    }
    /// Admit a diagnostic's inferred type before the solver copies its tree.
    pub(super) fn resolved_type(&self, solver: &Solver, ty: &Ty) -> Result<Ty, Diagnostic> {
        if self.admitted.is_some() {
            type ResolveFrame<'a> = (
                &'a Solver,
                [&'a Ty; 2],
                [Ty; 2],
                Vec<Ty>,
                Vec<(String, Ty)>,
                String,
                Box<Ty>,
                [usize; 5],
                Result<Ty, Diagnostic>,
            );
            self.temporary(MAX_TYPE_DEPTH * size_of::<ResolveFrame<'_>>())?;
            return self.resolve_admitted(solver, ty, 0, &mut 0);
        }
        let maximum = MAX_BYTES / 8;
        let cost = solver.resolution_cost(ty, maximum).ok_or_else(|| {
            limit(
                "name presentation type storage",
                MAX_BYTES,
                MAX_BYTES + 1,
                self.at,
            )
        })?;
        self.charge(cost)?;
        self.retained(cost.saturating_mul(8))?;
        solver.resolve_checked(ty, self.at)
    }
    fn resolve_admitted(
        &self,
        solver: &Solver,
        ty: &Ty,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<Ty, Diagnostic> {
        self.charge(2)?;
        *nodes += 1;
        if depth >= MAX_TYPE_DEPTH || *nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(if depth >= MAX_TYPE_DEPTH {
                type_diagnostics::limit(
                    "expanded type levels",
                    MAX_TYPE_DEPTH - 1,
                    depth,
                    "R015",
                    self.at,
                )
            } else {
                type_diagnostics::limit(
                    "expanded type nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    *nodes,
                    "R015",
                    self.at,
                )
            });
        }
        Ok(match ty {
            Ty::Var(index) => match solver.retained_variables().get(*index) {
                Some(Some(value)) => self.resolve_admitted(solver, value, depth + 1, nodes)?,
                Some(None) => Ty::Var(*index),
                None => return Err(invalid(self.at)),
            },
            Ty::Named(name, arguments) => {
                let name = self.text(format_args!("{name}"))?;
                let mut values = self.vector(arguments.len())?;
                for argument in arguments {
                    values.push(self.resolve_admitted(solver, argument, depth + 1, nodes)?);
                }
                Ty::Named(name, values)
            }
            Ty::Function(parameters, result, effects) => {
                let mut values = self.vector(parameters.len())?;
                for (label, value) in parameters {
                    let label = self.text(format_args!("{label}"))?;
                    let value = self.resolve_admitted(solver, value, depth + 1, nodes)?;
                    values.push((label, value));
                }
                let result = self.resolve_admitted(solver, result, depth + 1, nodes)?;
                self.retained(size_of::<Ty>())?;
                Ty::Function(values, Box::new(result), *effects)
            }
            // Rigid text is already retained in its original Arc; this clone
            // shares that owner and allocates no text or descendant backing.
            Ty::Rigid { id, name } => Ty::Rigid {
                id: *id,
                name: Arc::clone(name),
            },
            Ty::Int => Ty::Int,
            Ty::Number => Ty::Number,
            Ty::String => Ty::String,
            Ty::Bool => Ty::Bool,
            Ty::Unit => Ty::Unit,
            Ty::Never => Ty::Never,
        })
    }
    pub(super) fn vector<T>(&self, count: usize) -> Result<Vec<T>, Diagnostic> {
        let bytes = count.saturating_mul(size_of::<T>());
        self.charge(count)?;
        self.retained(bytes)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| invalid(self.at))?;
        self.retained_extra((values.capacity() - count) * size_of::<T>())?;
        Ok(values)
    }
    pub(super) fn strings<'b>(
        &self,
        values: impl ExactSizeIterator<Item = &'b str> + Clone,
    ) -> Result<Vec<String>, Diagnostic> {
        let mut result = self.vector(values.len())?;
        for value in values {
            result.push(self.text(format_args!("{value}"))?);
        }
        Ok(result)
    }
    pub(super) fn join<'b>(
        &self,
        values: impl Iterator<Item = &'b str> + Clone,
        separator: &str,
        wrapper: &str,
    ) -> Result<String, Diagnostic> {
        struct TextJoin<'a, I> {
            values: I,
            separator: &'a str,
            wrapper: &'a str,
        }
        impl<'b, I: Iterator<Item = &'b str> + Clone> fmt::Display for TextJoin<'_, I> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for (index, value) in self.values.clone().enumerate() {
                    if index != 0 {
                        f.write_str(self.separator)?;
                    }
                    write!(f, "{}{value}{}", self.wrapper, self.wrapper)?;
                }
                Ok(())
            }
        }
        self.text(format_args!(
            "{}",
            TextJoin {
                values,
                separator,
                wrapper
            }
        ))
    }
    fn visit(
        &self,
        ty: &Ty,
        depth: usize,
        nodes: &mut usize,
        f: &mut impl FnMut(&str) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        *nodes = nodes.saturating_add(1);
        self.charge(1)?;
        if depth >= MAX_TYPE_DEPTH || *nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(limit(
                "displayed type nodes",
                MAX_MATERIALIZED_TYPE_NODES,
                *nodes,
                self.at,
            ));
        }
        match ty {
            Ty::Named(name, args) => {
                let nominal = name.strip_prefix("$Validated:").unwrap_or(name);
                if let Some(context) = self.context {
                    let builtin = crate::standard_intrinsics::carrier_of(name).is_some()
                        || builtin_arity(nominal).is_some()
                        || rava_core::reserved_type_name(nominal);
                    if context.key(nominal).is_none() && !builtin {
                        return Err(invalid(self.at));
                    }
                }
                f(nominal)?;
                for arg in args {
                    self.visit(arg, depth + 1, nodes, f)?;
                }
            }
            Ty::Function(args, result, _) => {
                for (_, arg) in args {
                    self.visit(arg, depth + 1, nodes, f)?;
                }
                self.visit(result, depth + 1, nodes, f)?;
            }
            _ => {}
        }
        Ok(())
    }
    fn label<'b>(&'b self, name: &'b str) -> Result<&'b str, fmt::Error> {
        if let Some(context) = self.context
            && context.key(name).is_some()
        {
            let lookup = context
                .symbols
                .spelling(context.key(name).ok_or(fmt::Error)?)
                .ok_or(fmt::Error)?;
            return self
                .rows
                .binary_search_by(|row| row.lookup.cmp(lookup))
                .ok()
                .map(|i| self.rows[i].label.as_str())
                .ok_or(fmt::Error);
        }
        Ok(name)
    }
    /// Authored source spelling admitted by the caller's exact import route.
    /// Lexical binding collisions are checked by the candidate's scope owner.
    pub(super) fn source_spelling(&self, name: &str) -> Result<Option<String>, Diagnostic> {
        let Some(context) = self.context else {
            return self.text(format_args!("{name}")).map(Some);
        };
        let Some(key) = context.key(name) else {
            // This API receives names from checked candidate inventories. A
            // private linker lookup must have its recorded canonical key.
            if name.starts_with("$rava_link$") || name.starts_with("$init:$rava_link$") {
                return Err(invalid(self.at));
            }
            return self.text(format_args!("{name}")).map(Some);
        };
        let own = context.caller(self.at)? == &key.module;
        let prefix = context.prefix(key, self.at)?;
        if !own {
            let physical = PhysicalSourceId {
                file: self.at.file(),
                revision: self.at.revision(),
            };
            let start = context.routes.partition_point(|&i| {
                let route = context.route(i);
                (route.physical_source(), route.target()) < (physical, &key.module)
            });
            if !context.routes.get(start).is_some_and(|&i| {
                let route = context.route(i);
                route.physical_source() == physical && route.target() == &key.module
            }) {
                return Ok(None);
            }
            let exported = if let (SymbolKind::Case, [owner, _]) = (key.kind, key.name.as_slice()) {
                context
                    .symbols
                    .spelling_for(&key.module, SymbolKind::Variant, owner)
            } else {
                context.symbols.spelling(key)
            };
            if !exported.is_some_and(|name| {
                context
                    .exported
                    .binary_search_by(|entry| entry.as_str().cmp(name))
                    .is_ok()
            }) {
                return Ok(None);
            }
        }
        self.text(format_args!(
            "{}",
            Base {
                prefix,
                parts: &key.name
            }
        ))
        .map(Some)
    }
    /// Premeasure formatted fragments; callers use this for wrappers and copies
    /// that retain projected text in messages, facts or proposed help.
    pub(super) fn text(&self, args: fmt::Arguments<'_>) -> Result<String, Diagnostic> {
        let bytes = encoded_len(args, self.at)?;
        self.charge(bytes.div_ceil(8))?;
        self.retained(bytes)?;
        let mut value = String::new();
        value
            .try_reserve_exact(bytes)
            .map_err(|_| invalid(self.at))?;
        self.retained_extra(value.capacity() - bytes)?;
        value.write_fmt(args).map_err(|_| invalid(self.at))?;
        Ok(value)
    }
    pub(super) fn name(&self, name: &str) -> Result<String, Diagnostic> {
        let label = self.label(name).map_err(|_| invalid(self.at))?;
        self.text(format_args!("{label}"))
    }
    pub(super) fn ty(&self, ty: &Ty) -> Result<String, Diagnostic> {
        if self.context.is_none() && self.admitted.is_none() {
            return Ok(ty.display());
        }
        self.visit(ty, 0, &mut 0, &mut |_| Ok(()))?;
        self.text(format_args!(
            "{}",
            TypeText {
                names: self,
                ty,
                actuals: &[]
            }
        ))
    }
    /// Exact pre-rendered caller actuals replace only their original rigid IDs.
    /// The caller admits this inventory and its finite source traversal before
    /// formatting; nominal labels continue through this presentation's authority.
    pub(super) fn affine_type(
        &self,
        ty: &Ty,
        actuals: &[(usize, &str, bool)],
    ) -> Result<String, Diagnostic> {
        self.visit(ty, 0, &mut 0, &mut |_| Ok(()))?;
        self.text(format_args!(
            "{}",
            TypeText {
                names: self,
                ty,
                actuals
            }
        ))
    }
    /// One fallible output for the bounded editor-binding visitor, including
    /// its legacy branch. The caller admits the typed walk before preparation.
    pub(super) fn bounded_editor_type(
        &self,
        ty: &Ty,
        work: &Cell<usize>,
        maximum_work: usize,
        maximum_bytes: usize,
    ) -> Result<String, Diagnostic> {
        let value = TypeText {
            names: self,
            ty,
            actuals: &[],
        };
        let bytes = encoded_len(format_args!("{value}"), self.at)?;
        let maximum_bytes = maximum_bytes.min(MAX_BYTES);
        if bytes > maximum_bytes {
            return Err(limit(
                "editor inferred type bytes",
                maximum_bytes,
                bytes,
                self.at,
            ));
        }
        let observed = work.get().saturating_add(bytes.div_ceil(8));
        if observed > maximum_work {
            return Err(limit(
                "editor inferred type work",
                maximum_work,
                observed,
                self.at,
            ));
        }
        work.set(observed);
        self.retained(bytes)?;
        let mut output = String::new();
        output
            .try_reserve_exact(bytes)
            .map_err(|_| invalid(self.at))?;
        self.retained_extra(output.capacity() - bytes)?;
        write!(output, "{value}").map_err(|_| invalid(self.at))?;
        Ok(output)
    }
    pub(super) fn function_type(
        &self,
        parameters: &[(String, Ty)],
        result: &Ty,
        effects: u16,
    ) -> Result<String, Diagnostic> {
        for ty in parameters
            .iter()
            .map(|(_, ty)| ty)
            .chain(std::iter::once(result))
        {
            self.visit(ty, 0, &mut 0, &mut |_| Ok(()))?;
        }
        self.text(format_args!(
            "{}",
            FunctionTypeText {
                names: self,
                parameters,
                result,
                effects,
                actuals: &[],
            }
        ))
    }
    pub(super) fn signature(&self, signature: &Signature) -> Result<String, Diagnostic> {
        struct DisplaySignature<'a, 'b>(&'a Presentation<'b>, &'a Signature);
        impl fmt::Display for DisplaySignature<'_, '_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let (names, signature) = (self.0, self.1);
                write!(f, "{}(", names.label(&signature.origins.name)?)?;
                for (i, (label, ty)) in signature.parameters.iter().enumerate() {
                    if i != 0 {
                        f.write_str(", ")?;
                    }
                    write!(
                        f,
                        "{label}: {}",
                        TypeText {
                            names,
                            ty,
                            actuals: &[]
                        }
                    )?;
                }
                write!(
                    f,
                    ") ret {}",
                    TypeText {
                        names,
                        ty: &signature.result,
                        actuals: &[],
                    }
                )?;
                if signature.effects != 0 {
                    f.write_str(" requires [")?;
                    let mut separator = "";
                    for (i, effect) in rava_core::EFFECT_NAMES.iter().enumerate() {
                        if signature.effects & (1 << i) != 0 {
                            write!(f, "{separator}{effect}")?;
                            separator = ", ";
                        }
                    }
                    f.write_char(']')?;
                }
                Ok(())
            }
        }
        for ty in signature
            .parameters
            .iter()
            .map(|(_, ty)| ty)
            .chain(std::iter::once(&signature.result))
        {
            self.visit(ty, 0, &mut 0, &mut |_| Ok(()))?;
        }
        self.text(format_args!("{}", DisplaySignature(self, signature)))
    }
    pub(super) fn finish(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        let Some(context) = self.context else {
            return diagnostic;
        };
        let count = self
            .rows
            .iter()
            .filter(|row| row.ambiguous && context.owners.declaration(row.key).is_some())
            .count();
        if count != 0 {
            let mut labels = match self.vector(diagnostic.labels.len().saturating_add(count)) {
                Ok(labels) => labels,
                Err(error) => return error,
            };
            labels.append(&mut diagnostic.labels);
            diagnostic.labels = labels;
        }
        for row in self.rows.iter().filter(|row| row.ambiguous) {
            if let Some(declaration) = context.owners.declaration(row.key) {
                let message = match self.text(format_args!(
                    "{} belongs to {} (instance {}).",
                    row.label,
                    row.package,
                    row.digest.unwrap_or("core")
                )) {
                    Ok(message) => message,
                    Err(error) => return error,
                };
                diagnostic.labels.push(rava_source::Label {
                    span: declaration.declaration_span(),
                    message,
                    primary: false,
                });
            }
        }
        diagnostic
    }
}

struct TypeText<'a, 'b> {
    names: &'a Presentation<'b>,
    ty: &'a Ty,
    actuals: &'a [(usize, &'a str, bool)],
}
impl fmt::Display for TypeText<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let nested = |ty| Self {
            names: self.names,
            ty,
            actuals: self.actuals,
        };
        let argument = |ty| Argument {
            names: self.names,
            ty,
            actuals: self.actuals,
        };
        match self.ty {
            Ty::Int => f.write_str("Int"),
            Ty::Number => f.write_str("Number"),
            Ty::String => f.write_str("String"),
            Ty::Bool => f.write_str("Bool"),
            Ty::Unit => f.write_str("Unit"),
            Ty::Never => f.write_str("Never"),
            Ty::Var(_) => f.write_str("an unresolved type"),
            Ty::Rigid { id, name } => f.write_str(
                self.actuals
                    .iter()
                    .find(|(actual, _, _)| actual == id)
                    .map_or(name.as_ref(), |(_, text, _)| *text),
            ),
            Ty::Named(name, args) if name.starts_with("$Validated:") => write!(
                f,
                "Validated of ({}) by {}",
                nested(args.first().ok_or(fmt::Error)?),
                self.names
                    .label(name.strip_prefix("$Validated:").ok_or(fmt::Error)?)?
            ),
            Ty::Named(name, args) if args.is_empty() => f.write_str(
                if let Some(carrier) = crate::standard_intrinsics::carrier_of(name) {
                    carrier.alias
                } else {
                    self.names.label(name)?
                },
            ),
            Ty::Named(name, args) if name == "Outcome" => write!(
                f,
                "Outcome of {} because {}",
                argument(&args[0]),
                argument(&args[1])
            ),
            Ty::Named(name, args) if name == "Pair" => write!(
                f,
                "Pair of {} and {}",
                argument(&args[0]),
                argument(&args[1])
            ),
            Ty::Named(name, args) if name == "Dictionary" => write!(
                f,
                "Dictionary of {} to {}",
                argument(&args[0]),
                argument(&args[1])
            ),
            Ty::Named(name, args)
                if matches!(name.as_str(), "List" | "Option" | "Set") && args.len() == 1 =>
            {
                write!(f, "{name} of {}", argument(&args[0]))
            }
            Ty::Named(name, args) => {
                write!(f, "{} of (", self.names.label(name)?)?;
                for (i, arg) in args.iter().enumerate() {
                    if i != 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{}", nested(arg))?;
                }
                f.write_char(')')
            }
            Ty::Function(parameters, result, effects) => FunctionTypeText {
                names: self.names,
                parameters,
                result,
                effects: *effects,
                actuals: self.actuals,
            }
            .fmt(f),
        }
    }
}
struct FunctionTypeText<'a, 'b> {
    names: &'a Presentation<'b>,
    parameters: &'a [(String, Ty)],
    result: &'a Ty,
    effects: u16,
    actuals: &'a [(usize, &'a str, bool)],
}
impl fmt::Display for FunctionTypeText<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Function (")?;
        for (index, (label, ty)) in self.parameters.iter().enumerate() {
            if index != 0 {
                f.write_str(", ")?;
            }
            write!(
                f,
                "{label} of {}",
                TypeText {
                    names: self.names,
                    ty,
                    actuals: self.actuals,
                }
            )?;
        }
        write!(
            f,
            ") ret ({}) requires [",
            TypeText {
                names: self.names,
                ty: self.result,
                actuals: self.actuals,
            }
        )?;
        let mut separator = "";
        for (index, effect) in rava_core::EFFECT_NAMES.iter().enumerate() {
            if self.effects & (1 << index) != 0 {
                write!(f, "{separator}{effect}")?;
                separator = ", ";
            }
        }
        f.write_char(']')
    }
}
struct Argument<'a, 'b> {
    names: &'a Presentation<'b>,
    ty: &'a Ty,
    actuals: &'a [(usize, &'a str, bool)],
}
impl fmt::Display for Argument<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parens = matches!(self.ty, Ty::Named(_, args) if !args.is_empty())
            || matches!(self.ty, Ty::Function(..))
            || matches!(self.ty, Ty::Rigid { id, .. } if self.actuals.iter()
                .any(|(actual, _, compound)| actual == id && *compound));
        if parens {
            f.write_char('(')?;
        }
        write!(
            f,
            "{}",
            TypeText {
                names: self.names,
                ty: self.ty,
                actuals: self.actuals,
            }
        )?;
        if parens {
            f.write_char(')')?;
        }
        Ok(())
    }
}

macro_rules! rendered {
    ($value:expr) => {
        match $value {
            Ok(value) => value,
            Err(error) => return error,
        }
    };
}
pub(super) use rendered;

impl Checker<'_> {
    pub(super) fn presentation_context(&self) -> Context<'_> {
        self.solver.presentation_context()
    }
    pub(super) fn presentation(
        &self,
        at: Span,
        types: &[&Ty],
        names: &[&str],
    ) -> Result<Presentation<'_>, Diagnostic> {
        Presentation::prepare(self.presentation_context(), at, types, names)
    }
    pub(super) fn display_type(&self, ty: &Ty, at: Span) -> Result<String, Diagnostic> {
        self.presentation(at, &[ty], &[])?.ty(ty)
    }
}

#[cfg(test)]
mod tests;
