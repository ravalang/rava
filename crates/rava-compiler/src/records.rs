//! Nominal name resolution, ordered construction and statically typed fields.
use super::*;
use rava_core::{RecordField, RecordId, RecordType};

pub(super) struct Types {
    pub semantic_order: BTreeSet<Type>,
    pub names: BTreeMap<String, Type>,
    pub variants: Vec<core::VariantType>,
    pub constructors: BTreeMap<String, Vec<(core::VariantId, usize)>>,
    pub records: Vec<RecordType>,
}
impl Types {
    pub fn collect(
        module: &rava_syntax::Module,
        sources: &[std::sync::Arc<SourceSnapshot>],
    ) -> Result<Self, Vec<Diagnostic>> {
        let mut types = Self {
            semantic_order: BTreeSet::new(),
            names: BTreeMap::new(),
            variants: Vec::new(),
            constructors: BTreeMap::new(),
            records: Vec::new(),
        };
        let mut errors = Vec::new();
        for (index, record) in module.records.iter().enumerate() {
            if [
                "Int",
                "Number",
                "String",
                "Bool",
                "Unit",
                "Option",
                "Outcome",
                "List",
                "Set",
                "Pair",
                "Dictionary",
                "Function",
                "Validated",
                "Text",
                "Bytes",
                "Nat",
                "Index",
                "Position",
            ]
            .contains(&record.name.as_str())
            {
                errors.push(crate::failures::lowered(
                    crate::failures::Check::ReservedRecordName,
                    "E_SCOPE",
                    "R013",
                    "type name belongs to the prelude",
                    record.name_span,
                ));
            }
            if types
                .names
                .insert(record.name.clone(), Type::Record(RecordId(index)))
                .is_some()
            {
                errors.push(crate::failures::lowered(
                    crate::failures::Check::DuplicateRecordName,
                    "E_SCOPE",
                    "R013",
                    format!("duplicate type {}", record.name),
                    record.name_span,
                ));
            }
        }
        for (index, variant) in module.variants.iter().enumerate() {
            if core::reserved_type_name(&variant.name) {
                errors.push(crate::failures::lowered(
                    crate::failures::Check::ReservedVariantName,
                    "E_SCOPE",
                    "R013",
                    "type name belongs to the prelude",
                    variant.name_span,
                ));
            }
            if types
                .names
                .insert(variant.name.clone(), Type::Variant(core::VariantId(index)))
                .is_some()
            {
                errors.push(crate::failures::lowered(
                    crate::failures::Check::DuplicateVariantName,
                    "E_SCOPE",
                    "R013",
                    format!("duplicate type {}", variant.name),
                    variant.name_span,
                ));
            }
        }
        if !errors.is_empty() {
            errors.truncate(100);
            return Err(errors);
        }
        variants::collect_variant_cases(&mut types, module)?;
        for record in &module.records {
            let mut names = BTreeSet::new();
            let mut fields = Vec::new();
            for field in &record.fields {
                if !names.insert(&field.name) {
                    errors.push(crate::failures::lowered(
                        crate::failures::Check::DuplicateRecordField,
                        "E_TYPE",
                        "R013",
                        format!("duplicate field {} in {}", field.name, record.name),
                        field.span,
                    ));
                }
                match types.resolve(&field.ty) {
                    Ok(ty) => fields.push(RecordField {
                        name: field.name.clone(),
                        ty,
                        span: field.span,
                    }),
                    Err(error) => errors.push(error),
                }
                if errors.len() >= 100 {
                    break;
                }
            }
            types.records.push(RecordType {
                name: record.name.clone(),
                span: record.span,
                fields,
            });
            if errors.len() >= 100 {
                break;
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        if let Err(error) =
            core::verify_data_types_with_sources(&types.records, &types.variants, sources)
        {
            let mut diagnostic = error.diagnostic();
            diagnostic.code = "E_LIMIT";
            diagnostic.rule = Some("R013");
            return Err(vec![diagnostic]);
        }
        Ok(types)
    }
    pub fn resolve(&self, ty: &rava_syntax::Type) -> Result<Type, Diagnostic> {
        Ok(match ty {
            rava_syntax::Type::Int => Type::Int,
            rava_syntax::Type::Number => Type::Number,
            rava_syntax::Type::String => Type::String,
            rava_syntax::Type::Bool => Type::Bool,
            rava_syntax::Type::Unit => Type::Unit,
            rava_syntax::Type::Applied(ty) => {
                return Err(crate::failures::internal(
                    crate::failures::Check::GenericTypeRequiresNormalization,
                    "R014",
                    ty.span,
                ));
            }
            rava_syntax::Type::Function(ty) => {
                return Err(crate::failures::internal(
                    crate::failures::Check::FunctionTypeRequiresNormalization,
                    "R014",
                    ty.span,
                ));
            }
            rava_syntax::Type::Named(name) => match name.name.as_str() {
                "Int" | "Core.Int" => Type::Int,
                "Number" | "Core.Number" => Type::Number,
                "String" | "Core.String" => Type::String,
                "Bool" | "Core.Bool" => Type::Bool,
                "Unit" | "Core.Unit" => Type::Unit,
                _ => *self.names.get(&name.name).ok_or_else(|| {
                    crate::failures::lowered(
                        crate::failures::Check::ResolvedType,
                        "E_TYPE",
                        "R013",
                        format!("unknown type {}", name.name),
                        name.span,
                    )
                })?,
            },
        })
    }
    pub fn name(&self, ty: Type) -> &str {
        core::data_type_name(ty, &self.records, &self.variants)
    }
    pub fn require(&self, expected: Type, actual: Type, span: Span) -> Result<(), Diagnostic> {
        if expected == actual {
            Ok(())
        } else {
            Err(crate::failures::lowered(
                crate::failures::Check::RequiredType,
                "E_TYPE",
                "R015",
                format!(
                    "expected {}, found {}",
                    self.name(expected),
                    self.name(actual)
                ),
                span,
            ))
        }
    }
    pub fn pattern_fields(
        &self,
        ty: Type,
        fields: &[rava_syntax::FieldPattern],
        span: Span,
    ) -> Result<core::RecordId, Diagnostic> {
        let Type::Record(id) = ty else {
            return Err(crate::failures::lowered(
                crate::failures::Check::RecordPatternOwner,
                "E_TYPE",
                "R023",
                "field patterns require a record",
                span,
            ));
        };
        let layout = &self.records[id.0];
        let mut names = BTreeSet::new();
        let mut locals = BTreeSet::new();
        for field in fields {
            if !names.insert(&field.field) {
                return Err(crate::failures::lowered(
                    crate::failures::Check::UniquePatternField,
                    "E_TYPE",
                    "R023",
                    "duplicate field in pattern",
                    field.field_span,
                ));
            }
            if !locals.insert(&field.local) {
                return Err(crate::failures::lowered(
                    crate::failures::Check::UniquePatternBinding,
                    "E_SCOPE",
                    "R017",
                    "duplicate pattern binding",
                    field.local_span,
                ));
            }
            if !layout.fields.iter().any(|f| f.name == field.field) {
                return Err(crate::failures::lowered(
                    crate::failures::Check::PatternFieldExists,
                    "E_TYPE",
                    "R044",
                    format!("{} has no field {}", layout.name, field.field),
                    field.field_span,
                ));
            }
        }
        Ok(id)
    }
}
impl Lowerer<'_> {
    pub(super) fn require(
        &self,
        expected: Type,
        actual: Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        self.types.require(expected, actual, span)
    }
    pub(super) fn record_value(
        &mut self,
        record: &rava_syntax::RecordExpr,
        span: Span,
    ) -> Result<Register, Diagnostic> {
        let id = *self.types.names.get(&record.name).ok_or_else(|| {
            crate::failures::lowered(
                crate::failures::Check::RecordTypeExists,
                "E_TYPE",
                "R013",
                format!("unknown record type {}", record.name),
                record.name_span,
            )
        })?;
        let Type::Record(id) = id else {
            return Err(crate::failures::lowered(
                crate::failures::Check::RecordConstructorOwner,
                "E_TYPE",
                "R013",
                "record construction requires a record type",
                record.name_span,
            ));
        };
        let layout = &self.types.records[id.0];
        let mut slots = vec![None; layout.fields.len()];
        for supplied in &record.fields {
            let index = layout
                .fields
                .iter()
                .position(|f| f.name == supplied.label)
                .ok_or_else(|| {
                    crate::failures::lowered(
                        crate::failures::Check::RecordFieldExists,
                        "E_TYPE",
                        "R013",
                        format!("{} has no field {}", layout.name, supplied.label),
                        supplied.span,
                    )
                })?;
            if slots[index].is_some() {
                return Err(crate::failures::lowered(
                    crate::failures::Check::UniqueRecordValueField,
                    "E_TYPE",
                    "R013",
                    format!("duplicate field {}", supplied.label),
                    supplied.span,
                ));
            }
            let expected = layout.fields[index].ty;
            let value = self.expr(&supplied.value)?;
            self.require(expected, self.type_of(value), supplied.value.span)?;
            slots[index] = Some(value);
        }
        let mut fields = Vec::new();
        for (value, field) in slots.into_iter().zip(&layout.fields) {
            fields.push(value.ok_or_else(|| {
                crate::failures::lowered(
                    crate::failures::Check::CompleteRecordValue,
                    "E_TYPE",
                    "R013",
                    format!("{} requires field {}", layout.name, field.name),
                    span,
                )
            })?);
        }
        self.emit(
            Operation::ConstructRecord { record: id, fields },
            Type::Record(id),
            span,
        )
    }
    pub(super) fn project(
        &mut self,
        projection: &rava_syntax::ProjectionExpr,
    ) -> Result<Register, Diagnostic> {
        let value = self.expr(&projection.value)?;
        let ty = self.type_of(value);
        let Type::Record(record) = ty else {
            return Err(crate::failures::lowered(
                crate::failures::Check::ProjectionOwner,
                "E_TYPE",
                "R044",
                format!("{} has no field {}", self.types.name(ty), projection.field),
                projection.field_span,
            ));
        };
        let layout = &self.types.records[record.0];
        let field = layout
            .fields
            .iter()
            .position(|f| f.name == projection.field)
            .ok_or_else(|| {
                crate::failures::lowered(
                    crate::failures::Check::ProjectionFieldExists,
                    "E_TYPE",
                    "R044",
                    format!("{} has no field {}", layout.name, projection.field),
                    projection.field_span,
                )
            })?;
        self.emit(
            Operation::ProjectField {
                value,
                record,
                field,
            },
            layout.fields[field].ty,
            projection.field_span,
        )
    }
    pub(super) fn bind_fields(
        &mut self,
        value: Register,
        fields: &[rava_syntax::FieldPattern],
        span: Span,
    ) -> Result<BTreeSet<String>, Diagnostic> {
        let id = self
            .types
            .pattern_fields(self.type_of(value), fields, span)?;
        let mut locals = BTreeSet::new();
        for field in fields {
            let index = self.types.records[id.0]
                .fields
                .iter()
                .position(|f| f.name == field.field)
                .expect("checked pattern field");
            let ty = self.types.records[id.0].fields[index].ty;
            let register = self.emit(
                Operation::ProjectField {
                    value,
                    record: id,
                    field: index,
                },
                ty,
                field.field_span,
            )?;
            self.registers[register.0].name = Some(field.local.clone());
            self.bindings.insert(field.local.clone(), register);
            locals.insert(field.local.clone());
        }
        Ok(locals)
    }
}
