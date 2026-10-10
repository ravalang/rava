//! Local and Standard body indexes share exact original-declaration validation.
use super::*;
use crate::package::local::all_rows::standard::StandardPlan;

#[derive(Clone, Copy)]
pub(in crate::elaboration::checked_rows) enum OriginalAuthority<'a> {
    Local(&'a RowOriginals<'a>),
    Standard(&'a StandardPlan<'a, 'a>),
}
impl OriginalAuthority<'_> {
    fn owns(&self, owner: &ModuleIdentity) -> bool {
        match self {
            Self::Local(originals) => owned(owner, originals.row().instance()),
            Self::Standard(_) => matches!(owner, ModuleIdentity::Standard { .. }),
        }
    }
    fn source(&self, owner: &ModuleIdentity) -> Option<&SourceSnapshot> {
        match self {
            Self::Local(originals) => originals
                .sources()
                .iter()
                .find(|source| matches_module(owner, source))
                .map(|source| source.captured().source()),
            Self::Standard(plan) => plan
                .sources()
                .iter()
                .find(|source| source.owner == owner)
                .map(|source| source.source),
        }
    }
    fn contains_span(&self, span: Span) -> bool {
        match self {
            Self::Local(originals) => originals.sources().iter().any(|original| {
                let source = original.captured().source();
                source.file() == span.file() && source.revision() == span.revision()
            }),
            Self::Standard(plan) => plan.sources().iter().any(|original| {
                original.source.file() == span.file()
                    && original.source.revision() == span.revision()
            }),
        }
    }
    fn validate(&self, summary: &CheckedRowSummary<'_>, at: Span) -> Result<(), Diagnostic> {
        let rows = summary._authorities.originals;
        match self {
            Self::Local(originals) => {
                if rows.iter().filter(|row| self.owns(row.owner)).count()
                    != originals.sources().len()
                {
                    return Err(invalid(
                        "The checked row must retain every exact original module in its source row.",
                        at,
                    ));
                }
                for original in originals.sources() {
                    let mut matching = rows
                        .iter()
                        .filter(|row| matches_module(row.owner, original));
                    let row = matching.next().ok_or_else(|| {
                        invalid("A selected original is missing from the checked row.", at)
                    })?;
                    if matching.next().is_some()
                        || !same_source(row.source, original.captured().source())
                        || summary.common.module(row.owner).is_none()
                    {
                        return Err(invalid(
                            "The checked row must share its exact selected original and complete common contract.",
                            row.source.span(0..0).expect("original span"),
                        ));
                    }
                }
            }
            Self::Standard(plan) => {
                plan.validate(at)?;
                if plan.is_empty()
                    || rows.len() != plan.sources().len()
                    || summary._authorities.graph.is_some()
                    || summary._authorities.example_imports.is_some()
                    || summary.common.modules().len() != plan.sources().len()
                {
                    return Err(invalid(
                        "The checked Standard owner needs its complete captured union and original authority.",
                        at,
                    ));
                }
                for (row, original) in rows.iter().zip(plan.sources()) {
                    if !std::ptr::eq(row.owner, original.owner)
                        || !std::ptr::eq(row.source, original.source)
                        || !same_source(row.source, original.source)
                        || !std::ptr::eq(row.declarations, original.declarations)
                        || summary.common.module(row.owner).is_none()
                    {
                        return Err(invalid(
                            "The checked Standard owner must share every exact captured original and declaration.",
                            at,
                        ));
                    }
                }
                let owners = summary
                    .checker
                    .standard_intrinsics
                    .source_ownership()?
                    .ok_or_else(|| {
                        invalid(
                            "Standard originals need their exact checked source table.",
                            at,
                        )
                    })?;
                for original in plan.sources() {
                    let checked = owners.module(original.owner).ok_or_else(|| {
                        invalid(
                            "Every captured Standard original needs its checked source module.",
                            at,
                        )
                    })?;
                    if !std::ptr::eq(checked.snapshot(), original.source) {
                        return Err(invalid(
                            "The checked Standard source table must retain each captured snapshot allocation.",
                            at,
                        ));
                    }
                }
                if summary
                    .checker
                    .functions
                    .iter()
                    .enumerate()
                    .any(|(ordinal, _)| summary.checker.imported_functions.get(ordinal).is_some())
                {
                    return Err(invalid(
                        "The complete Standard union checks its own bodies in one original owner.",
                        at,
                    ));
                }
            }
        }
        Ok(())
    }
}

pub(in crate::elaboration::checked_rows) struct AdmittedFunctions {
    pub(in crate::elaboration::checked_rows) functions: Vec<usize>,
    pub(in crate::elaboration::checked_rows) metadata_bytes: usize,
    pub(in crate::elaboration::checked_rows) peak_metadata_bytes: usize,
}
pub(in crate::elaboration::checked_rows) fn admit(
    summary: &CheckedRowSummary<'_>,
    authority: OriginalAuthority<'_>,
    retained_metadata: usize,
    header: usize,
    at: Span,
) -> Result<AdmittedFunctions, Diagnostic> {
    let mut budget = Budget::package(MAXIMUM, at, "checked-row index metadata bytes");
    budget.reserve(retained_metadata)?;
    let workspace =
        size_of::<Budget>() + size_of::<OriginalAuthority>() + size_of::<AdmittedFunctions>();
    budget.reserve(header + workspace)?;
    authority.validate(summary, at)?;
    let rows = summary._authorities.originals;
    let checker = &summary.checker;
    let owners = checker
        .standard_intrinsics
        .source_ownership()?
        .ok_or_else(|| {
            invalid(
                "Checked row functions need their retained original declaration table.",
                at,
            )
        })?;
    if checker.functions.len() > rava_core::MAX_FUNCTIONS {
        return Err(crate::package::diagnostics::limit(
            "checked row functions",
            rava_core::MAX_FUNCTIONS as u64,
            checker.functions.len() as u64,
            Some(at),
        ));
    }
    checker.imported_functions.validate(checker, at)?;
    let mut count = 0;
    for (ordinal, function) in checker.functions.iter().enumerate() {
        if checker.imported_functions.get(ordinal).is_some() {
            continue;
        }
        let function = function.as_ref().ok_or_else(|| {
            invalid(
                "Every retained checked function must have its checked body.",
                at,
            )
        })?;
        let Some(origin) = &function.source_origin else {
            if matches!(authority, OriginalAuthority::Standard(_))
                || authority.contains_span(function.span)
            {
                return Err(invalid(
                    "An owned checked function needs its original declaration identity.",
                    function.span,
                ));
            }
            continue;
        };
        if !authority.owns(&origin.declaration.module) {
            if matches!(authority, OriginalAuthority::Standard(_))
                || authority.contains_span(function.span)
            {
                return Err(invalid(
                    "An owned body must retain its exact source-row declaration owner.",
                    function.span,
                ));
            }
            continue;
        }
        let source = authority
            .source(&origin.declaration.module)
            .ok_or_else(|| {
                invalid(
                    "An owned function needs its exact original source module.",
                    function.span,
                )
            })?;
        let declaration = owners.declaration(&origin.declaration).ok_or_else(|| {
            invalid(
                "The checked function needs its exact admitted declaration.",
                function.span,
            )
        })?;
        let range = origin.declaration_span.range();
        let valid_derivation = match origin.derivation {
            SourceDerivation::Body => matches!(
                origin.declaration.kind,
                SymbolKind::Function | SymbolKind::Rule
            ),
            SourceDerivation::Lambda { ordinal } => {
                ordinal > 0 && ordinal < rava_core::MAX_FUNCTIONS
            }
            SourceDerivation::SourceLowering { ordinal } => ordinal < rava_core::MAX_FUNCTIONS,
        };
        if !same_source(declaration.snapshot(), source)
            || declaration.declaration_span() != origin.declaration_span
            || origin.source.file != source.file()
            || origin.source.revision != source.revision()
            || origin.source.content_digest != declaration.content_digest()
            || function.span.file() != source.file()
            || function.span.revision() != source.revision()
            || function.span.range().start < range.start
            || function.span.range().end > range.end
            || !valid_derivation
        {
            return Err(invalid(
                "The checked body must retain its original declaration, source range and derivation.",
                function.span,
            ));
        }
        count += 1;
    }
    let mut functions = budget.vector(count)?;
    functions.extend(
        checker
            .functions
            .iter()
            .enumerate()
            .filter_map(|(ordinal, function)| {
                function
                    .as_ref()?
                    .source_origin
                    .as_ref()
                    .filter(|origin| authority.owns(&origin.declaration.module))
                    .map(|_| ordinal)
            }),
    );
    let origin = |ordinal: usize| {
        checker.functions[ordinal]
            .as_ref()
            .unwrap()
            .source_origin
            .as_ref()
            .unwrap()
    };
    functions.sort_unstable_by(|&left, &right| {
        let (a, b) = (origin(left), origin(right));
        (&a.declaration, a.derivation).cmp(&(&b.declaration, b.derivation))
    });
    if functions.windows(2).any(|pair| {
        let (a, b) = (origin(pair[0]), origin(pair[1]));
        a.declaration == b.declaration && a.derivation == b.derivation
    }) {
        return Err(invalid(
            "Each checked declaration and derivation needs one row-local body.",
            at,
        ));
    }
    let body = |owner: &ModuleIdentity, kind, name: &str, derivation| {
        functions.iter().copied().find(|&ordinal| {
            let origin = origin(ordinal);
            &origin.declaration.module == owner
                && origin.declaration.kind == kind
                && origin.declaration.name.as_slice() == [name]
                && origin.derivation == derivation
        })
    };
    for row in rows.iter().filter(|row| authority.owns(row.owner)) {
        for function in &row.declarations.functions {
            if body(
                row.owner,
                SymbolKind::Function,
                &function.name,
                SourceDerivation::Body,
            )
            .is_none()
            {
                return Err(invalid(
                    "An original function is missing its checked body.",
                    function.name_span,
                ));
            }
        }
        for rule in &row.declarations.rules {
            let ordinal = body(
                row.owner,
                SymbolKind::Rule,
                &rule.name,
                SourceDerivation::Body,
            )
            .ok_or_else(|| {
                invalid(
                    "An original rule is missing its checked predicate body.",
                    rule.name_span,
                )
            })?;
            let linked = checker
                .standard_intrinsics
                .symbols
                .iter()
                .find(|((kind, _), value)| {
                    *kind == SymbolKind::Rule && value.key == origin(ordinal).declaration
                });
            if linked
                .and_then(|((_, name), _)| checker.rules.get(name))
                .is_none_or(|checked| checked.function != ordinal)
            {
                return Err(invalid(
                    "The checked rule must retain its exact row-local predicate body.",
                    rule.name_span,
                ));
            }
        }
        for constant in &row.declarations.constants {
            let ast::Statement::Let { name, span, .. } = constant else {
                return Err(invalid(
                    "A retained constant needs its checked initializer declaration.",
                    constant.span(),
                ));
            };
            let ordinal = body(
                row.owner,
                SymbolKind::Constant,
                name,
                SourceDerivation::SourceLowering { ordinal: 0 },
            )
            .ok_or_else(|| {
                invalid(
                    "An original constant is missing its checked initializer body.",
                    *span,
                )
            })?;
            let linked = checker
                .standard_intrinsics
                .initializer_origins
                .iter()
                .find(|(_, value)| value.key == origin(ordinal).declaration);
            if linked.and_then(|(name, _)| checker.names.get(name)) != Some(&ordinal) {
                return Err(invalid(
                    "The checked constant must retain its exact row-local initializer body.",
                    *span,
                ));
            }
        }
    }

    let peak_metadata_bytes = budget.peak() - retained_metadata;
    budget.release(workspace);
    Ok(AdmittedFunctions {
        functions,
        metadata_bytes: budget.used() - retained_metadata,
        peak_metadata_bytes,
    })
}
