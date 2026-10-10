//! Intern the existing managed Pair/List layouts needed by comparison helpers.
use super::*;
use rava_core::concepts::templates::CarrierShape;
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};

struct Interner<'a> {
    types: &'a mut Types,
    metadata: &'a mut Vec<TypeMetadata>,
    span: Span,
}
impl Interner<'_> {
    fn key(name: &str) -> SymbolKey {
        SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name.into()],
        }
    }
    fn form(&self, ty: Type) -> Result<InlineType, Diagnostic> {
        let scalar = match ty {
            Type::Int => Some("Int"),
            Type::Bool => Some("Bool"),
            Type::Unit => Some("Unit"),
            Type::Number => Some("Number"),
            Type::String => Some("String"),
            _ => None,
        };
        if let Some(name) = scalar {
            return Ok(InlineType::Named {
                declaration: Self::key(name),
                arguments: Vec::new(),
                opaque: false,
            });
        }
        self.metadata
            .iter()
            .find(|m| m.ty == ty)
            .and_then(|m| m.form.clone())
            .ok_or_else(|| unresolved(self.span))
    }
    fn name(&mut self, ty: Type) -> String {
        let mut ordinal = self.types.names.len();
        loop {
            let name = format!("RavaComparisonCarrier{ordinal}");
            if !self.types.names.contains_key(&name) {
                self.types.names.insert(name.clone(), ty);
                return name;
            }
            ordinal += 1;
        }
    }
    fn existing(&self, role: TypeRole, arguments: &[Type]) -> Option<Type> {
        self.metadata
            .iter()
            .find(|m| {
                m.role == role
                    && m.nominal.as_ref().is_some_and(|n| {
                        n.declaration
                            == Self::key(if role == TypeRole::Pair {
                                "Pair"
                            } else {
                                "List"
                            })
                            && n.arguments
                                .iter()
                                .copied()
                                .eq(arguments.iter().map(|t| t.native_kind()))
                    })
            })
            .map(|m| m.ty)
    }
    fn row(
        &self,
        ty: Type,
        role: TypeRole,
        arguments: &[Type],
    ) -> Result<TypeMetadata, Diagnostic> {
        let name = if role == TypeRole::Pair {
            "Pair"
        } else {
            "List"
        };
        let declaration = Self::key(name);
        let form = InlineType::Named {
            declaration: declaration.clone(),
            arguments: arguments
                .iter()
                .map(|t| self.form(*t))
                .collect::<Result<_, _>>()?,
            opaque: false,
        };
        form.encoded_len(65_536)
            .map_err(|_| failure(core::verification::Check::ConceptBudgetExceeded, self.span))?;
        Ok(TypeMetadata {
            ty,
            role,
            display_name: format!("{name} comparison carrier"),
            nominal: Some(core::NominalIdentity {
                declaration: declaration.clone(),
                arguments: arguments.iter().map(|t| t.native_kind()).collect(),
                public: true,
            }),
            form: Some(form),
            rule_public: None,
            semantics: Some(TypeSemantics {
                access: RepresentationAccess::Ordinary {
                    fields: vec![MemberAccess::Public; if role == TypeRole::Pair { 2 } else { 0 }],
                },
                construction: Construction::Public,
                comparison: ComparisonSemantics::ExistingBuiltin {
                    contract: declaration,
                },
                safety: ConcreteSafety {
                    copyable: true,
                    comparison_safe: true,
                    transferable: TransferSafety::Guaranteed,
                },
            }),
        })
    }
    fn pair(&mut self, left: Type, right: Type) -> Result<Type, Diagnostic> {
        if let Some(ty) = self.existing(TypeRole::Pair, &[left, right]) {
            return Ok(ty);
        }
        if self.types.records.len() >= core::MAX_RECORD_TYPES {
            return Err(failure(
                core::verification::Check::ConceptBudgetExceeded,
                self.span,
            ));
        }
        let ty = Type::Record(core::RecordId(self.types.records.len()));
        let row = self.row(ty, TypeRole::Pair, &[left, right])?;
        let name = self.name(ty);
        self.types.records.push(core::RecordType {
            name,
            span: self.span,
            fields: vec![
                core::RecordField {
                    name: "left".into(),
                    ty: left,
                    span: self.span,
                },
                core::RecordField {
                    name: "right".into(),
                    ty: right,
                    span: self.span,
                },
            ],
        });
        self.metadata.push(row);
        Ok(ty)
    }
    fn list(&mut self, element: Type) -> Result<Type, Diagnostic> {
        if let Some(ty) = self.existing(TypeRole::List, &[element]) {
            return Ok(ty);
        }
        if self.types.variants.len() >= core::MAX_VARIANT_TYPES {
            return Err(failure(
                core::verification::Check::ConceptBudgetExceeded,
                self.span,
            ));
        }
        let id = core::VariantId(self.types.variants.len());
        let ty = Type::Variant(id);
        let row = self.row(ty, TypeRole::List, &[element])?;
        let name = self.name(ty);
        // Reserve the recursive identity before its Pair(element, List) link.
        self.types.variants.push(core::VariantType {
            name,
            span: self.span,
            cases: Vec::new(),
        });
        self.metadata.push(row);
        let link = self.pair(element, ty)?;
        self.types.variants[id.0].cases = vec![
            core::VariantCase {
                name: "Empty".into(),
                payload: None,
                span: self.span,
            },
            core::VariantCase {
                name: "Cons".into(),
                payload: Some(link),
                span: self.span,
            },
        ];
        Ok(ty)
    }
    fn intern(&mut self, shape: &CarrierShape, depth: usize) -> Result<Type, Diagnostic> {
        if depth > core::MAX_PARAMETERS {
            return Err(failure(
                core::verification::Check::ConceptBudgetExceeded,
                self.span,
            ));
        }
        match shape {
            CarrierShape::Existing(ty) => {
                if core::valid_data_type(*ty, &self.types.records, &self.types.variants) {
                    Ok(*ty)
                } else {
                    Err(unresolved(self.span))
                }
            }
            CarrierShape::Pair(left, right) => {
                let left = self.intern(left, depth + 1)?;
                let right = self.intern(right, depth + 1)?;
                self.pair(left, right)
            }
            CarrierShape::List(element) => {
                let element = self.intern(element, depth + 1)?;
                self.list(element)
            }
        }
    }
}

pub(crate) fn extend(
    types: &mut Types,
    metadata: &mut Vec<TypeMetadata>,
    input: &mut ConceptInput,
    shapes: &[CarrierShape],
    span: Span,
) -> Result<(), Diagnostic> {
    let mut interner = Interner {
        types,
        metadata,
        span,
    };
    for shape in shapes {
        interner.intern(shape, 0)?;
    }
    let safety = derive_layout_safety(
        &interner.types.records,
        &interner.types.variants,
        interner.metadata,
    )
    .map_err(|e| e.diagnostic())?;
    for row in interner.metadata.iter_mut() {
        row.semantics
            .as_mut()
            .ok_or_else(|| unresolved(span))?
            .safety = safety[&row.ty];
    }
    plans::extend(
        interner.types,
        interner.metadata,
        &input.source_concepts,
        &mut input.comparison_plans,
        span,
    )
}
