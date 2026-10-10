//! Omit only a source-attested generated entry's redundant independent root.
use super::*;
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};

type ParameterPairs<'a> = std::iter::Enumerate<
    std::iter::Zip<
        std::iter::Zip<std::slice::Iter<'a, Parameter>, std::slice::Iter<'a, Parameter>>,
        std::slice::Iter<'a, (String, Expr)>,
    >,
>;

// Every recursive comparison frame has two borrowed types, list cursors, a
// depth, node cursor and fallible return slot. No type is cloned or resolved.
pub(super) fn workspace() -> usize {
    (MAX_TYPE_DEPTH + 1)
        * size_of::<(
            [&Ty; 4],
            [usize; 4],
            &mut usize,
            &mut Transfer<'_, '_, '_, '_>,
            Span,
            [std::slice::Iter<'_, Ty>; 2],
            [std::slice::Iter<'_, (String, Ty)>; 2],
            Result<bool, Diagnostic>,
        )>()
        + size_of::<(
            [Option<TaskFunction<'_, '_>>; 2],
            [&Function; 2],
            [&SymbolKey; 2],
            [&str; 4],
            [&source_origins::CheckedOrigin; 2],
            [&Expr; 2],
            &Binding,
            [Span; 3],
            std::collections::btree_map::Iter<
                '_,
                String,
                crate::standard_intrinsics::DeclarationOrigin,
            >,
            std::slice::Iter<'_, TaskFunction<'_, '_>>,
            ParameterPairs<'_>,
            [std::slice::Iter<'_, String>; 2],
            [usize; 8],
            [bool; 4],
            Result<bool, Diagnostic>,
        )>()
}

impl Transfer<'_, '_, '_, '_> {
    fn forwarding_text(&mut self, left: &str, right: &str, at: Span) -> Result<bool, Diagnostic> {
        self.charge(2, at)?;
        if left.len() != right.len() {
            return Ok(false);
        }
        self.charge(left.len(), at)?;
        Ok(left == right)
    }

    fn forwarding_module(
        &mut self,
        left: &ModuleIdentity,
        right: &ModuleIdentity,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(2, at)?;
        Ok(match (left, right) {
            (ModuleIdentity::Project { domain: a }, ModuleIdentity::Project { domain: b }) => {
                self.forwarding_text(a, b, at)?
            }
            (
                ModuleIdentity::Local {
                    instance: a,
                    domain: x,
                },
                ModuleIdentity::Local {
                    instance: b,
                    domain: y,
                },
            )
            | (
                ModuleIdentity::Published {
                    instance: a,
                    domain: x,
                },
                ModuleIdentity::Published {
                    instance: b,
                    domain: y,
                },
            )
            | (
                ModuleIdentity::Standard {
                    bundle_digest: a,
                    domain: x,
                },
                ModuleIdentity::Standard {
                    bundle_digest: b,
                    domain: y,
                },
            ) => self.forwarding_text(a, b, at)? && self.forwarding_text(x, y, at)?,
            (
                ModuleIdentity::Core { catalog_digest: a },
                ModuleIdentity::Core { catalog_digest: b },
            ) => self.forwarding_text(a, b, at)?,
            (
                ModuleIdentity::Standalone { domain: a },
                ModuleIdentity::Standalone { domain: b },
            ) => match (a, b) {
                (Some(a), Some(b)) => self.forwarding_text(a, b, at)?,
                (None, None) => true,
                _ => false,
            },
            _ => false,
        })
    }

    fn forwarding_symbol(
        &mut self,
        left: &SymbolKey,
        right: &SymbolKey,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(3, at)?;
        if left.kind != right.kind
            || left.name.len() != right.name.len()
            || !self.forwarding_module(&left.module, &right.module, at)?
        {
            return Ok(false);
        }
        for (a, b) in left.name.iter().zip(&right.name) {
            self.charge(1, at)?;
            if !self.forwarding_text(a, b, at)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn forwarding_type(
        &mut self,
        left: &Ty,
        right: &Ty,
        depth: usize,
        nodes: &mut usize,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(4, at)?;
        if depth >= MAX_TYPE_DEPTH || *nodes >= MAX_MATERIALIZED_TYPE_NODES {
            return Ok(false);
        }
        *nodes += 1;
        Ok(match (left, right) {
            (Ty::Int, Ty::Int)
            | (Ty::Number, Ty::Number)
            | (Ty::String, Ty::String)
            | (Ty::Bool, Ty::Bool)
            | (Ty::Unit, Ty::Unit)
            | (Ty::Never, Ty::Never) => true,
            (Ty::Var(a), Ty::Var(b)) => a == b,
            (Ty::Rigid { id: a, name: x }, Ty::Rigid { id: b, name: y }) => {
                a == b && self.forwarding_text(x, y, at)?
            }
            (Ty::Named(a, xs), Ty::Named(b, ys)) => {
                self.charge(1, at)?;
                if xs.len() != ys.len() || !self.forwarding_text(a, b, at)? {
                    return Ok(false);
                }
                for (x, y) in xs.iter().zip(ys) {
                    self.charge(1, at)?;
                    if !self.forwarding_type(x, y, depth + 1, nodes, at)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Ty::Function(xs, x, e), Ty::Function(ys, y, f)) => {
                self.charge(2, at)?;
                if e != f || xs.len() != ys.len() {
                    return Ok(false);
                }
                for ((a, x), (b, y)) in xs.iter().zip(ys) {
                    self.charge(1, at)?;
                    if !self.forwarding_text(a, b, at)?
                        || !self.forwarding_type(x, y, depth + 1, nodes, at)?
                    {
                        return Ok(false);
                    }
                }
                self.forwarding_type(x, y, depth + 1, nodes, at)?
            }
            _ => false,
        })
    }

    pub(super) fn generated_entry_forwarder(
        &mut self,
        index: usize,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(3, at)?;
        let wrapper = self.roots[index];
        let body = wrapper.body();
        let Some(origin) = &body.source_origin else {
            return Ok(false);
        };
        self.charge(5, at)?;
        if !matches!(
            origin.derivation,
            SourceDerivation::SourceLowering { ordinal: 0 }
        ) || origin.declaration.kind != SymbolKind::Function
            || !origin.rigids.is_empty()
            || body.lambda
        {
            return Ok(false);
        }
        // Iterating the tiny attestation map avoids uncharged BTree string work.
        let mut attested = false;
        for (name, entry) in &wrapper.view.checker().standard_intrinsics.entry_origins {
            self.charge(1, at)?;
            if self.forwarding_text(name, &body.name, at)? {
                attested = self.forwarding_symbol(&entry.key, &origin.declaration, at)?;
                break;
            }
        }
        if !attested {
            return Ok(false);
        }
        self.charge(4, at)?;
        let [Statement::Return(expression)] = body.body.as_slice() else {
            return Ok(false);
        };
        let Kind::Call {
            target: Target::Named(ordinal, actuals),
            arguments,
        } = &expression.kind
        else {
            return Ok(false);
        };
        if !actuals.is_empty() {
            return Ok(false);
        }
        // A Body root cannot itself be omitted by this rule. Its earlier seed
        // therefore completed successfully before this qualification is reached.
        self.charge(2, at)?;
        let Some(Some(selected)) = wrapper.view.checker().functions.get(*ordinal) else {
            return Ok(false);
        };
        let mut target = None;
        for prior in &self.roots[..index] {
            self.charge(3, at)?;
            if prior.key().row == wrapper.key().row && std::ptr::eq(prior.body(), selected) {
                target = Some(*prior);
                break;
            }
        }
        let Some(target) = target else {
            return Ok(false);
        };
        let other = target.body();
        let Some(target_origin) = &other.source_origin else {
            return Ok(false);
        };
        self.charge(8, at)?;
        if !matches!(target_origin.derivation, SourceDerivation::Body)
            || !target_origin.rigids.is_empty()
            || other.lambda
            || other.signature.effects & 128 == 0
            || origin.declaration_span != target_origin.declaration_span
            || origin.source.file != target_origin.source.file
            || origin.source.revision != target_origin.source.revision
            || !self.forwarding_text(
                &origin.source.content_digest,
                &target_origin.source.content_digest,
                at,
            )?
            || !self.forwarding_symbol(&origin.declaration, &target_origin.declaration, at)?
        {
            return Ok(false);
        }
        self.charge(13, at)?;
        if !body.captures.is_empty()
            || !other.captures.is_empty()
            || !body.signature.rigids.is_empty()
            || !other.signature.rigids.is_empty()
            || !body.signature.generic_names.is_empty()
            || !other.signature.generic_names.is_empty()
            || !body.signature.constraints.is_empty()
            || !other.signature.constraints.is_empty()
            || body.signature.effects != other.signature.effects
            || body.parameters.len() != other.parameters.len()
            || arguments.len() != body.parameters.len()
            || body.signature.parameters.len() != body.parameters.len()
            || other.signature.parameters.len() != other.parameters.len()
        {
            return Ok(false);
        }
        let mut nodes = 0;
        for (i, ((parameter, original), (label, argument))) in body
            .parameters
            .iter()
            .zip(&other.parameters)
            .zip(arguments)
            .enumerate()
        {
            self.charge(5, at)?;
            let Kind::Binding(binding) = &argument.kind else {
                return Ok(false);
            };
            if binding.id != parameter.binding.id
                || !self.forwarding_text(&parameter.label, &original.label, at)?
                || !self.forwarding_text(label, &original.label, at)?
                || !self.forwarding_text(&body.signature.parameters[i].0, label, at)?
                || !self.forwarding_text(&other.signature.parameters[i].0, label, at)?
                || !self.forwarding_type(
                    &parameter.binding.ty,
                    &original.binding.ty,
                    0,
                    &mut nodes,
                    at,
                )?
                || !self.forwarding_type(&parameter.binding.ty, &binding.ty, 0, &mut nodes, at)?
                || !self.forwarding_type(&parameter.binding.ty, &argument.ty, 0, &mut nodes, at)?
                || !self.forwarding_type(
                    &parameter.binding.ty,
                    &body.signature.parameters[i].1,
                    0,
                    &mut nodes,
                    at,
                )?
                || !self.forwarding_type(
                    &original.binding.ty,
                    &other.signature.parameters[i].1,
                    0,
                    &mut nodes,
                    at,
                )?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
