use super::*;
use crate::standard_intrinsics::{Calls, DeclarationOrigin};
#[cfg(test)]
pub(in crate::elaboration) use catalog::published_closed_empty;
use rava_core::source_ownership::{CheckedSourceDeclaration, SourceOwnershipTable};
use rava_source::identity::{ModuleIdentity, SymbolKind};
use std::cmp::Ordering;
mod catalog;
mod scope;
pub(in crate::elaboration) use catalog::ClosedEmptyProfile;
pub(super) use catalog::Selection as CatalogSelection;
pub(in crate::elaboration) use scope::{
    CatalogScope, preparation_workspace_bytes as catalog_scope_workspace_bytes,
};

pub(in crate::elaboration) fn semantic_shape_with_work<'a, 'm>(
    view: checked_rows::CheckedRowView<'a, 'm>,
    ty: &'a Ty,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<SemanticShape<'a>, Diagnostic> {
    semantic_shape_root_with_work(view, ShapeRoot::Type(ty), at, charge)
}

pub(in crate::elaboration) fn semantic_shape_root_with_work<'a, 'm>(
    view: checked_rows::CheckedRowView<'a, 'm>,
    root: ShapeRoot<'a>,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<SemanticShape<'a>, Diagnostic> {
    semantic_shape_scoped_with_work(view, root, None, at, charge)
}

pub(in crate::elaboration) fn semantic_shape_scoped_with_work<'a, 'm>(
    view: checked_rows::CheckedRowView<'a, 'm>,
    root: ShapeRoot<'a>,
    scope: Option<&CatalogScope<'_, '_>>,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<SemanticShape<'a>, Diagnostic> {
    // Prior 15 operations plus optional-scope and final catalog-absence dispatch.
    // Early returns may consume the unused final-branch precharge.
    // The additional slot retains the exact original selected provider.
    charge(18)?;
    let checker = view.checker();
    let mut shape = SemanticShape {
        kind: ShapeKind::Scalar,
        concept: None,
        resource: None,
        catalog_selection: None,
        rule: None,
        parameters: &[],
        arguments: &[],
        root,
        members: Members::Empty,
        private: false,
        catalog_name: None,
        at,
    };
    let (name, arguments) = match root {
        ShapeRoot::Nominal(name) => (name, &[][..]),
        ShapeRoot::Type(ty) => match ty {
            Ty::Var(_) | Ty::Rigid { .. } => {
                return Err(invalid(
                    at,
                    "A shape query needs its determined outer type in the caller's checked authority.",
                ));
            }
            Ty::Function(parameters, _, effects) => {
                charge(3)?;
                if parameters.len() > rava_core::MAX_PARAMETERS
                    || *effects & !rava_core::KNOWN_EFFECT_BITS != 0
                {
                    return Err(invalid(
                        at,
                        "A function shape keeps its bounded parameter inventory and registered effect bitset.",
                    ));
                }
                shape.kind = ShapeKind::Function;
                return Ok(shape);
            }
            Ty::Named(name, arguments) => (name.as_str(), arguments.as_slice()),
            _ => return Ok(shape),
        },
    };
    shape.arguments = arguments;
    let catalog_absent = if let Some(scope) = scope {
        let selected = scope.select(view, name, charge)?;
        charge(2)?;
        match selected {
            Some(Some(selected)) => {
                apply_catalog(&mut shape, Some(selected), charge)?;
                return Ok(shape);
            }
            Some(None) => true,
            None => false,
        }
    } else {
        false
    };
    let mut concept = tree_entry(&checker.concepts, name, charge)?;
    let mut imported = false;
    if concept.is_none() {
        let rows = &checker.imported_headers.nominals;
        let index = binary_name(rows.len(), name, |index| rows[index].name.as_str(), charge)?;
        concept = index.map(|index| &rows[index].concept);
        imported = index.is_some();
    }
    if let Some(concept) = concept {
        charge(6)?;
        if concept.parameters.len() != arguments.len() {
            return Err(invalid(
                at,
                "A checked nominal shape requires every ordered argument exactly once.",
            ));
        }
        let kind = match &concept.members {
            CheckedMembers::Record(_) => SymbolKind::Record,
            CheckedMembers::Variant(_) => SymbolKind::Variant,
        };
        if concept.declaration.kind != kind {
            return Err(invalid(
                at,
                "A checked shape keeps its original nominal kind.",
            ));
        }
        charge(2)?;
        if let Some(owners) = owners(&checker.standard_intrinsics, at)? {
            let origin = tree_entry(&checker.standard_intrinsics.declarations, name, charge)?
                .ok_or_else(|| {
                    invalid(
                        at,
                        "A configured checked shape needs its exact receiving declaration.",
                    )
                })?;
            if !key_equal(&origin.key, &concept.declaration, charge)? {
                return Err(invalid(
                    at,
                    "A checked nominal shape keeps its exact canonical receiving owner.",
                ));
            }
            join_original(
                owners,
                &concept.declaration,
                kind,
                Some(concept.declaration_span),
                at,
                charge,
            )?;
        } else if imported {
            return Err(invalid(
                at,
                "An installed nominal shape requires its admitted original ownership table.",
            ));
        }
        shape.kind = match kind {
            SymbolKind::Record => ShapeKind::Record,
            _ => ShapeKind::Variant,
        };
        shape.concept = Some(concept);
        shape.parameters = &concept.parameters;
        shape.members = Members::Checked(&concept.members);
        return Ok(shape);
    }
    // An incomplete source nominal cannot take a same-spelling catalog route.
    if tree_entry(&checker.declarations, name, charge)?.is_some() {
        return Err(invalid(
            at,
            "A source nominal needs its complete checked layout before structural inspection.",
        ));
    }
    if let Some(origin) = tree_entry(&checker.standard_intrinsics.declarations, name, charge)? {
        charge(2)?;
        if matches!(origin.key.kind, SymbolKind::Record | SymbolKind::Variant) {
            return Err(invalid(
                at,
                "An imported nominal needs its complete installed checked layout.",
            ));
        }
    }
    if let Some(carrier) = carrier_binding(name, charge)? {
        charge(2)?;
        if !arguments.is_empty() {
            return Err(invalid(
                at,
                "A compiled bundled carrier has zero arguments.",
            ));
        }
        kernel(checker, carrier, at, charge)?;
        shape.kind = ShapeKind::Opaque;
        return Ok(shape);
    }
    if starts_with(name, "$Validated:", charge)? {
        charge(2)?;
        if arguments.len() != 1 {
            return Err(invalid(
                at,
                "A checked Validated carrier has exactly one subject argument.",
            ));
        }
        shape.rule = Some(validation_rule(
            checker,
            &name["$Validated:".len()..],
            at,
            charge,
        )?);
        shape.kind = ShapeKind::Record;
        shape.private = narrative::VALIDATED_SHAPE.private;
        shape.members = Members::Fixed(narrative::VALIDATED_SHAPE.members);
        return Ok(shape);
    }
    let selected = if catalog_absent {
        None
    } else {
        catalog::lookup(name, charge)?
    };
    apply_catalog(&mut shape, selected, charge)?;
    Ok(shape)
}

/// A certificate is only visible after exact current namespace and root qualification.
pub(in crate::elaboration) fn closed_catalog_empty_with_work(
    view: checked_rows::CheckedRowView<'_, '_>,
    scope: Option<&CatalogScope<'_, '_>>,
    shape: &SemanticShape<'_>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<ClosedEmptyProfile>, Diagnostic> {
    // Scope/provider options, argument inventory, kind and optional name guards.
    charge(8)?;
    let Some(scope) = scope else { return Ok(None) };
    charge(2)?; // Selected provider discriminant and original descriptor pointer.
    let Some(selected) = shape.catalog_selection else {
        return Ok(None);
    };
    if !shape.arguments.is_empty()
        || !matches!(shape.kind, ShapeKind::Record | ShapeKind::Variant)
        || !scope.current(view, charge)?
    {
        return Ok(None);
    }
    let name = match shape.resource {
        Some(resource) => resource.name,
        None => match shape.catalog_name {
            Some(name) => name,
            None => return Ok(None),
        },
    };
    catalog::closed_empty_profile(name, &selected, charge)
}

fn apply_catalog(
    shape: &mut SemanticShape<'_>,
    selected: Option<catalog::Selection>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    // Preserve the already selected immutable provider after its original checks.
    charge(2)?;
    let origin = selected;
    let resource = match selected {
        Some(catalog::Selection::Fixed(fixed)) => {
            fixed_shape(shape, fixed, charge)?;
            charge(2)?;
            shape.catalog_selection = origin;
            return Ok(());
        }
        Some(catalog::Selection::Nat) => {
            charge(2)?;
            if shape.arguments.is_empty() {
                return Ok(());
            }
            return Err(invalid(
                shape.at,
                "A named shape needs an exact completed nominal or checked builtin owner and arity.",
            ));
        }
        Some(catalog::Selection::Resource(resource)) => Some(resource),
        None => None,
    };
    if let Some(resource) = resource {
        charge(4)?;
        if resource.generics.len() != shape.arguments.len() {
            return Err(invalid(
                shape.at,
                "A resource shape requires its complete catalog argument inventory.",
            ));
        }
        charge(resource.kind.len().saturating_mul(3).saturating_add(3))?;
        shape.kind = match resource.kind {
            "record" => ShapeKind::Record,
            "variant" => ShapeKind::Variant,
            "opaque" => ShapeKind::Opaque,
            _ => {
                return Err(invalid(
                    shape.at,
                    "A resource shape keeps its checked catalog kind.",
                ));
            }
        };
        shape.private = shape.kind == ShapeKind::Opaque;
        charge(2)?;
        shape.resource = Some(resource);
        shape.catalog_selection = origin;
        shape.members = if shape.kind == ShapeKind::Opaque {
            Members::Empty
        } else {
            Members::Resource(resource)
        };
        return Ok(());
    }
    Err(invalid(
        shape.at,
        "A named shape needs an exact completed nominal or checked builtin owner and arity.",
    ))
}

fn fixed_shape(
    shape: &mut SemanticShape<'_>,
    fixed: &'static FixedShape,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    charge(5)?;
    if shape.arguments.len() != fixed.arity {
        return Err(invalid(
            shape.at,
            "A fixed shape requires its complete ordered argument inventory.",
        ));
    }
    shape.kind = fixed.kind;
    shape.private = fixed.private;
    shape.members = Members::Fixed(fixed.members);
    shape.catalog_name = Some(fixed.name);
    Ok(())
}
pub(super) fn text_equal(
    a: &str,
    b: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    charge(3)?;
    if a.len() != b.len() {
        return Ok(false);
    }
    for (a, b) in a.as_bytes().iter().zip(b.as_bytes()) {
        charge(3)?;
        if a != b {
            return Ok(false);
        }
    }
    charge(2)?;
    Ok(true)
}
fn text_compare(
    a: &str,
    b: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(3)?;
    for index in 0..a.len().min(b.len()) {
        charge(3)?;
        let order = a.as_bytes()[index].cmp(&b.as_bytes()[index]);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    charge(2)?;
    Ok(a.len().cmp(&b.len()))
}
fn starts_with(
    text: &str,
    prefix: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    charge(2)?;
    if text.len() < prefix.len() {
        return Ok(false);
    }
    for index in 0..prefix.len() {
        charge(3)?;
        if text.as_bytes()[index] != prefix.as_bytes()[index] {
            return Ok(false);
        }
    }
    Ok(true)
}
fn tree_entry<'a, V>(
    entries: &'a BTreeMap<String, V>,
    name: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<&'a V>, Diagnostic> {
    charge(2)?;
    if entries.is_empty() {
        return Ok(None);
    }
    if entries.len() <= 11 {
        // In the pinned B=6 tree, at most ten entries occupy one leaf.
        // Eleven entries may retain a root and two minimal five-key leaves
        // after deletion. Charge both ascent and descent before iterator use.
        let levels = if entries.len() <= 10 { 1 } else { 2 };
        charge(3 + levels)?;
        let mut entries = entries.iter();
        loop {
            charge(4 + 2 * levels)?;
            let Some((spelling, value)) = entries.next() else {
                return Ok(None);
            };
            match text_compare(spelling, name, charge)? {
                Ordering::Less => {}
                Ordering::Equal => return Ok(Some(value)),
                Ordering::Greater => return Ok(None),
            }
        }
    }
    // Ordinary borrowed lookup uses the shared pinned-tree bound. A key
    // comparison visits at most the query's byte prefix, even when a stored
    // spelling is longer; admit every bounded comparison before lookup.
    let comparisons = crate::package::interface::admission::btree_comparisons(entries.len());
    charge(comparisons.saturating_mul(name.len().saturating_mul(2).saturating_add(2)))?;
    Ok(entries.get(name))
}
fn binary_name<'a>(
    count: usize,
    name: &str,
    mut entry: impl FnMut(usize) -> &'a str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    charge(3)?;
    let (mut start, mut end) = (0, count);
    loop {
        charge(4)?;
        if start >= end {
            return Ok(None);
        }
        let middle = start + (end - start) / 2;
        match text_compare(entry(middle), name, charge)? {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => return Ok(Some(middle)),
        }
    }
}
fn owners(calls: &Calls, at: Span) -> Result<Option<&SourceOwnershipTable>, Diagnostic> {
    match &calls.source_ownership {
        None => Ok(None),
        Some(Ok(owners)) => Ok(Some(owners)),
        Some(Err(_)) => Err(invalid(
            at,
            "A shape query requires admitted original source ownership.",
        )),
    }
}
fn key_equal(
    a: &SymbolKey,
    b: &SymbolKey,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    fn owner_bytes(
        owner: &ModuleIdentity,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<usize, Diagnostic> {
        charge(4)?;
        Ok(match owner {
            ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
            ModuleIdentity::Project { domain } => domain.len(),
            ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => bundle_digest.len().saturating_add(domain.len()),
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                instance.len().saturating_add(domain.len())
            }
        })
    }
    let bytes = owner_bytes(&a.module, charge)?.saturating_add(owner_bytes(&b.module, charge)?);
    charge(bytes.saturating_add(6))?;
    if a.module != b.module || a.kind != b.kind {
        return Ok(false);
    }
    charge(2)?;
    if a.name.len() != b.name.len() {
        return Ok(false);
    }
    for (a, b) in a.name.iter().zip(&b.name) {
        charge(2)?;
        if !text_equal(a, b, charge)? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn join_original<'a>(
    owners: &'a SourceOwnershipTable,
    key: &SymbolKey,
    kind: SymbolKind,
    span: Option<Span>,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<CheckedSourceDeclaration<'a>, Diagnostic> {
    let original = owners
        .declaration_with_work(key, &mut |count| charge(count))?
        .ok_or_else(|| {
            invalid(
                at,
                "A checked shape needs its exact canonical original declaration.",
            )
        })?;
    charge(16)?;
    if original.kind() != kind || span.is_some_and(|span| original.declaration_span() != span) {
        return Err(invalid(
            at,
            "A checked shape keeps its original kind, source and declaration span.",
        ));
    }
    Ok(original)
}
fn validation_rule<'a>(
    checker: &'a Checker<'_>,
    name: &str,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<CheckedShapeRule<'a>, Diagnostic> {
    let (_subject, fingerprint, span, imported_key) =
        if let Some(rule) = tree_entry(&checker.rules, name, charge)? {
            (
                &rule.subject,
                rule.fingerprint.as_str(),
                rule.declaration.span,
                None,
            )
        } else {
            let rows = &checker.imported_headers.rules;
            let index = binary_name(
                rows.len(),
                name,
                |index| rows[index].original.name.as_str(),
                charge,
            )?
            .ok_or_else(|| {
                invalid(
                    at,
                    "A Validated carrier needs its exact completed checked rule.",
                )
            })?;
            let rule = &rows[index];
            (
                &rule.subject,
                rule.fingerprint.as_str(),
                rule.original.declaration_span,
                Some(&rule.original.key),
            )
        };
    charge(5)?;
    charge(fingerprint.len())?;
    if !rava_source::identity::valid_digest(fingerprint) {
        return Err(invalid(
            at,
            "A checked validation rule retains its finite canonical fingerprint.",
        ));
    }
    let mut declaration = imported_key;
    charge(2)?;
    if let Some(owners) = owners(&checker.standard_intrinsics, at)? {
        let mut selected: Option<&DeclarationOrigin> = None;
        // Tuple-keyed Calls has no allocating borrowed-str query. This exact
        // borrowed scan admits every kind/name visit before inspecting it.
        for ((kind, spelling), origin) in &checker.standard_intrinsics.symbols {
            charge(3)?;
            if *kind == SymbolKind::Rule && text_equal(spelling, name, charge)? {
                selected = Some(origin);
                break;
            }
        }
        let origin = selected.ok_or_else(|| {
            invalid(
                at,
                "A configured validation rule needs its exact receiving rule origin.",
            )
        })?;
        charge(1)?;
        if origin.key.kind != SymbolKind::Rule
            || imported_key.is_some_and(|key| key.kind != SymbolKind::Rule)
        {
            return Err(invalid(
                at,
                "A Validated carrier retains checked rule authority.",
            ));
        }
        if let Some(key) = imported_key
            && !key_equal(key, &origin.key, charge)?
        {
            return Err(invalid(
                at,
                "An imported validation rule keeps its exact receiving canonical owner.",
            ));
        }
        join_original(
            owners,
            &origin.key,
            SymbolKind::Rule,
            Some(span),
            at,
            charge,
        )?;
        declaration = Some(&origin.key);
    } else if imported_key.is_some() {
        return Err(invalid(
            at,
            "An imported validation rule requires its admitted original ownership table.",
        ));
    }
    Ok(CheckedShapeRule {
        #[cfg(test)]
        subject: _subject,
        fingerprint,
        span,
        declaration,
    })
}
/// The bundled carrier whose kernel's private type name `name` is.
pub(super) fn carrier_binding(
    name: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<&'static rava_core::standard::Carrier>, Diagnostic> {
    for carrier in rava_core::standard::CARRIERS {
        if text_equal(
            name,
            crate::standard_intrinsics::kernel_binding(carrier),
            charge,
        )? {
            return Ok(Some(carrier));
        }
    }
    Ok(None)
}
fn kernel(
    checker: &Checker<'_>,
    carrier: &rava_core::standard::Carrier,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let calls = &checker.standard_intrinsics;
    charge(2)?;
    let owners = owners(calls, at)?.ok_or_else(|| {
        invalid(
            at,
            "A compiled bundled carrier requires its admitted Standard original.",
        )
    })?;
    let origin = tree_entry(
        &calls.declarations,
        crate::standard_intrinsics::kernel_binding(carrier),
        charge,
    )?
    .ok_or_else(|| {
        invalid(
            at,
            "A compiled bundled carrier needs its exact Standard declaration origin.",
        )
    })?;
    charge(6)?;
    if origin.key.kind != SymbolKind::Builtin || origin.public || origin.key.name.len() != 1 {
        return Err(invalid(
            at,
            "A compiled bundled carrier retains its private builtin authority.",
        ));
    }
    if !text_equal(&origin.key.name[0], carrier.kernel, charge)? {
        return Err(invalid(
            at,
            "A compiled bundled carrier retains its exact builtin key.",
        ));
    }
    let ModuleIdentity::Standard {
        bundle_digest,
        domain,
    } = &origin.key.module
    else {
        return Err(invalid(
            at,
            "A compiled bundled carrier belongs to the checked Standard bundle.",
        ));
    };
    if !text_equal(bundle_digest, rava_stdlib::BUNDLE_DIGEST, charge)?
        || !text_equal(domain, carrier.domain, charge)?
    {
        return Err(invalid(
            at,
            "A compiled bundled carrier keeps its exact bundle and domain.",
        ));
    }
    for alias in calls.declarations.values() {
        charge(4)?;
        if alias.key.kind != SymbolKind::Alias || alias.key.name.len() != 1 {
            continue;
        }
        if !text_equal(&alias.key.name[0], carrier.alias, charge)? {
            continue;
        }
        // Reuse the owner comparison without manufacturing a SymbolKey.
        charge(4)?;
        let ModuleIdentity::Standard {
            bundle_digest: digest,
            domain: owner,
        } = &alias.key.module
        else {
            continue;
        };
        if !text_equal(digest, bundle_digest, charge)? || !text_equal(owner, domain, charge)? {
            continue;
        }
        join_original(owners, &alias.key, SymbolKind::Alias, None, at, charge)?;
        return Ok(());
    }
    Err(invalid(
        at,
        "A compiled bundled carrier needs its exact admitted Standard alias.",
    ))
}
type LookupWorkspace<'a> = (
    [Option<catalog::Selection>; 2],
    catalog::Selection,
    ClosedEmptyProfile,
    Option<ClosedEmptyProfile>,
    Result<Option<ClosedEmptyProfile>, Diagnostic>,
    Option<&'a CatalogScope<'a, 'a>>,
    &'a SemanticShape<'a>,
    checked_rows::CheckedRowView<'a, 'a>,
    [&'a Checker<'a>; 2],
    &'a Calls,
    Option<&'a SourceOwnershipTable>,
    Option<&'a DeclarationOrigin>,
    Option<&'a CheckedConcept>,
    [&'static rava_core::resources::Shape; 2],
    CheckedSourceDeclaration<'a>,
    [&'a str; 4],
    [&'a SymbolKey; 2],
    [usize; 8],
    Span,
    Ordering,
    Option<usize>,
    std::collections::btree_map::Iter<'a, String, CheckedConcept>,
    std::collections::btree_map::Iter<'a, String, Declaration>,
    std::collections::btree_map::Iter<'a, String, narrative::RuleInfo>,
    std::collections::btree_map::Iter<'a, String, DeclarationOrigin>,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<CheckedSourceDeclaration<'a>, Diagnostic>,
    Result<CheckedShapeRule<'a>, Diagnostic>,
    Result<bool, Diagnostic>,
    Result<Option<usize>, Diagnostic>,
    Result<Option<&'static rava_core::resources::Shape>, Diagnostic>,
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<LookupWorkspace<'_>>()
        + catalog::workspace_bytes()
        + scope::selection_workspace_bytes()
}

#[cfg(test)]
mod lookup_tests {
    use super::*;

    #[test]
    fn sealed_basic_vocabulary_is_disjoint_from_later_shape_inventories() {
        for name in basic::SHAPES.iter().map(|shape| shape.name).chain(["Nat"]) {
            assert!(
                !resources::semantic_shapes()
                    .iter()
                    .any(|shape| shape.name == name),
                "{name}"
            );
            assert!(
                !narrative::SEMANTIC_SHAPES
                    .iter()
                    .any(|shape| shape.name == name),
                "{name}"
            );
            assert!(
                !tree::SEMANTIC_SHAPES.iter().any(|shape| shape.name == name),
                "{name}"
            );
        }
    }

    #[test]
    fn tree_lookup_matches_first_last_between_and_missing_keys_with_exact_work() {
        let mut sources = rava_source::SourceStore::default();
        let source = sources
            .add(
                "shape-query.rava",
                b"type",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let at = source.span(0..4).unwrap();
        let entries = BTreeMap::from([
            ("Alpha".to_owned(), 11usize),
            ("Gamma".to_owned(), 22usize),
            ("Omega".to_owned(), 33usize),
        ]);
        for query in ["Alpha", "Gamma", "Omega", "", "Beta", "Omeg", "Zulu"] {
            let mut used = 0;
            let actual = tree_entry(&entries, query, &mut |count| {
                used += count;
                Ok(())
            })
            .unwrap();
            assert!(used >= 12, "{query}");
            assert_eq!(actual, entries.get(query), "{query}");
            if let Some(actual) = actual {
                assert!(std::ptr::eq(actual, entries.get(query).unwrap()));
            }
            let mut repeated = 0;
            let exact = tree_entry(&entries, query, &mut |count| {
                repeated += count;
                if repeated > used {
                    Err(type_diagnostics::limit(
                        "borrowed shape lookup steps",
                        used,
                        repeated,
                        "R015",
                        at,
                    ))
                } else {
                    Ok(())
                }
            })
            .unwrap();
            assert_eq!(exact, actual);
            assert_eq!(repeated, used);
            let mut repeated = 0;
            let error = tree_entry(&entries, query, &mut |count| {
                repeated += count;
                if repeated >= used {
                    Err(type_diagnostics::limit(
                        "borrowed shape lookup steps",
                        used - 1,
                        repeated,
                        "R015",
                        at,
                    ))
                } else {
                    Ok(())
                }
            })
            .err()
            .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
            assert_eq!(entries.len(), 3);
        }
        let mut used = 0;
        assert!(
            tree_entry(&BTreeMap::<String, usize>::new(), "Any", &mut |count| {
                used += count;
                Ok(())
            })
            .unwrap()
            .is_none()
        );
        assert_eq!(used, 2);
    }

    #[test]
    fn tree_lookup_admits_query_prefix_before_long_or_short_stored_keys() {
        for count in [1, 10, 11, 70, 71] {
            let short = (0..count)
                .map(|index| (format!("K{index:03}"), index))
                .collect::<BTreeMap<_, _>>();
            let long = (0..count)
                .map(|index| (format!("K{index:03}{}", "x".repeat(4096)), index))
                .collect::<BTreeMap<_, _>>();
            for query in ["", "K", "K000", "K010", "K070", "Zulu"] {
                let mut charges = Vec::new();
                for entries in [&short, &long] {
                    let mut used = 0;
                    let actual = tree_entry(entries, query, &mut |charge| {
                        used += charge;
                        Ok(())
                    })
                    .unwrap();
                    assert_eq!(actual, entries.get(query));
                    charges.push(used);
                }
                if count > 11 {
                    assert_eq!(charges[0], charges[1], "entries={count}, query={query}");
                }
            }
        }
    }

    #[test]
    fn small_tree_lookup_charges_only_inspected_prefixes_and_survives_root_deletion() {
        let mut entries = (0..12)
            .map(|index| (format!("${index:03}"), index))
            .collect::<BTreeMap<_, _>>();
        entries.remove("$011");
        assert_eq!(entries.len(), 11);
        for count in [1, 10, 11, 12] {
            let ordinary = (0..count)
                .map(|index| (format!("${index:03}"), index))
                .collect::<BTreeMap<_, _>>();
            for map in [&ordinary, &entries] {
                for query in ["$000", "$005", "$010", "$011", "", "SpeechIssue"] {
                    let mut used = 0;
                    let result = tree_entry(map, query, &mut |charge| {
                        used += charge;
                        Ok(())
                    })
                    .unwrap();
                    assert_eq!(result, map.get(query));
                    if let Some(value) = result {
                        assert!(std::ptr::eq(value, map.get(query).unwrap()));
                    }
                    if map.len() <= 11 && query == "SpeechIssue" {
                        let levels = if map.len() <= 10 { 1 } else { 2 };
                        // Every stored key differs at its first byte. The final
                        // next(None) is charged, and no later query byte is read.
                        assert_eq!(
                            used,
                            2 + 3 + levels + (map.len() + 1) * (4 + 2 * levels) + map.len() * 6
                        );
                        let bounded_get = 2
                            + crate::package::interface::admission::btree_comparisons(map.len())
                                * (2 + 2 * query.len());
                        assert!(used <= bounded_get);
                    }
                }
            }
        }
    }
}
