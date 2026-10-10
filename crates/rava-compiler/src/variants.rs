//! Constructor identity resolution and active-payload binding.
use super::*;
use rava_core::{VariantId, VariantType};

impl records::Types {
    pub fn constructor(&self, name: &str, span: Span) -> Result<(VariantId, usize), Diagnostic> {
        match self.constructors.get(name).map(Vec::as_slice) {
            Some([single]) => Ok(*single),
            Some(_) => Err(crate::failures::lowered(
                crate::failures::Check::UnambiguousConstructor,
                "E_AMBIGUOUS_CONSTRUCTOR",
                "R013",
                format!("ambiguous constructor {name}; qualify it with its variant type"),
                span,
            )),
            None => Err(crate::failures::lowered(
                crate::failures::Check::ConstructorExists,
                "E_SCOPE",
                "R013",
                format!("unknown constructor {name}"),
                span,
            )),
        }
    }
    pub fn check_variant_pattern(
        &self,
        subject: Type,
        pattern: &rava_syntax::ConstructorPattern,
    ) -> Result<(VariantId, usize), Diagnostic> {
        let (id, case) = self.constructor(&pattern.name, pattern.name_span)?;
        self.require(subject, Type::Variant(id), pattern.name_span)?;
        if pattern.payload.is_some() && pattern.bound_name().is_none() {
            return Err(crate::failures::internal(
                crate::failures::Check::NestedPatternRequiresNormalization,
                "R023",
                pattern.name_span,
            ));
        }
        if self.variants[id.0].cases[case].payload.is_some() != pattern.payload.is_some() {
            return Err(crate::failures::lowered(
                crate::failures::Check::PatternPayloadArity,
                "E_TYPE",
                "R023",
                format!("payload binding does not match {}", pattern.name),
                pattern.name_span,
            ));
        }
        Ok((id, case))
    }
    pub fn supports_order(&self, ty: Type) -> bool {
        self.semantic_order.contains(&ty) || core::supports_order(ty, &self.variants)
    }
}
impl Lowerer<'_> {
    pub(super) fn construct_variant(
        &mut self,
        constructor: &rava_syntax::ConstructorExpr,
        span: Span,
    ) -> Result<Register, Diagnostic> {
        let (variant, case) = self
            .types
            .constructor(&constructor.name, constructor.name_span)?;
        let expected = self.types.variants[variant.0].cases[case].payload;
        let payload = match (&constructor.payload, expected) {
            (None, None) => None,
            (Some(expression), Some(ty)) => {
                let value = self.expr(expression)?;
                self.require(ty, self.type_of(value), expression.span)?;
                Some(value)
            }
            _ => {
                return Err(crate::failures::lowered(
                    crate::failures::Check::ConstructorPayloadArity,
                    "E_TYPE",
                    "R013",
                    format!("payload arity does not match {}", constructor.name),
                    constructor.name_span,
                ));
            }
        };
        self.emit(
            Operation::ConstructVariant {
                variant,
                case,
                payload,
            },
            Type::Variant(variant),
            span,
        )
    }
    pub(super) fn bind_variant(
        &mut self,
        value: Register,
        pattern: &rava_syntax::ConstructorPattern,
    ) -> Result<BTreeSet<String>, Diagnostic> {
        let (variant, case) = self
            .types
            .check_variant_pattern(self.type_of(value), pattern)?;
        let mut locals = BTreeSet::new();
        if let Some((name, span)) = pattern.bound_name() {
            let payload_type = self.types.variants[variant.0].cases[case]
                .payload
                .expect("checked payload binding");
            let register = self.emit(
                Operation::VariantPayload {
                    value,
                    variant,
                    case,
                },
                payload_type,
                span,
            )?;
            self.registers[register.0].name = Some(name.to_owned());
            self.bindings.insert(name.to_owned(), register);
            locals.insert(name.to_owned());
        }
        Ok(locals)
    }
}

pub(super) fn collect_variant_cases(
    types: &mut records::Types,
    module: &rava_syntax::Module,
) -> Result<(), Vec<Diagnostic>> {
    let mut errors = Vec::new();
    for (index, variant) in module.variants.iter().enumerate() {
        let mut names = BTreeSet::new();
        let mut cases = Vec::new();
        for (case_index, case) in variant.cases.iter().enumerate() {
            if !names.insert(&case.name) {
                errors.push(crate::failures::lowered(
                    crate::failures::Check::UniqueVariantCase,
                    "E_SCOPE",
                    "R013",
                    format!("duplicate case {} in {}", case.name, variant.name),
                    case.span,
                ));
            }
            let payload = match case.payload.as_ref().map(|t| types.resolve(t)).transpose() {
                Ok(payload) => payload,
                Err(error) => {
                    errors.push(error);
                    None
                }
            };
            cases.push(core::VariantCase {
                name: case.name.clone(),
                span: case.span,
                payload,
            });
            let identity = (VariantId(index), case_index);
            types
                .constructors
                .entry(case.name.clone())
                .or_default()
                .push(identity);
            types
                .constructors
                .insert(format!("{}.{}", variant.name, case.name), vec![identity]);
            if errors.len() >= 100 {
                return Err(errors);
            }
        }
        types.variants.push(VariantType {
            name: variant.name.clone(),
            span: variant.span,
            cases,
        });
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
