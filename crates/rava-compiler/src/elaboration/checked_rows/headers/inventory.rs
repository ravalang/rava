//! Borrowed, complete declaration names from one completed dependency contract.
use super::super::*;
use crate::package::local::LinkedSymbols;
use rava_core::source_ownership::{CheckedSourceModule, SourceOwnershipTable};
use rava_source::{
    SourceSnapshot,
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
    package_identity::Digest,
};
use std::cmp::Ordering;

pub(crate) struct CommonHeaderInventory<'a> {
    shared: SharedHeaderInventory<'a>,
}
pub(crate) struct StandardHeaderInventory<'a> {
    shared: SharedHeaderInventory<'a>,
}
#[derive(Clone, Copy)]
enum HeaderOwner<'a> {
    Local(&'a Digest),
    Standard(&'a crate::package::local::all_rows::standard::StandardPlan<'a, 'a>),
}
impl HeaderOwner<'_> {
    fn owns(self, owner: &ModuleIdentity) -> bool {
        match self {
            Self::Local(instance) => own(owner, instance),
            Self::Standard(plan) => plan.sources().iter().any(|source| source.owner == owner),
        }
    }
    fn owns_with_work(
        self,
        owner: &ModuleIdentity,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        charge(2)?;
        match self {
            Self::Local(instance) => match owner {
                ModuleIdentity::Local {
                    instance: actual, ..
                } => Ok(
                    LinkedSymbols::compare_text_with_work(actual, instance.as_str(), charge)?
                        == Ordering::Equal,
                ),
                _ => Ok(false),
            },
            Self::Standard(plan) => {
                for source in plan.sources() {
                    charge(3)?;
                    if LinkedSymbols::compare_owner_with_work(source.owner, owner, charge)?
                        == Ordering::Equal
                    {
                        return Ok(true);
                    }
                }
                charge(1)?;
                Ok(false)
            }
        }
    }
}

// These borrowed cursors, callbacks and result carriers coexist with the
// comparison/Core query frames. PreparedImports holds this receipt throughout
// all header queries; standalone callers admit it beside their exact owners.
type QueryWorkspace<'a> = (
    HeaderOwner<'a>,
    &'a ModuleIdentity,
    &'a SymbolKey,
    &'a SharedHeaderInventory<'a>,
    std::slice::Iter<'a, CommonSource<'a>>,
    std::slice::Iter<'a, CommonSource<'a>>,
    Option<&'a CommonSource<'a>>,
    Option<&'a CommonHeaderRef<'a>>,
    CheckedSourceModule<'a>,
    Option<CheckedSourceModule<'a>>,
    Result<Option<&'a CommonHeaderRef<'a>>, Diagnostic>,
    Result<CheckedSourceModule<'a>, Diagnostic>,
    Result<(), Diagnostic>,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Ordering,
    [usize; 8],
);
pub(super) fn query_work_metadata_bytes() -> usize {
    size_of::<QueryWorkspace<'static>>()
        + size_of::<Result<super::projection::AdmittedHeader<'static>, Diagnostic>>()
        + LinkedSymbols::query_work_metadata_bytes()
        + SourceOwnershipTable::query_work_metadata_bytes::<Diagnostic>()
}
pub(super) struct SharedHeaderInventory<'a> {
    owner: HeaderOwner<'a>,
    entries: Vec<CommonHeaderRef<'a>>,
    pub(super) _view: CheckedRowView<'a, 'static>,
    originals: &'a [CommonSource<'a>],
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
pub(crate) struct CommonHeaderRef<'a> {
    key: &'a SymbolKey,
    public: bool,
    span: Span,
    name_span: Span,
    cases: &'a [(String, Option<Ty>, Span)],
    pub(super) internal_name: &'a str,
    pub(super) initializer: Option<usize>,
    pub(super) noun: Option<&'a super::CheckedNoun>,
    pub(super) members: Option<&'a super::CheckedMembersHeader>,
}
struct Original<'a> {
    owner: &'a ModuleIdentity,
    source: &'a SourceSnapshot,
    kind: SymbolKind,
    name: &'a str,
    name_span: Span,
    span: Option<Span>,
    public: bool,
    cases: &'a [ast::VariantCase],
}
fn invalid(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("common checked header", detail, at)
}
fn own(owner: &ModuleIdentity, instance: &Digest) -> bool {
    matches!(owner, ModuleIdentity::Local { instance: actual, .. } if actual == instance.as_str())
}
fn top_level(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Record
            | SymbolKind::Variant
            | SymbolKind::Alias
            | SymbolKind::Function
            | SymbolKind::Constant
            | SymbolKind::Rule
            | SymbolKind::Noun
            | SymbolKind::Members
    )
}
impl<'a> SharedHeaderInventory<'a> {
    fn new(
        summary: &'a CheckedRowSummary<'_>,
        owner: HeaderOwner<'a>,
        retained: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        if let HeaderOwner::Standard(plan) = owner {
            plan.validate(at)?;
            if summary._authorities.originals.len() != plan.sources().len()
                || summary.common().modules().len() != plan.sources().len()
                || summary
                    ._authorities
                    .originals
                    .iter()
                    .zip(plan.sources())
                    .any(|(actual, expected)| {
                        !std::ptr::eq(actual.owner, expected.owner)
                            || !std::ptr::eq(actual.source, expected.source)
                            || actual.source.file() != expected.source.file()
                            || actual.source.revision() != expected.source.revision()
                            || actual.source.name() != expected.source.name()
                            || !std::ptr::eq(actual.source.text(), expected.source.text())
                            || !std::ptr::eq(actual.declarations, expected.declarations)
                    })
            {
                return Err(invalid(
                    "Standard headers need the exact complete checked Standard owner.",
                    at,
                ));
            }
        }
        Self::collect(summary, owner, retained, at)
    }
    fn collect(
        summary: &'a CheckedRowSummary<'_>,
        owner: HeaderOwner<'a>,
        retained: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        let checker = summary.view().checker();
        let calls = &checker.standard_intrinsics;
        let owners = calls.source_ownership()?.ok_or_else(|| {
            invalid(
                "Checked headers need their original declaration owners.",
                at,
            )
        })?;
        let mut budget = Budget::package(MAXIMUM, at, "common header metadata bytes");
        budget.reserve(retained)?;
        budget.reserve(size_of::<Self>())?;
        let candidates = || {
            calls
                .declarations
                .iter()
                .map(|(name, origin)| (name.as_str(), origin))
                .chain(
                    calls
                        .symbols
                        .iter()
                        .map(|((_, name), origin)| (name.as_str(), origin)),
                )
                .filter(|(_, origin)| owner.owns(&origin.key.module) && top_level(origin.key.kind))
        };
        let mut entries = budget.vector(candidates().count())?;
        let scratch = budget.used();
        budget.reserve(4 * size_of::<Vec<Original<'_>>>())?;
        let mut count = 0usize;
        for source in summary
            ._authorities
            .originals
            .iter()
            .filter(|s| owner.owns(s.owner))
        {
            visit_originals(source, |_| {
                count = count.saturating_add(1);
            });
        }
        let mut originals = budget.vector(count)?;
        for source in summary
            ._authorities
            .originals
            .iter()
            .filter(|s| owner.owns(s.owner))
        {
            visit_originals(source, |original| originals.push(original));
        }
        originals
            .sort_unstable_by(|a, b| (a.owner, a.kind, a.name).cmp(&(b.owner, b.kind, b.name)));
        if originals.len() != candidates().count()
            || originals
                .windows(2)
                .any(|p| (p[0].owner, p[0].kind, p[0].name) == (p[1].owner, p[1].kind, p[1].name))
        {
            return Err(invalid(
                "Checked headers must retain every original top-level declaration exactly once.",
                at,
            ));
        }
        for source in summary
            ._authorities
            .originals
            .iter()
            .filter(|s| owner.owns(s.owner))
        {
            for public in &source.declarations.public {
                let Some((category, name)) = public.split_once(':') else {
                    continue;
                };
                let kinds: &[SymbolKind] = match category {
                    "type" => &[SymbolKind::Record, SymbolKind::Variant, SymbolKind::Alias],
                    "value" => &[SymbolKind::Function, SymbolKind::Constant],
                    "rule" => &[SymbolKind::Rule],
                    "noun" => &[SymbolKind::Noun],
                    "members" => &[SymbolKind::Members],
                    _ => &[],
                };
                for &kind in kinds {
                    if let Ok(i) = originals.binary_search_by(|o| {
                        (o.owner, o.kind, o.name).cmp(&(source.owner, kind, name))
                    }) {
                        originals[i].public = true;
                    }
                }
            }
        }
        let mut nouns = budget.vector(checker.checked_headers.nouns.len())?;
        nouns.extend(
            checker
                .checked_headers
                .nouns
                .iter()
                .map(|((file, name), h)| ((*file, name.as_str()), h)),
        );
        let mut members = budget.vector(checker.checked_headers.members.len())?;
        members.extend(
            checker
                .checked_headers
                .members
                .iter()
                .map(|((file, name), h)| ((*file, name.as_str()), h)),
        );
        let mut initializers = budget.vector(calls.initializer_origins.len())?;
        for (name, origin) in &calls.initializer_origins {
            let ordinal = checker.names.get(name).copied().ok_or_else(|| {
                invalid(
                    "A checked constant needs its retained initializer slot.",
                    at,
                )
            })?;
            initializers.push((&origin.key, ordinal));
        }
        initializers.sort_unstable_by(|a, b| a.0.cmp(b.0));
        if initializers.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(invalid(
                "A constant needs one original initializer slot.",
                at,
            ));
        }
        for (name, origin) in candidates() {
            let key = &origin.key;
            let [authored] = key.name.as_slice() else {
                return Err(invalid(
                    "A top-level header needs its complete authored name.",
                    at,
                ));
            };
            let original = originals
                .binary_search_by(|o| {
                    (o.owner, o.kind, o.name).cmp(&(&key.module, key.kind, authored.as_str()))
                })
                .ok()
                .map(|i| &originals[i])
                .ok_or_else(|| {
                    invalid(
                        "The checked header needs its exact original kind and name.",
                        at,
                    )
                })?;
            let declaration = owners.declaration(key).ok_or_else(|| {
                invalid(
                    "The checked header needs its original declaration.",
                    original.name_span,
                )
            })?;
            let span = declaration.declaration_span();
            if declaration.snapshot().file() != original.source.file()
                || declaration.snapshot().revision() != original.source.revision()
                || !std::ptr::eq(declaration.snapshot().text(), original.source.text())
                || original.span.is_some_and(|expected| expected != span)
                || span.file() != original.name_span.file()
                || span.revision() != original.name_span.revision()
                || span.range().start > original.name_span.range().start
                || span.range().end < original.name_span.range().end
                || origin.public != original.public
            {
                return Err(invalid(
                    "The header must retain its original declaration, visibility and source bytes.",
                    original.name_span,
                ));
            }
            let mut noun = None;
            let mut member_header = None;
            let cases = match key.kind {
                SymbolKind::Record | SymbolKind::Variant => {
                    let concept = checker.concepts.get(name).ok_or_else(|| {
                        invalid(
                            "The nominal header needs its complete checked concept.",
                            span,
                        )
                    })?;
                    if &concept.declaration != key || concept.declaration_span != span {
                        return Err(invalid(
                            "The checked concept must retain this exact original nominal.",
                            span,
                        ));
                    }
                    match (&concept.members, key.kind) {
                        (concepts::CheckedMembers::Record(_), SymbolKind::Record) => &[][..],
                        (concepts::CheckedMembers::Variant(cases), SymbolKind::Variant) => {
                            if cases.len() != original.cases.len()
                                || cases.iter().zip(original.cases).any(
                                    |((name, _, span), source)| {
                                        name != &source.name || span != &source.span
                                    },
                                )
                            {
                                return Err(invalid(
                                    "Variant cases must retain their complete original names, order and spans.",
                                    span,
                                ));
                            }
                            cases.as_slice()
                        }
                        _ => {
                            return Err(invalid(
                                "The checked nominal layout must match its declaration kind.",
                                span,
                            ));
                        }
                    }
                }
                SymbolKind::Alias => {
                    if !checker.checked_headers.aliases.contains_key(name) {
                        return Err(invalid(
                            "The alias needs its successful checked type.",
                            span,
                        ));
                    }
                    &[][..]
                }
                SymbolKind::Noun => {
                    let header = nouns
                        .binary_search_by(|(key, _)| key.cmp(&(span.file(), authored.as_str())))
                        .ok()
                        .map(|i| nouns[i].1);
                    if header.is_none_or(|h| {
                        h.declaration_span != span || h.name_span != original.name_span
                    }) {
                        return Err(invalid(
                            "The noun needs its exact successful checked header.",
                            span,
                        ));
                    }
                    noun = header;
                    &[][..]
                }
                SymbolKind::Members => {
                    let header = members
                        .binary_search_by(|(key, _)| key.cmp(&(span.file(), authored.as_str())))
                        .ok()
                        .map(|i| members[i].1);
                    if header.is_none_or(|h| {
                        h.declaration_span != span || h.name_span != original.name_span
                    }) {
                        return Err(invalid(
                            "The members phrase needs its exact successful checked header.",
                            span,
                        ));
                    }
                    member_header = header;
                    &[][..]
                }
                _ => &[][..],
            };
            entries.push(CommonHeaderRef {
                key,
                public: origin.public,
                span,
                name_span: original.name_span,
                cases,
                internal_name: name,
                initializer: if key.kind == SymbolKind::Constant {
                    Some(
                        initializers
                            .binary_search_by(|(key, _)| key.cmp(&&origin.key))
                            .ok()
                            .map(|i| initializers[i].1)
                            .ok_or_else(|| {
                                invalid("A constant needs its exact checked initializer.", span)
                            })?,
                    )
                } else {
                    None
                },
                noun,
                members: member_header,
            });
        }
        entries.sort_unstable_by(|a, b| a.key.cmp(b.key));
        if entries.windows(2).any(|p| p[0].key == p[1].key) {
            return Err(invalid(
                "Each original declaration needs one checked header.",
                at,
            ));
        }
        drop(initializers);
        drop(members);
        drop(nouns);
        drop(originals);
        budget.release(budget.used() - scratch);
        Ok(Self {
            owner,
            entries,
            _view: summary.view(),
            originals: summary._authorities.originals,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
    /// Borrows the completed representative independently of this temporary index.
    pub(crate) fn source_module(
        &self,
        owner: &ModuleIdentity,
        at: Span,
    ) -> Result<rava_core::source_ownership::CheckedSourceModule<'a>, Diagnostic> {
        if !self.owner.owns(owner) {
            return Err(invalid(
                "The header source module must belong to this completed instance.",
                at,
            ));
        }
        let mut originals = self.originals.iter().filter(|source| source.owner == owner);
        let original = originals.next().ok_or_else(|| {
            invalid(
                "The header source module needs its retained original source.",
                at,
            )
        })?;
        if originals.next().is_some() {
            return Err(invalid(
                "The header source module needs one canonical original representative.",
                at,
            ));
        }
        let module = self
            ._view
            .checker()
            .standard_intrinsics
            .source_ownership()?
            .and_then(|table| table.module(owner))
            .ok_or_else(|| {
                invalid(
                    "The header source module needs its admitted original ownership.",
                    at,
                )
            })?;
        if module.snapshot().name() != original.source.name()
            || module.snapshot().file() != original.source.file()
            || module.snapshot().revision() != original.source.revision()
            || !std::ptr::eq(module.snapshot().text(), original.source.text())
        {
            return Err(invalid(
                "The header source module must share its exact original snapshot and bytes.",
                at,
            ));
        }
        // The immutable table admitted the digest against these same original bytes.
        Ok(module)
    }
    /// The caller admits `query_work_metadata_bytes` before this exact search.
    pub(crate) fn source_module_with_work(
        &self,
        owner: &ModuleIdentity,
        at: Span,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<CheckedSourceModule<'a>, Diagnostic> {
        charge(1)?;
        if !self.owner.owns_with_work(owner, charge)? {
            return Err(invalid(
                "The header source module must belong to this completed instance.",
                at,
            ));
        }
        charge(2)?;
        let mut original = None;
        for source in self.originals {
            charge(3)?;
            if LinkedSymbols::compare_owner_with_work(source.owner, owner, charge)?
                == Ordering::Equal
            {
                charge(2)?;
                if original.is_some() {
                    return Err(invalid(
                        "The header source module needs one canonical original representative.",
                        at,
                    ));
                }
                original = Some(source);
            }
        }
        charge(1)?;
        let original = original.ok_or_else(|| {
            invalid(
                "The header source module needs its retained original source.",
                at,
            )
        })?;
        charge(3)?;
        let table = self
            ._view
            .checker()
            .standard_intrinsics
            .source_ownership()?
            .ok_or_else(|| {
                invalid(
                    "The header source module needs its admitted original ownership.",
                    at,
                )
            })?;
        let module = table.module_with_work(owner, charge)?.ok_or_else(|| {
            invalid(
                "The header source module needs its admitted original ownership.",
                at,
            )
        })?;
        if LinkedSymbols::compare_text_with_work(
            module.snapshot().name(),
            original.source.name(),
            charge,
        )? != Ordering::Equal
        {
            return Err(invalid(
                "The header source module must share its exact original snapshot and bytes.",
                at,
            ));
        }
        charge(6)?;
        if module.snapshot().file() != original.source.file()
            || module.snapshot().revision() != original.source.revision()
            || !std::ptr::eq(module.snapshot().text(), original.source.text())
        {
            return Err(invalid(
                "The header source module must share its exact original snapshot and bytes.",
                at,
            ));
        }
        Ok(module)
    }
    pub(crate) fn declarations(&self) -> &[CommonHeaderRef<'a>] {
        &self.entries
    }
    #[cfg(test)]
    pub(crate) fn get(&self, key: &SymbolKey) -> Option<&CommonHeaderRef<'a>> {
        self.entries
            .binary_search_by(|entry| entry.key.cmp(key))
            .ok()
            .map(|i| &self.entries[i])
    }
    pub(crate) fn get_with_work(
        &self,
        key: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&CommonHeaderRef<'a>>, Diagnostic> {
        charge(2)?;
        let (mut start, mut end) = (0, self.entries.len());
        while start < end {
            charge(5)?;
            let middle = start + (end - start) / 2;
            let actual = self.entries[middle].key;
            charge(1)?;
            if std::ptr::eq(actual, key) {
                return Ok(Some(&self.entries[middle]));
            }
            match LinkedSymbols::compare_key_with_work(actual, key, charge)? {
                std::cmp::Ordering::Less => start = middle + 1,
                std::cmp::Ordering::Greater => end = middle,
                std::cmp::Ordering::Equal => return Ok(Some(&self.entries[middle])),
            }
        }
        Ok(None)
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
impl<'a> CommonHeaderInventory<'a> {
    #[cfg(test)]
    pub(crate) fn get(&self, key: &SymbolKey) -> Option<&CommonHeaderRef<'a>> {
        self.shared.get(key)
    }
    #[cfg(test)]
    pub(crate) fn get_with_work(
        &self,
        key: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&CommonHeaderRef<'a>>, Diagnostic> {
        self.shared.get_with_work(key, charge)
    }
    pub(in crate::elaboration::checked_rows) fn new(
        summary: &'a CheckedRowSummary<'_>,
        instance: &'a Digest,
        retained: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        Ok(Self {
            shared: SharedHeaderInventory::new(
                summary,
                HeaderOwner::Local(instance),
                retained,
                at,
            )?,
        })
    }
    pub(crate) fn instance(&self) -> &'a Digest {
        let HeaderOwner::Local(instance) = self.shared.owner else {
            unreachable!("Local header wrapper")
        };
        instance
    }
}
impl<'a> StandardHeaderInventory<'a> {
    #[cfg(test)]
    pub(crate) fn get(&self, key: &SymbolKey) -> Option<&CommonHeaderRef<'a>> {
        self.shared.get(key)
    }
    pub(crate) fn get_with_work(
        &self,
        key: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&CommonHeaderRef<'a>>, Diagnostic> {
        self.shared.get_with_work(key, charge)
    }
    #[cfg(test)]
    pub(crate) fn source_module(
        &self,
        owner: &ModuleIdentity,
        at: Span,
    ) -> Result<CheckedSourceModule<'a>, Diagnostic> {
        self.shared.source_module(owner, at)
    }
    pub(crate) fn source_module_with_work(
        &self,
        owner: &ModuleIdentity,
        at: Span,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<CheckedSourceModule<'a>, Diagnostic> {
        self.shared.source_module_with_work(owner, at, charge)
    }
    pub(in crate::elaboration::checked_rows) fn new(
        summary: &'a CheckedRowSummary<'_>,
        plan: &'a crate::package::local::all_rows::standard::StandardPlan<'a, 'a>,
        retained: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        Ok(Self {
            shared: SharedHeaderInventory::new(summary, HeaderOwner::Standard(plan), retained, at)?,
        })
    }
    /// Select real Standard originals from the ordinary App-plus-Standard check.
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows) fn ordinary_for_test(
        summary: &'a CheckedRowSummary<'_>,
        plan: &'a crate::package::local::all_rows::standard::StandardPlan<'a, 'a>,
        retained: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        Ok(Self {
            shared: SharedHeaderInventory::collect(
                summary,
                HeaderOwner::Standard(plan),
                retained,
                at,
            )?,
        })
    }
}
impl<'a> CommonHeaderInventory<'a> {
    pub(crate) fn source_module(
        &self,
        owner: &ModuleIdentity,
        at: Span,
    ) -> Result<CheckedSourceModule<'a>, Diagnostic> {
        self.shared.source_module(owner, at)
    }
}
macro_rules! inventory_access {
    ($name:ident) => {
        impl<'a> $name<'a> {
            #[cfg(test)]
            pub(super) fn assert_charged_query_oracles(&self, at: Span, retained: usize) {
                tests::assert_charged_query_oracles(&self.shared, at, retained);
            }
            pub(crate) fn declarations(&self) -> &[CommonHeaderRef<'a>] {
                self.shared.declarations()
            }
            #[cfg(test)]
            pub(in crate::elaboration) fn project(
                &self,
                key: &SymbolKey,
                at: Span,
                retained_metadata: usize,
            ) -> Result<super::projection::AdmittedHeader<'a>, Diagnostic> {
                self.shared.project(key, at, retained_metadata)
            }
            pub(in crate::elaboration) fn project_with_work(
                &self,
                key: &SymbolKey,
                at: Span,
                retained_metadata: usize,
                charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
            ) -> Result<super::projection::AdmittedHeader<'a>, Diagnostic> {
                self.shared
                    .project_with_work(key, at, retained_metadata, charge)
            }
            pub(crate) fn metadata_bytes(&self) -> usize {
                self.shared.metadata_bytes()
            }
            pub(crate) fn peak_metadata_bytes(&self) -> usize {
                self.shared.peak_metadata_bytes()
            }
        }
    };
}
inventory_access!(CommonHeaderInventory);
inventory_access!(StandardHeaderInventory);

impl<'a> CommonHeaderRef<'a> {
    pub(crate) fn key(&self) -> &'a SymbolKey {
        self.key
    }
    pub(crate) fn public(&self) -> bool {
        self.public
    }
    pub(crate) fn declaration_span(&self) -> Span {
        self.span
    }
    pub(crate) fn name_span(&self) -> Span {
        self.name_span
    }
    pub(crate) fn cases(&self) -> impl Iterator<Item = (&'a str, Span)> + use<'a> {
        self.cases
            .iter()
            .map(|(name, _, span)| (name.as_str(), *span))
    }
}

fn visit_originals<'a>(source: &'a CommonSource<'_>, mut visit: impl FnMut(Original<'a>)) {
    let m = source.declarations;
    let mut add = |kind, name: &'a str, name_span, span, _category: &str, cases| {
        visit(Original {
            owner: source.owner,
            source: source.source,
            kind,
            name,
            name_span,
            span,
            public: false,
            cases,
        });
    };
    for d in &m.records {
        add(
            SymbolKind::Record,
            &d.name,
            d.name_span,
            Some(d.span),
            "type",
            &[],
        );
    }
    for d in &m.variants {
        add(
            SymbolKind::Variant,
            &d.name,
            d.name_span,
            Some(d.span),
            "type",
            &d.cases,
        );
    }
    for d in &m.aliases {
        add(SymbolKind::Alias, &d.name, d.name_span, None, "type", &[]);
    }
    for d in &m.functions {
        add(
            SymbolKind::Function,
            &d.name,
            d.name_span,
            Some(d.span),
            "value",
            &[],
        );
    }
    for d in &m.rules {
        add(
            SymbolKind::Rule,
            &d.name,
            d.name_span,
            Some(d.span),
            "rule",
            &[],
        );
    }
    for d in &m.nouns {
        add(
            SymbolKind::Noun,
            &d.name,
            d.name_span,
            Some(d.span),
            "noun",
            &[],
        );
    }
    for d in &m.members {
        add(
            SymbolKind::Members,
            &d.name,
            d.name_span,
            Some(d.span),
            "members",
            &[],
        );
    }
    for d in &m.constants {
        if let ast::Statement::Let { name, span, .. } = d {
            add(SymbolKind::Constant, name, *span, None, "value", &[]);
        }
    }
}

#[cfg(test)]
mod tests;
