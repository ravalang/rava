//! M05 source contracts; opaque storage is only materialized after source checking.
use super::*;
pub(super) fn ty(p: &rava_core::resources::Pattern, env: &BTreeMap<String, Ty>) -> Ty {
    if let Some(t) = env.get(&p.name) {
        return t.clone();
    }
    match p.name.as_str() {
        "Int" => Ty::Int,
        "Number" => Ty::Number,
        "String" => Ty::String,
        "Bool" => Ty::Bool,
        "Unit" => Ty::Unit,
        name if crate::standard_intrinsics::carrier_public(name).is_some() => {
            let carrier = crate::standard_intrinsics::carrier_public(name).unwrap();
            Ty::named(crate::standard_intrinsics::kernel_binding(carrier), vec![])
        }
        _ => Ty::named(&p.name, p.arguments.iter().map(|p| ty(p, env)).collect()),
    }
}
pub(super) fn semantic_shapes() -> &'static [rava_core::resources::Shape] {
    rava_core::resources::SHAPES
}
fn descriptor(name: &str) -> Option<&'static rava_core::resources::Shape> {
    semantic_shapes().iter().find(|shape| shape.name == name)
}
fn environment(shape: &rava_core::resources::Shape, args: &[Ty]) -> BTreeMap<String, Ty> {
    shape
        .generics
        .iter()
        .map(|s| s.to_string())
        .zip(args.iter().cloned())
        .collect()
}
pub(super) fn fields(name: &str, args: &[Ty], private: bool) -> Option<Vec<(String, Ty)>> {
    let s = descriptor(name)?;
    if s.kind == "variant" || s.kind == "opaque" && !private {
        return None;
    }
    let env = environment(s, args);
    Some(
        s.fields
            .iter()
            .map(|(n, t)| {
                (
                    n.to_string(),
                    ty(&rava_core::resources::Pattern::parse(t), &env),
                )
            })
            .collect(),
    )
}
pub(super) fn cases(name: &str, args: &[Ty]) -> Option<Vec<(String, Option<Ty>)>> {
    let s = descriptor(name)?;
    if s.kind != "variant" {
        return None;
    }
    let env = environment(s, args);
    Some(
        s.fields
            .iter()
            .map(|(n, t)| {
                (
                    n.to_string(),
                    if t.is_empty() {
                        None
                    } else {
                        Some(ty(&rava_core::resources::Pattern::parse(t), &env))
                    },
                )
            })
            .collect(),
    )
}
impl Checker<'_> {
    /// Descriptor names belong to the attested Standard bundle. Resolve those
    /// names through recorded declaration keys before they enter the solver.
    fn standard_type(
        &self,
        pattern: &rava_core::resources::Pattern,
        intrinsic: &crate::standard_intrinsics::StandardIntrinsic,
        variables: &BTreeMap<String, Ty>,
        span: Span,
    ) -> Result<Ty, Diagnostic> {
        if let Some(variable) = variables.get(&pattern.name) {
            return Ok(variable.clone());
        }
        if self.standard_intrinsics.linked_symbols.is_none() {
            return Ok(ty(pattern, variables));
        }
        let arguments = pattern
            .arguments
            .iter()
            .map(|p| self.standard_type(p, intrinsic, variables, span))
            .collect::<Result<Vec<_>, _>>()?;
        let carrier = crate::standard_intrinsics::carrier_public(&pattern.name);
        if !pattern.name.starts_with("Rava.") || carrier.is_some() {
            return Ok(match (pattern.name.as_str(), carrier) {
                ("Int", _) => Ty::Int,
                ("Number", _) => Ty::Number,
                ("String", _) => Ty::String,
                ("Bool", _) => Ty::Bool,
                ("Unit", _) => Ty::Unit,
                (_, Some(carrier)) => Ty::named(
                    crate::standard_intrinsics::kernel_binding(carrier),
                    arguments,
                ),
                (name, None) => Ty::named(name, arguments),
            });
        }
        let (domain, name) = pattern.name.rsplit_once('.').expect("descriptor domain");
        let spelling = self
            .standard_intrinsics
            .declarations
            .iter()
            .find_map(|(spelling, origin)| {
                (matches!(&origin.key.module,
                    rava_source::identity::ModuleIdentity::Standard { bundle_digest, domain: owner }
                    if bundle_digest == &intrinsic.bundle_digest && owner == domain)
                    && origin.key.name.as_slice() == [name])
                .then_some(spelling)
            })
            .ok_or_else(|| {
                crate::failures::internal(
                    crate::failures::Check::MissingSourceTypeDeclaration,
                    "R068",
                    span,
                )
            })?;
        Ok(Ty::named(spelling, arguments))
    }

    pub(super) fn http_serving_signature(
        &mut self,
        intrinsic: &crate::standard_intrinsics::StandardIntrinsic,
        mut sig: Signature,
        handler: &Ty,
        span: Span,
    ) -> Result<Signature, Diagnostic> {
        let (parameters, result, effects) = match handler {
            Ty::Function(parameters, result, effects)
                if parameters.len() == 2
                    && parameters[0].0 == "request"
                    && parameters[1].0 == "with" =>
            {
                (parameters, result, effects)
            }
            _ => {
                use rava_source::diagnostic::{Explanation, FactValue, Reason};
                let presentation = self.presentation(span, &[handler], &[])?;
                let mut evidence = Explanation::new(Reason::TypeMismatch);
                evidence.fact(FactValue::ExpectedType {
                    value: "Function (request of Rava.HttpServer.Request, with context) ret Rava.HttpServer.Response".into(),
                    requirement: "an HTTP handler with request and with labels, in that order".into(),
                }, Some(span));
                evidence.fact(FactValue::ActualType(presentation.ty(handler)?), Some(span));
                return Err(issue("E_TYPE", "R016",
                    "An HTTP handler needs a concrete Function type with request and with parameters and a Response result.", span).explained(evidence));
            }
        };
        let variables = BTreeMap::new();
        let request = self.standard_type(
            &rava_core::resources::Pattern::parse("Rava.HttpServer.Request"),
            intrinsic,
            &variables,
            span,
        )?;
        let response = self.standard_type(
            &rava_core::resources::Pattern::parse("Rava.HttpServer.Response"),
            intrinsic,
            &variables,
            span,
        )?;
        self.solver.unify(&parameters[0].1, &request, span)?;
        self.solver
            .unify(&parameters[1].1, &sig.parameters[1].1, span)?;
        self.solver.unify(result, &response, span)?;
        self.solver.unify(&sig.parameters[2].1, handler, span)?;
        sig.parameters[2].1 = handler.clone();
        sig.effects = 4 | effects;
        Ok(sig)
    }
    pub(super) fn standard_signature(
        &mut self,
        intrinsic: &crate::standard_intrinsics::StandardIntrinsic,
        span: Span,
    ) -> Result<Signature, Diagnostic> {
        let op = intrinsic.descriptor().ok_or_else(|| {
            crate::failures::internal(
                crate::failures::Check::SemanticCallTargetIsAbsent,
                "R068",
                span,
            )
        })?;
        // Each type variable of a generic bundled operation stands for a fresh
        // variable of this call (Design 112, increment 4).
        let mut names = std::collections::BTreeSet::new();
        for pattern in op.parameters.iter().map(|(_, p)| *p).chain([op.result]) {
            rava_core::resources::Pattern::parse(pattern).variables(&mut names);
        }
        let mut variables = BTreeMap::new();
        for name in names {
            variables.insert(name, self.solver.fresh(span)?);
        }
        Ok(Signature {
            origins: std::sync::Arc::new(SignatureOrigins {
                name: format!("{}.{}", intrinsic.domain, op.name),
                ..Default::default()
            }),
            parameters: op
                .parameters
                .iter()
                .map(|(label, pattern)| {
                    Ok((
                        label.to_string(),
                        self.standard_type(
                            &rava_core::resources::Pattern::parse(pattern),
                            intrinsic,
                            &variables,
                            span,
                        )?,
                    ))
                })
                .collect::<Result<_, Diagnostic>>()?,
            result: self.standard_type(
                &rava_core::resources::Pattern::parse(op.result),
                intrinsic,
                &variables,
                span,
            )?,
            effects: op.effects,
            rigids: Vec::new(),
            generic_names: Vec::new(),
            constraints: Vec::new(),
        })
    }
    /// A bridge binding's signature: its declared labels and source types,
    /// resolved in the owner module, with no effects (value-v1).
    pub(super) fn bridge_signature(
        &self,
        bridge: &crate::standard_intrinsics::AdapterBridge,
    ) -> Result<Signature, Diagnostic> {
        // The source types are spelled in the declaration's JSON, which is not
        // a Rava source of the program: their name references are not
        // semantic facts of the program.
        let saved = std::mem::take(&mut *self.semantic_origins.borrow_mut());
        let signature = self.bridge_signature_types(bridge);
        *self.semantic_origins.borrow_mut() = saved;
        signature
    }
    fn bridge_signature_types(
        &self,
        bridge: &crate::standard_intrinsics::AdapterBridge,
    ) -> Result<Signature, Diagnostic> {
        let none = BTreeMap::new();
        Ok(Signature {
            origins: std::sync::Arc::new(SignatureOrigins {
                name: bridge.binding.clone(),
                ..Default::default()
            }),
            parameters: bridge
                .parameters
                .iter()
                .map(|(label, ty)| Ok((label.clone(), self.resolve_type(ty, &none)?)))
                .collect::<Result<_, Diagnostic>>()?,
            result: self.resolve_type(&bridge.result, &none)?,
            effects: 0,
            rigids: Vec::new(),
            generic_names: Vec::new(),
            constraints: Vec::new(),
        })
    }
    pub(super) fn resource_primitive(
        &mut self,
        name: &str,
        span: Span,
    ) -> Result<Option<Signature>, Diagnostic> {
        let Some(op) = rava_core::resources::operation(name) else {
            return Ok(None);
        };
        let mut env = BTreeMap::new();
        for n in ["A", "B", "T", "E"] {
            env.insert(n.into(), self.solver.fresh(span)?);
        }
        Ok(Some(Signature {
            origins: Default::default(),
            parameters: op
                .parameters
                .iter()
                .map(|(n, t)| {
                    (
                        n.to_string(),
                        ty(&rava_core::resources::Pattern::parse(t), &env),
                    )
                })
                .collect(),
            result: ty(&rava_core::resources::Pattern::parse(op.result), &env),
            effects: op.effects,
            rigids: vec![],
            generic_names: vec![],
            constraints: vec![],
        }))
    }
}

#[cfg(test)]
mod tests;
