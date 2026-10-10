//! Fresh receiving types project through their exact predeclared inventory.
use super::*;
use crate::package::local::LinkedSymbols;
use rava_source::identity::InlineParameter;
use std::cmp::Ordering;

mod borrowed;

pub(in crate::elaboration::checked_rows) struct ReceivingProjection<'context, 'a, 'm> {
    context: &'context TypeRebinding<'a, 'm>,
    nominals: Vec<usize>,
    rules: Vec<usize>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}

pub(in crate::elaboration::checked_rows) struct ReceivingRowType {
    value: InlineType,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}

// Both fallible sort cursors and the candidate/result coexist with the admitted
// index backing. Every recursive projection level retains its partly built
// form, key, vector and Result beside the next child's output.
const INDEX_WORKSPACE: usize = size_of::<Budget>()
    + size_of::<Result<ReceivingProjection<'static, 'static, 'static>, Diagnostic>>()
    + 2 * size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
    + 2 * size_of::<Vec<usize>>()
    + 16 * size_of::<usize>()
    + SORT_WORKSPACE;
const PROJECT_WORKSPACE: usize = size_of::<Budget>()
    + size_of::<Projector<'static, 'static, 'static, 'static, 'static>>()
    + size_of::<Result<ReceivingRowType, Diagnostic>>()
    + SORT_WORKSPACE
    + core_facts_workspace_bytes()
    + MAX_TYPE_DEPTH
        * (size_of::<&Ty>()
            + size_of::<InlineType>()
            + size_of::<SymbolKey>()
            + size_of::<ModuleIdentity>()
            + size_of::<InlineParameter>()
            + size_of::<String>()
            + size_of::<Vec<InlineType>>()
            + size_of::<Vec<InlineParameter>>()
            + size_of::<Vec<String>>()
            + size_of::<Result<InlineType, Diagnostic>>()
            + size_of::<[usize; 8]>());

// One admitted heap sort is live after all nested type construction returns.
// Its control/swap frames and sized callback adapter retain only fixed headers.
type SortWorkspace<'a> = (
    &'a mut [usize],
    &'a mut [String],
    [usize; 8],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Ordering,
    Result<Ordering, Diagnostic>,
    Result<(), Diagnostic>,
);
const SORT_WORKSPACE: usize = size_of::<SortWorkspace<'static>>();

impl<'a, 'm> TypeRebinding<'a, 'm> {
    pub(in crate::elaboration::checked_rows) fn receiving_projection<'context>(
        &'context self,
        at: Span,
        retained: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<ReceivingProjection<'context, 'a, 'm>, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, at, "receiving projection metadata bytes");
        budget.reserve(retained)?;
        budget.reserve(size_of::<ReceivingProjection<'_, '_, '_>>() + INDEX_WORKSPACE)?;
        charge(1)?;
        #[cfg(test)]
        if !matches!(self.rigids, RigidAuthority::Imported { .. }) {
            return Err(invalid(
                at,
                "Receiving projection needs its predeclared imported identity authority.",
            ));
        }
        charge(2)?;
        let mut nominals = budget.vector(self.nominals.len())?;
        let mut rules = budget.vector(self.rules.len())?;
        for index in 0..self.nominals.len() {
            charge(1)?;
            nominals.push(index);
        }
        for index in 0..self.rules.len() {
            charge(1)?;
            rules.push(index);
        }
        sort(&mut nominals, charge, |left, right, charge| {
            charge(2)?;
            compare(
                self.nominals[*left].name,
                self.nominals[*right].name,
                charge,
            )
        })?;
        sort(&mut rules, charge, |left, right, charge| {
            charge(2)?;
            compare(self.rules[*left].name, self.rules[*right].name, charge)
        })?;
        for pair in nominals.windows(2) {
            charge(2)?;
            if compare(
                self.nominals[pair[0]].name,
                self.nominals[pair[1]].name,
                charge,
            )? == Ordering::Equal
            {
                return Err(invalid(at, "An imported nominal needs one receiving name."));
            }
        }
        for pair in rules.windows(2) {
            charge(2)?;
            if compare(self.rules[pair[0]].name, self.rules[pair[1]].name, charge)?
                == Ordering::Equal
            {
                return Err(invalid(at, "An imported rule needs one receiving name."));
            }
        }
        budget.release(INDEX_WORKSPACE);
        Ok(ReceivingProjection {
            context: self,
            nominals,
            rules,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
}

impl ReceivingProjection<'_, '_, '_> {
    pub(in crate::elaboration::checked_rows) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration::checked_rows) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    /// The expected complete form has already passed callable header admission.
    /// Every false result retains the caller's ordinary owned projection fallback.
    #[allow(clippy::too_many_arguments)] // Exact receiving authority and both existing ledgers stay explicit.
    pub(in crate::elaboration::checked_rows) fn equal_with_work(
        &self,
        value: &Ty,
        expected: &InlineType,
        owner: &SymbolKey,
        parameters: &[usize],
        at: Span,
        budget: &mut Budget,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        let workspace = borrowed::workspace_bytes();
        budget.reserve(workspace)?;
        let equal = {
            let mut projector = Projector {
                operation: self,
                owner,
                parameters,
                at,
                budget,
                charge,
                nodes: 0,
            };
            projector.parameters()?;
            projector.equal(value, expected)?
        };
        budget.release(workspace);
        Ok(equal)
    }
    pub(in crate::elaboration::checked_rows) fn project_with_work(
        &self,
        value: &Ty,
        owner: &SymbolKey,
        parameters: &[usize],
        at: Span,
        retained: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<ReceivingRowType, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, at, "receiving canonical type metadata bytes");
        budget.reserve(retained)?;
        budget.reserve(size_of::<ReceivingRowType>() + PROJECT_WORKSPACE)?;
        let value = {
            let mut projector = Projector {
                operation: self,
                owner,
                parameters,
                at,
                budget: &mut budget,
                charge,
                nodes: 0,
            };
            projector.parameters()?;
            projector.ty(value, 0)?
        };
        canonical_work(&value, charge, at)?;
        value.encoded_len(65_536).map_err(|error| match error {
            rava_source::identity::IdentityError::Limit => crate::package::diagnostics::limit(
                "receiving canonical type bytes",
                65_536,
                65_537,
                Some(at),
            ),
            _ => invalid(
                at,
                "The receiving type must retain its bounded canonical form.",
            ),
        })?;
        budget.release(PROJECT_WORKSPACE);
        Ok(ReceivingRowType {
            value,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
}

impl ReceivingRowType {
    pub(in crate::elaboration::checked_rows) fn value(&self) -> &InlineType {
        &self.value
    }
    pub(in crate::elaboration::checked_rows) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration::checked_rows) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

/// Byte-prefix admission precedes every inspected pair and final length order.
fn compare(
    left: &str,
    right: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(2)?;
    let (left, right) = (left.as_bytes(), right.as_bytes());
    for index in 0..left.len().min(right.len()) {
        charge(2)?;
        let order = left[index].cmp(&right[index]);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    charge(1)?;
    Ok(left.len().cmp(&right.len()))
}

/// The immutable name indices need no sorting scratch allocation.
fn sort<T>(
    values: &mut [T],
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    mut compare: impl FnMut(
        &T,
        &T,
        &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Ordering, Diagnostic>,
) -> Result<(), Diagnostic> {
    let mut sized_charge = |count| charge(count);
    LinkedSymbols::sort_with_work(values, &mut sized_charge, |left, right, charge| {
        compare(left, right, charge)
    })
}

struct Projector<'s, 'context, 'a, 'm, 'w> {
    operation: &'s ReceivingProjection<'context, 'a, 'm>,
    owner: &'s SymbolKey,
    parameters: &'s [usize],
    at: Span,
    budget: &'w mut Budget,
    charge: &'w mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    nodes: usize,
}
impl<'a> Projector<'_, '_, 'a, '_, '_> {
    fn parameters(&mut self) -> Result<(), Diagnostic> {
        (self.charge)(1)?;
        if self.parameters.len() > rava_core::MAX_PARAMETERS {
            return Err(invalid(
                self.at,
                "A receiving generic slice must retain its finite arity.",
            ));
        }
        let parameters = self.parameters;
        for (position, id) in parameters.iter().enumerate() {
            (self.charge)(1)?;
            self.rigid(*id)?;
            for previous in &parameters[..position] {
                (self.charge)(2)?;
                if previous == id {
                    return Err(invalid(self.at, "Receiving generic IDs must be unique."));
                }
            }
        }
        Ok(())
    }
    fn rigid(&mut self, id: usize) -> Result<&'a ReceivingRigid, Diagnostic> {
        (self.charge)(1)?;
        let values = match &self.operation.context.rigids {
            RigidAuthority::Imported { values, .. } => values,
            #[cfg(test)]
            RigidAuthority::Checker(_) => {
                return Err(invalid(
                    self.at,
                    "Receiving projection needs imported generic authority.",
                ));
            }
        };
        let values: &'a [ReceivingRigid] = values;
        let (mut start, mut end) = (0, values.len());
        while start < end {
            (self.charge)(3)?;
            let middle = start + (end - start) / 2;
            match values[middle].id.cmp(&id) {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => return Ok(&values[middle]),
            }
        }
        Err(invalid(
            self.at,
            "A receiving rigid needs its exact predeclared identity.",
        ))
    }
    fn text(&mut self, value: &str) -> Result<String, Diagnostic> {
        (self.charge)(1)?;
        let length = value.len();
        (self.charge)(length.saturating_add(1))?;
        self.budget.reserve(length)?;
        let mut result = String::new();
        result
            .try_reserve_exact(length)
            .map_err(|_| self.budget.failure(MAXIMUM.saturating_add(1)))?;
        self.budget
            .reserve(result.capacity().saturating_sub(length))?;
        result.push_str(value);
        Ok(result)
    }
    fn key(&mut self, value: &SymbolKey) -> Result<SymbolKey, Diagnostic> {
        (self.charge)(2)?;
        let module = match &value.module {
            ModuleIdentity::Project { domain } => ModuleIdentity::Project {
                domain: self.text(domain)?,
            },
            ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
                domain: domain
                    .as_deref()
                    .map(|value| self.text(value))
                    .transpose()?,
            },
            ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
                catalog_digest: self.text(catalog_digest)?,
            },
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => ModuleIdentity::Standard {
                bundle_digest: self.text(bundle_digest)?,
                domain: self.text(domain)?,
            },
        };
        let mut name = self.budget.vector(value.name.len())?;
        for part in &value.name {
            (self.charge)(1)?;
            name.push(self.text(part)?);
        }
        Ok(SymbolKey {
            module,
            kind: value.kind,
            name,
        })
    }
    fn core_key(&mut self, name: &str, kind: SymbolKind) -> Result<SymbolKey, Diagnostic> {
        (self.charge)(1)?;
        let mut names = self.budget.vector(1)?;
        names.push(self.text(name)?);
        Ok(SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: self.text(rava_stdlib::CORE_CATALOG_DIGEST)?,
            },
            kind,
            name: names,
        })
    }
    fn nominal(&mut self, name: &str) -> Result<Option<Nominal<'a>>, Diagnostic> {
        (self.charge)(1)?;
        let (mut start, mut end) = (0, self.operation.nominals.len());
        while start < end {
            (self.charge)(3)?;
            let middle = start + (end - start) / 2;
            let row = self.operation.context.nominals[self.operation.nominals[middle]];
            match compare(row.name, name, self.charge)? {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => return Ok(Some(row)),
            }
        }
        Ok(None)
    }
    fn rule(&mut self, name: &str) -> Result<Rule<'a>, Diagnostic> {
        (self.charge)(1)?;
        let (mut start, mut end) = (0, self.operation.rules.len());
        while start < end {
            (self.charge)(3)?;
            let middle = start + (end - start) / 2;
            let row = self.operation.context.rules[self.operation.rules[middle]];
            match compare(row.name, name, self.charge)? {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => return Ok(row),
            }
        }
        Err(invalid(
            self.at,
            "The receiving validation needs its exact checked rule.",
        ))
    }
    fn boxed(&mut self, value: InlineType) -> Result<Box<InlineType>, Diagnostic> {
        self.budget.reserve(size_of::<InlineType>())?;
        Ok(Box::new(value))
    }
    fn node(&mut self, depth: usize) -> Result<(), Diagnostic> {
        (self.charge)(1)?;
        self.nodes += 1;
        if depth >= MAX_TYPE_DEPTH || self.nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(crate::package::diagnostics::limit(
                if depth >= MAX_TYPE_DEPTH {
                    "receiving type depth"
                } else {
                    "receiving type nodes"
                },
                if depth >= MAX_TYPE_DEPTH {
                    (MAX_TYPE_DEPTH - 1) as u64
                } else {
                    MAX_MATERIALIZED_TYPE_NODES as u64
                },
                if depth >= MAX_TYPE_DEPTH {
                    depth as u64
                } else {
                    self.nodes as u64
                },
                Some(self.at),
            ));
        }
        Ok(())
    }
    #[inline(never)]
    fn ty(&mut self, value: &Ty, depth: usize) -> Result<InlineType, Diagnostic> {
        self.node(depth)?;
        let scalar = match value {
            Ty::Int => Some("Int"),
            Ty::Number => Some("Number"),
            Ty::String => Some("String"),
            Ty::Bool => Some("Bool"),
            Ty::Unit => Some("Unit"),
            Ty::Never => Some("Never"),
            _ => None,
        };
        if let Some(name) = scalar {
            return Ok(InlineType::Named {
                declaration: self.core_key(name, SymbolKind::Builtin)?,
                arguments: Vec::new(),
                opaque: false,
            });
        }
        match value {
            Ty::Var(_) => Err(invalid(
                self.at,
                "A receiving type must be fully determined.",
            )),
            Ty::Rigid { .. } => self.parameter(value),
            Ty::Function(..) => self.function(value, depth),
            Ty::Named(..) => self.named(value, depth),
            _ => unreachable!("scalar types handled before receiving projection"),
        }
    }
    #[inline(never)]
    fn parameter(&mut self, value: &Ty) -> Result<InlineType, Diagnostic> {
        let Ty::Rigid { id, name } = value else {
            unreachable!("receiving rigid dispatch")
        };
        let rigid = self.rigid(*id)?;
        if compare(name, &rigid.name, self.charge)? != Ordering::Equal {
            return Err(invalid(
                self.at,
                "A receiving rigid must retain its declared name.",
            ));
        }
        let mut ordinal = None;
        for (index, parameter) in self.parameters.iter().enumerate() {
            (self.charge)(2)?;
            if parameter == id {
                ordinal = Some(index);
                break;
            }
        }
        let ordinal = ordinal.ok_or_else(|| {
            invalid(
                self.at,
                "A receiving rigid needs this declaration's ordered parameter slice.",
            )
        })?;
        Ok(InlineType::Parameter {
            owner: self.key(self.owner)?,
            ordinal,
        })
    }
    #[inline(never)]
    fn function(&mut self, value: &Ty, depth: usize) -> Result<InlineType, Diagnostic> {
        let Ty::Function(parameters, result, flags) = value else {
            unreachable!("receiving function dispatch")
        };
        (self.charge)(2)?;
        if parameters.len() > rava_core::MAX_PARAMETERS || *flags & !0xff != 0 {
            return Err(invalid(
                self.at,
                "A receiving function must retain finite parameters and registered effects.",
            ));
        }
        let mut values = self.budget.vector(parameters.len())?;
        for (label, ty) in parameters {
            (self.charge)(1)?;
            values.push(InlineParameter {
                label: self.text(label)?,
                ty: self.ty(ty, depth + 1)?,
            });
        }
        let result = self.ty(result, depth + 1)?;
        let result = self.boxed(result)?;
        let mut effects = self.budget.vector(flags.count_ones() as usize)?;
        for (index, name) in rava_core::EFFECT_NAMES.iter().enumerate() {
            (self.charge)(1)?;
            if flags & (1 << index) != 0 {
                effects.push(self.text(name)?);
            }
        }
        // The fixed effect vocabulary shares the admitted heap controls,
        // complete String swaps and borrowed-prefix comparisons.
        sort(&mut effects, self.charge, |left, right, charge| {
            compare(left, right, charge)
        })?;
        Ok(InlineType::Function {
            parameters: values,
            result,
            effects,
        })
    }
    #[inline(never)]
    fn named(&mut self, value: &Ty, depth: usize) -> Result<InlineType, Diagnostic> {
        let Ty::Named(name, arguments) = value else {
            unreachable!("receiving nominal dispatch")
        };
        (self.charge)(2)?;
        (self.charge)(name.len().saturating_add(1))?;
        if let Some(name) = name.strip_prefix("$Validated:") {
            if arguments.len() != 1 {
                return Err(invalid(
                    self.at,
                    "A receiving validation needs exactly one value argument.",
                ));
            }
            let rule = self.rule(name)?;
            let key = self.key(rule.key)?;
            let fingerprint = self.text(rule.fingerprint)?;
            let value = self.ty(&arguments[0], depth + 1)?;
            return Ok(InlineType::Validated {
                value: self.boxed(value)?,
                rule: key,
                fingerprint,
            });
        }
        let (declaration, arity, opaque) = if let Some(nominal) = self.nominal(name)? {
            (self.key(nominal.key)?, nominal.arity, nominal.opaque)
        } else {
            let facts = core_facts_with_work(name, &mut |count| (self.charge)(count))?.ok_or_else(
                || {
                    invalid(
                        self.at,
                        "The receiving type needs its exact imported or Core declaration.",
                    )
                },
            )?;
            (self.core_key(name, facts.kind)?, facts.arity, facts.opaque)
        };
        (self.charge)(1)?;
        if arguments.len() != arity {
            return Err(invalid(
                self.at,
                "A receiving nominal must retain its checked arity.",
            ));
        }
        let mut values = self.budget.vector(arguments.len())?;
        for value in arguments {
            (self.charge)(1)?;
            values.push(self.ty(value, depth + 1)?);
        }
        Ok(InlineType::Named {
            declaration,
            arguments: values,
            opaque,
        })
    }
}

#[cfg(test)]
mod tests;
