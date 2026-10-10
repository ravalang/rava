//! Complete equality borrows the admitted canonical form and its original owner.
use super::*;
use crate::elaboration::checked_rows::imports::{core_facts_with_work, core_facts_workspace_bytes};
use crate::elaboration::{Checker, type_diagnostics};
use crate::standard_intrinsics::DeclarationOrigin;
use std::{collections::btree_map, slice};

enum Frame<'a> {
    Pair(&'a Ty, Expected<'a>, usize),
    Arguments(slice::Iter<'a, Ty>, slice::Iter<'a, InlineType>, usize),
    Parameters(
        slice::Iter<'a, (String, Ty)>,
        slice::Iter<'a, InlineParameter>,
        usize,
    ),
}
struct Comparison<'a, 'm, 'w> {
    checker: &'a Checker<'m>,
    owner: &'a SymbolKey,
    parameters: &'a [usize],
    at: Span,
    charge: &'w mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    nodes: usize,
}

pub(super) fn equal(
    member: CheckedFunctionRef<'_>,
    ty: &Ty,
    expected: Expected<'_>,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    compare(
        member.view().checker(),
        &member.origin().declaration,
        &member.origin().rigids,
        ty,
        expected,
        at,
        charge,
    )
}

#[allow(clippy::too_many_arguments)] // Exact borrowed canonical authority is explicit for the oracle fixtures.
fn compare(
    checker: &Checker<'_>,
    owner: &SymbolKey,
    parameters: &[usize],
    ty: &Ty,
    expected: Expected<'_>,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    let mut visit = Comparison {
        checker,
        owner,
        parameters,
        at,
        charge,
        nodes: 0,
    };
    if !visit.parameters()? {
        return Ok(false);
    }
    let mut frames: [Option<Frame<'_>>; FRAMES] = [const { None }; FRAMES];
    frames[0] = Some(Frame::Pair(ty, expected, 0));
    let mut length = 1;
    loop {
        visit.tick(4)?;
        if length == 0 {
            return Ok(true);
        }
        length -= 1;
        match frames[length].take().expect("bounded borrowed comparison") {
            Frame::Arguments(mut actual, mut expected, depth) => {
                if let Some(ty) = actual.next() {
                    let value = expected.next().expect("equal admitted argument counts");
                    frames[length] = Some(Frame::Arguments(actual, expected, depth));
                    frames[length + 1] = Some(Frame::Pair(ty, Expected::Inline(value), depth));
                    length += 2;
                }
            }
            Frame::Parameters(mut actual, mut expected, depth) => {
                if let Some((label, ty)) = actual.next() {
                    let value = expected.next().expect("equal admitted parameter counts");
                    if text_compare(label, &value.label, visit.charge)? != Ordering::Equal {
                        return Ok(false);
                    }
                    frames[length] = Some(Frame::Parameters(actual, expected, depth));
                    frames[length + 1] = Some(Frame::Pair(ty, Expected::Inline(&value.ty), depth));
                    length += 2;
                }
            }
            Frame::Pair(ty, expected, depth) => {
                visit.node(depth)?;
                if let Ty::Var(id) = ty {
                    visit.tick(3)?;
                    let Some(value) = checker
                        .solver
                        .retained_variables()
                        .get(*id)
                        .and_then(Option::as_ref)
                    else {
                        return Ok(false);
                    };
                    frames[length] = Some(Frame::Pair(value, expected, depth + 1));
                    length += 1;
                    continue;
                }
                if let Some(name) = primitive(ty) {
                    let same = match expected {
                        Expected::Inline(value) => primitive_form(value, name, visit.charge)?,
                        Expected::Bool => {
                            visit.tick(1)?;
                            name == "Bool"
                        }
                    };
                    if !same {
                        return Ok(false);
                    }
                    continue;
                }
                let Expected::Inline(expected) = expected else {
                    return Ok(false);
                };
                match (ty, expected) {
                    (Ty::Rigid { id, .. }, InlineType::Parameter { owner, ordinal }) => {
                        if visit.parameter(*id)? != Some(*ordinal)
                            || key_compare(visit.owner, owner, visit.charge)? != Ordering::Equal
                        {
                            return Ok(false);
                        }
                    }
                    (
                        Ty::Function(parameters, result, effects),
                        InlineType::Function {
                            parameters: expected,
                            result: expected_result,
                            effects: expected_effects,
                        },
                    ) => {
                        visit.tick(4)?;
                        if parameters.len() != expected.len()
                            || parameters.len() > 256
                            || !visit.effects(*effects, expected_effects)?
                        {
                            return Ok(false);
                        }
                        frames[length] = Some(Frame::Pair(
                            result,
                            Expected::Inline(expected_result),
                            depth + 1,
                        ));
                        frames[length + 1] = Some(Frame::Parameters(
                            parameters.iter(),
                            expected.iter(),
                            depth + 1,
                        ));
                        length += 2;
                    }
                    (Ty::Named(name, arguments), expected) => {
                        // Classify only this fixed prefix before borrowing the
                        // retained original name. Its complete key is compared below.
                        visit.tick("$Validated:".len() + 2)?;
                        if let Some(name) = name.strip_prefix("$Validated:") {
                            let InlineType::Validated {
                                value,
                                rule: expected_rule,
                                fingerprint,
                            } = expected
                            else {
                                return Ok(false);
                            };
                            visit.tick(2)?;
                            if arguments.len() != 1 {
                                return Ok(false);
                            }
                            visit.name_lookup(checker.rules.len(), name)?;
                            let Some(rule) = checker.rules.get(name) else {
                                return Ok(false);
                            };
                            let Some(origin) = visit.rule_origin(name)? else {
                                return Ok(false);
                            };
                            if key_compare(&origin.key, expected_rule, visit.charge)?
                                != Ordering::Equal
                                || text_compare(&rule.fingerprint, fingerprint, visit.charge)?
                                    != Ordering::Equal
                            {
                                return Ok(false);
                            }
                            frames[length] = Some(Frame::Pair(
                                &arguments[0],
                                Expected::Inline(value),
                                depth + 1,
                            ));
                            length += 1;
                        } else {
                            let InlineType::Named {
                                declaration,
                                arguments: expected,
                                opaque,
                            } = expected
                            else {
                                return Ok(false);
                            };
                            visit.name_lookup(
                                checker.standard_intrinsics.declarations.len(),
                                name,
                            )?;
                            let origin = checker.standard_intrinsics.declarations.get(name);
                            // One charged comparison, against the carrier kernel
                            // this name could be (the Arguments kernel otherwise).
                            let kernel = crate::standard_intrinsics::carrier_of(name)
                                .map(crate::standard_intrinsics::kernel_binding)
                                .unwrap_or(crate::standard_intrinsics::ARGUMENTS_KERNEL);
                            if text_compare(name, kernel, visit.charge)? == Ordering::Equal {
                                visit.tick(5)?;
                                let Some(origin) = origin else {
                                    return Ok(false);
                                };
                                if !arguments.is_empty()
                                    || !expected.is_empty()
                                    || !*opaque
                                    || !visit.renamed_arguments(&origin.key, declaration)?
                                {
                                    return Ok(false);
                                }
                                continue;
                            }
                            visit.tick(5)?;
                            if arguments.len() != expected.len() {
                                return Ok(false);
                            }
                            let same = if let Some(origin) = origin {
                                let original_opaque = !origin.public
                                    && matches!(origin.key.module, ModuleIdentity::Standard { .. });
                                original_opaque == *opaque
                                    && key_compare(&origin.key, declaration, visit.charge)?
                                        == Ordering::Equal
                            } else {
                                visit.core_named(name, declaration, *opaque)?
                            };
                            if !same {
                                return Ok(false);
                            }
                            frames[length] = Some(Frame::Arguments(
                                arguments.iter(),
                                expected.iter(),
                                depth + 1,
                            ));
                            length += 1;
                        }
                    }
                    _ => return Ok(false),
                }
            }
        }
    }
}

// A requirement parameter has no owned canonical payload. Any other root
// retains the existing complete projector and its original diagnostic authority.
pub(super) fn ordinal(
    member: CheckedFunctionRef<'_>,
    ty: &Ty,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    let mut visit = Comparison {
        checker: member.view().checker(),
        owner: &member.origin().declaration,
        parameters: &member.origin().rigids,
        at,
        charge,
        nodes: 0,
    };
    if !visit.parameters()? {
        return Ok(None);
    }
    let mut ty = ty;
    let mut depth = 0;
    loop {
        visit.node(depth)?;
        match ty {
            Ty::Var(id) => {
                visit.tick(3)?;
                let Some(value) = visit
                    .checker
                    .solver
                    .retained_variables()
                    .get(*id)
                    .and_then(Option::as_ref)
                else {
                    return Ok(None);
                };
                ty = value;
                depth += 1;
            }
            Ty::Rigid { id, .. } => return visit.parameter(*id),
            _ => return Ok(None),
        }
    }
}

impl<'a> Comparison<'a, '_, '_> {
    fn tick(&mut self, steps: usize) -> Result<(), Diagnostic> {
        (self.charge)(steps)
    }
    fn node(&mut self, depth: usize) -> Result<(), Diagnostic> {
        self.tick(5)?;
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
                self.at,
            ));
        }
        Ok(())
    }
    fn parameters(&mut self) -> Result<bool, Diagnostic> {
        self.tick(2)?;
        if self.parameters.len() > 256 {
            return Ok(false);
        }
        for (index, parameter) in self.parameters.iter().enumerate() {
            for prior in &self.parameters[..index] {
                self.tick(1)?;
                if parameter == prior {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
    fn parameter(&mut self, id: usize) -> Result<Option<usize>, Diagnostic> {
        for (ordinal, parameter) in self.parameters.iter().enumerate() {
            self.tick(2)?;
            if *parameter == id {
                return Ok(Some(ordinal));
            }
        }
        Ok(None)
    }
    fn name_lookup(&mut self, count: usize, name: &str) -> Result<(), Diagnostic> {
        self.tick(2)?;
        self.tick(
            crate::package::interface::admission::btree_comparisons(count)
                .saturating_mul(name.len().saturating_mul(2).saturating_add(4))
                .saturating_add(2),
        )
    }
    fn rule_origin(&mut self, name: &str) -> Result<Option<&'a DeclarationOrigin>, Diagnostic> {
        self.tick(2)?;
        let symbols = &self.checker.standard_intrinsics.symbols;
        self.tick(
            crate::package::interface::admission::btree_comparisons(symbols.len())
                .saturating_mul(4)
                .saturating_add(2),
        )?;
        let mut candidates = symbols.range((SymbolKind::Rule, String::new())..);
        loop {
            self.tick(2)?;
            let Some(((kind, candidate), origin)) = candidates.next() else {
                return Ok(None);
            };
            if *kind != SymbolKind::Rule {
                return Ok(None);
            }
            match text_compare(candidate, name, self.charge)? {
                Ordering::Less => {}
                Ordering::Equal => return Ok(Some(origin)),
                Ordering::Greater => return Ok(None),
            }
        }
    }
    fn effects(&mut self, effects: u16, expected: &[String]) -> Result<bool, Diagnostic> {
        self.tick(4)?;
        if effects & !rava_core::KNOWN_EFFECT_BITS != 0
            || expected.len() != effects.count_ones() as usize
        {
            return Ok(false);
        }
        let mut values = [""; rava_core::EFFECT_NAMES.len()];
        let mut length = 0;
        for (index, name) in rava_core::EFFECT_NAMES.iter().enumerate() {
            self.tick(2)?;
            if effects & (1 << index) != 0 {
                values[length] = *name;
                length += 1;
            }
        }
        // Eight static vocabulary names bound the comparison sort without an
        // owned effect vector. Admit every hidden string comparison first.
        self.tick(
            length
                .saturating_mul(length)
                .saturating_mul(24)
                .saturating_add(2),
        )?;
        values[..length].sort_unstable();
        for (actual, expected) in values[..length].iter().zip(expected) {
            if text_compare(actual, expected, self.charge)? != Ordering::Equal {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn core_named(
        &mut self,
        name: &str,
        expected: &SymbolKey,
        opaque: bool,
    ) -> Result<bool, Diagnostic> {
        let Some(facts) = core_facts_with_work(name, &mut |count| (self.charge)(count))? else {
            return Ok(false);
        };
        self.tick(7)?;
        let ModuleIdentity::Core { catalog_digest } = &expected.module else {
            return Ok(false);
        };
        Ok(facts.opaque == opaque
            && expected.kind == facts.kind
            && expected.name.len() == 1
            && text_compare(
                catalog_digest,
                rava_stdlib::CORE_CATALOG_DIGEST,
                self.charge,
            )? == Ordering::Equal
            && text_compare(&expected.name[0], name, self.charge)? == Ordering::Equal)
    }
    fn renamed_arguments(
        &mut self,
        original: &SymbolKey,
        expected: &SymbolKey,
    ) -> Result<bool, Diagnostic> {
        self.tick(4)?;
        if expected.kind != SymbolKind::Alias || expected.name.len() != 1 {
            return Ok(false);
        }
        Ok(
            module_equal(&original.module, &expected.module, self.charge)?
                && text_compare(&expected.name[0], "Arguments", self.charge)? == Ordering::Equal,
        )
    }
}

fn module_equal(
    left: &ModuleIdentity,
    right: &ModuleIdentity,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    charge(5)?;
    let pairs = match (left, right) {
        (ModuleIdentity::Project { domain: a }, ModuleIdentity::Project { domain: b }) => {
            [(Some(a.as_str()), Some(b.as_str())), (None, None)]
        }
        (ModuleIdentity::Standalone { domain: a }, ModuleIdentity::Standalone { domain: b }) => {
            [(a.as_deref(), b.as_deref()), (None, None)]
        }
        (
            ModuleIdentity::Local {
                instance: a,
                domain: ad,
            },
            ModuleIdentity::Local {
                instance: b,
                domain: bd,
            },
        )
        | (
            ModuleIdentity::Published {
                instance: a,
                domain: ad,
            },
            ModuleIdentity::Published {
                instance: b,
                domain: bd,
            },
        ) => [
            (Some(a.as_str()), Some(b.as_str())),
            (Some(ad.as_str()), Some(bd.as_str())),
        ],
        (
            ModuleIdentity::Standard {
                bundle_digest: a,
                domain: ad,
            },
            ModuleIdentity::Standard {
                bundle_digest: b,
                domain: bd,
            },
        ) => [
            (Some(a.as_str()), Some(b.as_str())),
            (Some(ad.as_str()), Some(bd.as_str())),
        ],
        (
            ModuleIdentity::Core { catalog_digest: a },
            ModuleIdentity::Core { catalog_digest: b },
        ) => [(Some(a.as_str()), Some(b.as_str())), (None, None)],
        _ => return Ok(false),
    };
    for (a, b) in pairs {
        charge(1)?;
        match (a, b) {
            (Some(a), Some(b)) if text_compare(a, b, charge)? == Ordering::Equal => {}
            (None, None) => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

type Workspace<'a> = (
    [Option<Frame<'a>>; FRAMES],
    Frame<'a>,
    Comparison<'a, 'a, 'a>,
    CheckedFunctionRef<'a>,
    [Option<&'a Ty>; 2],
    Option<&'a DeclarationOrigin>,
    btree_map::Range<'a, (SymbolKind, String), DeclarationOrigin>,
    std::ops::RangeFrom<(SymbolKind, String)>,
    [&'a str; rava_core::EFFECT_NAMES.len()],
    [(Option<&'a str>, Option<&'a str>); 2],
    [&'a SymbolKey; 2],
    [usize; 12],
    Result<bool, Diagnostic>,
    Result<Option<usize>, Diagnostic>,
    Result<Option<&'a DeclarationOrigin>, Diagnostic>,
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>() + core_facts_workspace_bytes()
}

#[cfg(test)]
mod tests;
