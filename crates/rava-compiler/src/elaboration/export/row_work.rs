//! Borrowed original-type inspection precedes the existing owned projector.
use super::*;
use std::{mem::size_of, slice};

// The borrowed visit returns before solver materialization and the original
// projector run. This allowance names both phases' fixed carriers; their owned
// parameter/tree/output allocations remain in concept_result_admitted's ledger.
type VisitWorkspace<'a> = (
    &'a Ty,
    &'a SymbolKey,
    Option<&'a Ty>,
    Option<&'a DeclarationOrigin>,
    slice::Iter<'a, Ty>,
    slice::Iter<'a, (String, Ty)>,
    Children<'a>,
    Result<Children<'a>, Diagnostic>,
    Result<Option<&'a Ty>, Diagnostic>,
    std::collections::btree_map::Range<'a, (SymbolKind, String), DeclarationOrigin>,
    std::ops::RangeFrom<(SymbolKind, String)>,
    [usize; 8],
    Result<(), Diagnostic>,
);
pub(in crate::elaboration) fn workspace() -> usize {
    size_of::<Inspection<'_, '_, '_>>()
        + size_of::<RefCell<&mut crate::package::interface::admission::Budget>>()
        + size_of::<Projector<'_, '_>>()
        + 2 * size_of::<allocation::Scratch<'_>>()
        + size_of::<Result<InlineType, Diagnostic>>()
        + MAX_TYPE_DEPTH
            * (size_of::<VisitWorkspace<'_>>()
                + size_of::<Ty>()
                + size_of::<InlineType>()
                + size_of::<SymbolKey>()
                + size_of::<String>()
                + size_of::<Vec<InlineType>>()
                + size_of::<Vec<InlineParameter>>()
                + size_of::<Vec<String>>()
                + size_of::<Result<InlineType, Diagnostic>>())
}

#[allow(clippy::too_many_arguments)] // Keep each exact original owner borrowed through admission.
pub(in crate::elaboration) fn concept_result_admitted_with_work(
    checker: &Checker<'_>,
    ty: &Ty,
    owner: &SymbolKey,
    parameters: &[usize],
    span: Span,
    budget: &mut crate::package::interface::admission::Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<InlineType, Diagnostic> {
    let workspace = workspace();
    budget.reserve(workspace)?;
    {
        let mut inspection = Inspection {
            checker,
            owner,
            parameters,
            span,
            charge,
            nodes: 0,
        };
        inspection.parameters()?;
        inspection.ty(ty, 0)?;
    }
    // Complete admission covers the legacy resolution_cost, solver expansion,
    // retained-capacity measurement, projector and canonical validation/writer.
    // Early borrowed refusals never enter those scans.
    let value = concept_result_admitted(checker, ty, owner, parameters, span, budget)?;
    budget.release(workspace);
    Ok(value)
}

struct Inspection<'a, 'm, 'work> {
    checker: &'a Checker<'m>,
    owner: &'a SymbolKey,
    parameters: &'a [usize],
    span: Span,
    charge: &'work mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    nodes: usize,
}
// Each cursor borrows only the original type or retained solver. Preparation
// and advancement return before the executor descends to the next type node.
enum Children<'a> {
    Empty,
    One(Option<&'a Ty>),
    Arguments(slice::Iter<'a, Ty>),
    Function {
        parameters: slice::Iter<'a, (String, Ty)>,
        result: Option<&'a Ty>,
        effects: Option<u16>,
    },
}
impl<'a> Inspection<'a, '_, '_> {
    fn tick(&mut self, steps: usize) -> Result<(), Diagnostic> {
        (self.charge)(steps)
    }
    fn canonical_limit(&self) -> Diagnostic {
        crate::package::diagnostics::limit(
            "checked-row canonical type bytes",
            65_536,
            65_537,
            Some(self.span),
        )
    }
    fn parameters(&mut self) -> Result<(), Diagnostic> {
        let parameters = self.parameters;
        self.tick(2)?;
        if parameters.len() > 256 {
            return Err(self.canonical_limit());
        }
        for (ordinal, id) in parameters.iter().enumerate() {
            // The existing owned B-tree inserts this scalar after preinspection.
            self.scalar_lookup(ordinal.saturating_add(1))?;
            for previous in &parameters[..ordinal] {
                self.tick(1)?;
                if previous == id {
                    return Err(failure(
                        "A checked generic ordinal must have one original owner.",
                        self.span,
                    ));
                }
            }
        }
        Ok(())
    }
    fn scalar_lookup(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.tick(crate::package::interface::admission::btree_comparisons(count).saturating_add(2))
    }
    fn name_lookup(&mut self, count: usize, query: &str) -> Result<(), Diagnostic> {
        self.tick(2)?;
        self.tick(
            crate::package::interface::admission::btree_comparisons(count)
                .saturating_mul(query.len().saturating_mul(2).saturating_add(4))
                .saturating_add(2),
        )
    }
    fn text(&mut self, value: &str, factor: usize) -> Result<(), Diagnostic> {
        self.tick(1)?;
        // Raw metadata determines this allowance without scanning UTF-8 or
        // JSON escapes. It precedes both borrowed reads and future owned scans.
        self.tick(value.len().saturating_mul(factor).saturating_add(32))
    }
    fn key(&mut self, key: &SymbolKey) -> Result<(), Diagnostic> {
        self.tick(64)?;
        match &key.module {
            ModuleIdentity::Standalone { domain } => {
                if let Some(domain) = domain {
                    self.text(domain, 20)?;
                }
            }
            ModuleIdentity::Project { domain } => self.text(domain, 20)?,
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                self.text(instance, 20)?;
                self.text(domain, 20)?;
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => {
                self.text(bundle_digest, 20)?;
                self.text(domain, 20)?;
            }
            ModuleIdentity::Core { catalog_digest } => self.text(catalog_digest, 20)?,
        }
        self.tick(2)?;
        if key.name.is_empty() || key.name.len() > 256 {
            return Err(failure(
                "The checked type must retain its valid canonical declaration identities.",
                self.span,
            ));
        }
        for part in &key.name {
            self.text(part, 20)?;
        }
        Ok(())
    }
    fn core_key(&mut self, name: &str) -> Result<(), Diagnostic> {
        self.tick(64)?;
        self.text(rava_stdlib::CORE_CATALOG_DIGEST, 20)?;
        self.text(name, 20)
    }
    fn rule_origin(&mut self, name: &str) -> Result<&'a DeclarationOrigin, Diagnostic> {
        let checker = self.checker;
        self.tick(2)?;
        // A kind-only lower bound uses an empty, allocation-free String. Only
        // Rule names are then compared, in their existing exact byte order.
        self.tick(
            crate::package::interface::admission::btree_comparisons(
                checker.standard_intrinsics.symbols.len(),
            )
            .saturating_mul(4)
            .saturating_add(2),
        )?;
        let mut candidates = checker
            .standard_intrinsics
            .symbols
            .range((SymbolKind::Rule, String::new())..);
        loop {
            self.tick(1)?;
            let Some(((kind, candidate), origin)) = candidates.next() else {
                break;
            };
            self.tick(1)?;
            if *kind != SymbolKind::Rule {
                break;
            }
            match self.compare_text(candidate, name)? {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal => return Ok(origin),
                std::cmp::Ordering::Greater => break,
            }
        }
        Err(failure("The rule has no source identity.", self.span))
    }
    fn compare_text(&mut self, left: &str, right: &str) -> Result<std::cmp::Ordering, Diagnostic> {
        let mut index = 0;
        loop {
            self.tick(3)?;
            match (left.as_bytes().get(index), right.as_bytes().get(index)) {
                (Some(a), Some(b)) => {
                    let order = a.cmp(b);
                    if order != std::cmp::Ordering::Equal {
                        return Ok(order);
                    }
                }
                (None, None) => return Ok(std::cmp::Ordering::Equal),
                (None, Some(_)) => return Ok(std::cmp::Ordering::Less),
                (Some(_), None) => return Ok(std::cmp::Ordering::Greater),
            }
            index += 1;
        }
    }
    #[inline(never)]
    fn ty<'ty>(&mut self, ty: &'ty Ty, depth: usize) -> Result<(), Diagnostic>
    where
        'a: 'ty,
    {
        let mut children = self.prepare(ty, depth)?;
        while let Some(child) = self.next(&mut children)? {
            self.ty(child, depth + 1)?;
        }
        Ok(())
    }
    #[inline(never)]
    fn prepare<'ty>(&mut self, ty: &'ty Ty, depth: usize) -> Result<Children<'ty>, Diagnostic>
    where
        'a: 'ty,
    {
        // Fixed node controls cover the borrowed visit and the future cost,
        // expansion, storage, construction and encoded-validation visits.
        self.tick(64)?;
        self.nodes += 1;
        if depth >= MAX_TYPE_DEPTH || self.nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(type_diagnostics::limit(
                if depth >= MAX_TYPE_DEPTH {
                    "expanded type levels"
                } else {
                    "expanded type nodes"
                },
                if depth >= MAX_TYPE_DEPTH {
                    MAX_TYPE_DEPTH - 1
                } else {
                    MAX_MATERIALIZED_TYPE_NODES
                },
                if depth >= MAX_TYPE_DEPTH {
                    depth
                } else {
                    self.nodes
                },
                "R015",
                self.span,
            ));
        }
        match ty {
            Ty::Int => self.core_key("Int").map(|()| Children::Empty),
            Ty::Number => self.core_key("Number").map(|()| Children::Empty),
            Ty::String => self.core_key("String").map(|()| Children::Empty),
            Ty::Bool => self.core_key("Bool").map(|()| Children::Empty),
            Ty::Unit => self.core_key("Unit").map(|()| Children::Empty),
            Ty::Never => self.core_key("Never").map(|()| Children::Empty),
            Ty::Var(id) => {
                let checker = self.checker;
                self.tick(3)?;
                let value = checker
                    .solver
                    .retained_variables()
                    .get(*id)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| {
                        failure("This declaration still has an unresolved type.", self.span)
                    })?;
                Ok(Children::One(Some(value)))
            }
            Ty::Rigid { id, name } => {
                let parameters = self.parameters;
                let owner = self.owner;
                self.text(name, 4)?;
                self.scalar_lookup(parameters.len())?;
                for parameter in parameters {
                    self.tick(1)?;
                    if parameter == id {
                        self.key(owner)?;
                        return Ok(Children::Empty);
                    }
                }
                Err(failure(
                    "A generic type has no declaration owner.",
                    self.span,
                ))
            }
            Ty::Function(parameters, result, effects) => {
                self.tick(3)?;
                if parameters.len() > 256 || effects & !rava_core::KNOWN_EFFECT_BITS != 0 {
                    return Err(self.canonical_limit());
                }
                Ok(Children::Function {
                    parameters: parameters.iter(),
                    result: Some(result),
                    effects: Some(*effects),
                })
            }
            Ty::Named(name, arguments) => self.named(name, arguments),
        }
    }
    #[inline(never)]
    fn next<'ty>(&mut self, children: &mut Children<'ty>) -> Result<Option<&'ty Ty>, Diagnostic> {
        match children {
            Children::Empty => Ok(None),
            Children::One(value) => Ok(value.take()),
            Children::Arguments(arguments) => Ok(arguments.next()),
            Children::Function {
                parameters,
                result,
                effects,
            } => {
                if let Some((label, value)) = parameters.next() {
                    self.text(label, 20)?;
                    return Ok(Some(value));
                }
                if let Some(result) = result.take() {
                    return Ok(Some(result));
                }
                if let Some(effects) = effects.take() {
                    // This exact tail follows every parameter and result visit.
                    // It admits the unchanged legacy vocabulary construction.
                    self.tick(64)?;
                    for (index, name) in rava_core::EFFECT_NAMES.iter().enumerate() {
                        self.tick(1)?;
                        if effects & (1 << index) != 0 {
                            self.text(name, 20)?;
                        }
                    }
                }
                Ok(None)
            }
        }
    }
    #[inline(never)]
    fn named<'ty>(
        &mut self,
        name: &str,
        arguments: &'ty [Ty],
    ) -> Result<Children<'ty>, Diagnostic> {
        let checker = self.checker;
        // The solver's retained-name copy and prefix classification are admitted
        // before rule/nominal lookup or any argument traversal.
        self.text(name, 4)?;
        if let Some(rule_name) = name.strip_prefix("$Validated:") {
            self.tick(2)?;
            if arguments.len() != 1 {
                return Err(failure(
                    "A checked Validated type needs one value argument.",
                    self.span,
                ));
            }
            // Each tree is searched here and once again by the unchanged
            // projector. The symbol tuple also compares its scalar kind.
            self.name_lookup(checker.rules.len(), rule_name)?;
            self.name_lookup(checker.rules.len(), rule_name)?;
            let rule = checker
                .rules
                .get(rule_name)
                .ok_or_else(|| failure("The checked rule identity is unavailable.", self.span))?;
            self.name_lookup(checker.standard_intrinsics.symbols.len(), rule_name)?;
            let key = self.rule_origin(rule_name)?;
            self.key(&key.key)?;
            self.text(&rule.fingerprint, 20)?;
            return Ok(Children::One(Some(&arguments[0])));
        }
        self.name_lookup(checker.standard_intrinsics.declarations.len(), name)?;
        self.name_lookup(checker.standard_intrinsics.declarations.len(), name)?;
        let origin = checker.standard_intrinsics.declarations.get(name);
        if name == crate::standard_intrinsics::ARGUMENTS_KERNEL {
            self.tick(1)?;
            if !arguments.is_empty() {
                return Err(failure(
                    "The compiled Arguments carrier needs zero type arguments.",
                    self.span,
                ));
            }
            let origin = origin
                .ok_or_else(|| failure("Arguments has no admitted Standard origin.", self.span))?;
            self.key(&origin.key)?;
            self.text("Arguments", 20)?;
            // The original projector has this compiled zero-argument carrier.
            self.tick(1)?;
            return Ok(Children::Empty);
        }
        if let Some(origin) = origin {
            self.key(&origin.key)?;
        } else {
            self.tick(2)?;
            let shape = rava_core::resources::SHAPES
                .len()
                .saturating_mul(name.len().saturating_mul(2).saturating_add(2));
            let builtin = shape.saturating_add(
                64usize.saturating_mul(name.len().saturating_mul(2).saturating_add(2)),
            );
            // One arity query here plus the later original arity query. The
            // original core_kind/resource opacity searches remain independent.
            self.tick(builtin.saturating_mul(2))?;
            if builtin_arity(name).is_none() {
                return Err(failure(
                    "A named type has no checked declaration identity.",
                    self.span,
                ));
            }
            self.tick(shape.saturating_mul(2).saturating_add(
                4usize.saturating_mul(name.len().saturating_mul(2).saturating_add(2)),
            ))?;
            self.core_key(name)?;
        }
        Ok(Children::Arguments(arguments.iter()))
    }
}
