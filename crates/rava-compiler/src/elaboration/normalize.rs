//! Concrete type instances, closure conversion and lexical-control normalization.
use super::*;
use std::collections::VecDeque;
mod batch;
pub(super) mod concepts;
mod lowering;
mod narrative;
mod prelude;
mod source_origins;

type Substitution = BTreeMap<usize, Ty>;
type NormalizedSignature = (Vec<(String, String, ast::Type)>, ast::Type, u16);
#[derive(Clone)]
struct LoopContext {
    id: usize,
    next: Option<ast::Expr>,
}
#[derive(Clone)]
enum SiteTarget {
    Function(String),
    Adapter(Ty),
}
#[derive(Clone)]
struct Site {
    case: String,
    constructor: String,
    environment: Option<String>,
    fields: Vec<(String, ast::Type)>,
    target: SiteTarget,
}
#[derive(Clone)]
struct Dispatch {
    name: String,
    variant: usize,
    sites: Vec<Site>,
    keys: BTreeMap<String, usize>,
    built: bool,
}

pub(super) struct Normalizer<'a, 'm> {
    checker: &'a Checker<'m>,
    output: ast::Module,
    function_origins: BTreeMap<String, super::source_origins::NormalizedOrigin>,
    concepts: BTreeMap<String, concepts::NormalizedConcept>,
    type_names: BTreeMap<Ty, String>,
    function_names: BTreeMap<(usize, Vec<Ty>), String>,
    queue: VecDeque<(usize, Vec<Ty>, String)>,
    dispatches: BTreeMap<Ty, Dispatch>,
    helper_names: BTreeMap<(String, Ty), String>,
    used_names: BTreeSet<String>,
    roles: Vec<(String, u8, String)>,
    nominals: BTreeMap<String, NormalizedNominal>,
    forms: BTreeMap<String, rava_source::identity::InlineType>,
    rule_public: BTreeMap<String, bool>,
    rules: BTreeMap<rava_source::identity::SymbolKey, BTreeMap<String, NormalizedRule>>,
    form_bytes: usize,
    serial: usize,
    temporary: usize,
    type_depth: usize,
    work: usize,
}
fn ast_type(name: &str, span: Span) -> ast::Type {
    ast::Type::Named(Box::new(ast::NamedType {
        name: name.into(),
        span,
    }))
}
fn name(name: impl Into<String>, span: Span) -> ast::Expr {
    ast::Expr::new(ast::ExprKind::Name(name.into()), span)
}
fn bind_name(binding: &Binding) -> String {
    format!("_rv{}", binding.id)
}
fn unit(span: Span) -> ast::Expr {
    ast::Expr::unit(span)
}
fn integer(value: impl ToString, span: Span) -> ast::Expr {
    ast::Expr::new(ast::ExprKind::Integer(value.to_string()), span)
}
fn bool_expr(value: bool, span: Span) -> ast::Expr {
    ast::Expr::new(ast::ExprKind::Bool(value), span)
}
fn binary(op: ast::Binary, a: ast::Expr, b: ast::Expr, span: Span) -> ast::Expr {
    ast::Expr::new(ast::ExprKind::Binary(op, Box::new(a), Box::new(b)), span)
}
fn field(value: ast::Expr, field: &str, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Projection(Box::new(ast::ProjectionExpr {
            value,
            field: field.into(),
            field_span: span,
        })),
        span,
    )
}
fn call(target: &str, args: Vec<(String, ast::Expr)>, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Call {
            name: target.into(),
            name_span: Box::new(span),
            arguments: args
                .into_iter()
                .map(|(label, value)| ast::Argument { label, span, value })
                .collect(),
        },
        span,
    )
}
fn construct(owner: &str, case: &str, payload: Option<ast::Expr>, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Constructor(Box::new(ast::ConstructorExpr {
            name: format!("{owner}.{case}"),
            name_span: span,
            payload,
        })),
        span,
    )
}
fn record(owner: &str, fields: Vec<(String, ast::Expr)>, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Record(Box::new(ast::RecordExpr {
            name: owner.into(),
            name_span: span,
            fields: fields
                .into_iter()
                .map(|(label, value)| ast::Argument { label, span, value })
                .collect(),
        })),
        span,
    )
}
fn let_stmt(local: impl Into<String>, value: ast::Expr, span: Span) -> ast::Statement {
    ast::Statement::Let {
        name: local.into(),
        span,
        annotation: None,
        value,
    }
}
fn core_block(statements: Vec<ast::Statement>, result: ast::Expr, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::CoreBlock {
            statements,
            result: Box::new(result),
        },
        span,
    )
}
fn return_stmt(value: ast::Expr) -> ast::Statement {
    ast::Statement::Return(value)
}
fn match_expr(subject: ast::Expr, arms: Vec<ast::MatchArm>, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Match {
            subject: Box::new(subject),
            arms,
        },
        span,
    )
}
fn case_arm(
    owner: &str,
    case: &str,
    binding: Option<String>,
    body: Vec<ast::Statement>,
    span: Span,
) -> ast::MatchArm {
    ast::MatchArm {
        pattern: ast::Pattern {
            kind: ast::PatternKind::Constructor(ast::ConstructorPattern::binding(
                format!("{owner}.{case}"),
                span,
                binding.map(|name| (name, span)),
            )),
            span,
        },
        guard: None,
        statements: body,
        span,
    }
}
fn anything_arm(statements: Vec<ast::Statement>, span: Span) -> ast::MatchArm {
    ast::MatchArm {
        pattern: ast::Pattern {
            kind: ast::PatternKind::Anything,
            span,
        },
        guard: None,
        statements,
        span,
    }
}
/// Both tests, the second evaluated only when the first passes.
fn both(left: Option<ast::Expr>, right: Option<ast::Expr>, span: Span) -> Option<ast::Expr> {
    match (left, right) {
        (Some(left), Some(right)) => Some(conditional(left, right, bool_expr(false, span), span)),
        (left, right) => left.or(right),
    }
}
fn pair_types(ty: &Ty, span: Span) -> Result<(Ty, Ty), Diagnostic> {
    match ty {
        Ty::Named(name, arguments) if name == "Pair" && arguments.len() == 2 => {
            Ok((arguments[0].clone(), arguments[1].clone()))
        }
        _ => Err(crate::failures::internal(
            crate::failures::Check::NestedPatternRequiresNormalization,
            "R023",
            span,
        )),
    }
}
fn conditional(condition: ast::Expr, yes: ast::Expr, no: ast::Expr, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Conditional {
            condition: Box::new(condition),
            yes: Box::new(yes),
            no: Box::new(no),
        },
        span,
    )
}
fn function(
    name: String,
    parameters: Vec<(String, String, ast::Type)>,
    result: ast::Type,
    effects: u16,
    statements: Vec<ast::Statement>,
    span: Span,
) -> ast::Function {
    ast::Function {
        name_span: span,
        result_span: span,
        name,
        span,
        generics: Vec::new(),
        constraints: Vec::new(),
        parameters: parameters
            .into_iter()
            .map(|(label, name, ty)| ast::Parameter {
                default: None,
                ty_span: span,
                label,
                name,
                ty,
                span,
                name_span: span,
            })
            .collect(),
        result,
        effects: effect_strings(effects),
        effect_spans: vec![],
        effects_span: None,
        statements,
    }
}

impl<'a, 'm> Normalizer<'a, 'm> {
    pub(super) fn new(checker: &'a Checker<'m>) -> Self {
        let used_names = checker
            .declarations
            .keys()
            .chain(checker.names.keys())
            .chain(checker.aliases.keys())
            .cloned()
            .collect();
        Self {
            checker,
            output: ast::Module::default(),
            function_origins: BTreeMap::new(),
            concepts: BTreeMap::new(),
            type_names: BTreeMap::new(),
            function_names: BTreeMap::new(),
            queue: VecDeque::new(),
            dispatches: BTreeMap::new(),
            helper_names: BTreeMap::new(),
            used_names,
            roles: Vec::new(),
            nominals: BTreeMap::new(),
            forms: BTreeMap::new(),
            rule_public: BTreeMap::new(),
            rules: BTreeMap::new(),
            form_bytes: 0,
            serial: 0,
            temporary: 0,
            type_depth: 0,
            work: 0,
        }
    }
    fn tick(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.work += 1;
        if self.work > MAX_INFERENCE_WORK {
            Err(type_diagnostics::limit(
                "elaboration steps",
                MAX_INFERENCE_WORK,
                self.work,
                "R068",
                span,
            ))
        } else {
            Ok(())
        }
    }
    fn fresh(&mut self, prefix: &str) -> String {
        loop {
            let value = format!("{prefix}{}", self.serial);
            self.serial += 1;
            if self.used_names.insert(value.clone()) {
                return value;
            }
        }
    }
    fn temp(&mut self) -> String {
        let name = format!("_rt{}", self.temporary);
        self.temporary += 1;
        name
    }
    fn concrete(&self, ty: &Ty, substitution: &Substitution, span: Span) -> Result<Ty, Diagnostic> {
        self.checker.solver.expand(ty, substitution, span)
    }
    fn syntax_type(&mut self, ty: &Ty, span: Span) -> Result<ast::Type, Diagnostic> {
        self.tick(span)?;
        match ty {
            Ty::Int => return Ok(ast::Type::Int),
            Ty::Number => return Ok(ast::Type::Number),
            Ty::String => return Ok(ast::Type::String),
            Ty::Bool => return Ok(ast::Type::Bool),
            Ty::Unit | Ty::Never => return Ok(ast::Type::Unit),
            Ty::Var(_) | Ty::Rigid { .. } => {
                return Err(type_diagnostics::undetermined(
                    self.checker.presentation_context(),
                    ty,
                    &[],
                    span,
                ));
            }
            _ => {}
        }
        if let Some(name) = self.type_names.get(ty) {
            return Ok(ast_type(name, span));
        }
        if self.type_names.len() >= MAX_SPECIALIZATIONS {
            return Err(type_diagnostics::limit(
                "concrete types",
                MAX_SPECIALIZATIONS,
                self.type_names.len() + 1,
                "R014",
                span,
            ));
        }
        if self.type_depth >= MAX_TYPE_DEPTH {
            return Err(type_diagnostics::limit(
                "type expansion levels",
                MAX_TYPE_DEPTH,
                self.type_depth + 1,
                "R014",
                span,
            ));
        }
        self.type_depth += 1;
        let result = self.make_type(ty, span);
        self.type_depth -= 1;
        result
    }
    fn make_type(&mut self, ty: &Ty, span: Span) -> Result<ast::Type, Diagnostic> {
        if let Ty::Named(n, args) = ty
            && ["Cell", "SourceAdapter"].contains(&n.as_str())
            && args
                .iter()
                .any(|t| super::ownership::affine(self.checker, t, span).unwrap_or(true))
        {
            return Err(super::ownership_diagnostics::operation(
                self.checker,
                rava_source::diagnostic::Reason::OwnershipShared,
                ty,
                "construct a shared container",
                "This shared container would duplicate ownership of a stream.",
                "Keep the stream with one owner and store only its ordinary results in the shared container.",
                span,
            ));
        }
        let name = match ty {
            Ty::Named(name, args)
                if args.is_empty()
                    && self.checker.declarations.contains_key(name)
                    && rava_core::valid_qualified_type_name(name) =>
            {
                name.clone()
            }
            Ty::Function(..) => self.fresh("RavaClosure"),
            _ => self.fresh("RavaData"),
        };
        self.type_names.insert(ty.clone(), name.clone());
        let mut role = 0u8;
        match ty {
            Ty::Named(source, args) => match source.as_str() {
                _ if crate::standard_intrinsics::carrier_of(source).is_some() => {
                    // A bundled carrier's runtime record (Design 112).
                    let carrier = crate::standard_intrinsics::carrier_of(source).unwrap();
                    role = carrier.role;
                    let mut fields = Vec::with_capacity(carrier.fields.len());
                    for (field, pattern) in carrier.fields {
                        let ty = super::resources::ty(
                            &rava_core::resources::Pattern::parse(pattern),
                            &BTreeMap::new(),
                        );
                        fields.push(ast::RecordField {
                            private_span: None,
                            name: (*field).into(),
                            span,
                            ty: self.syntax_type(&ty, span)?,
                        });
                    }
                    self.output.records.push(ast::RecordDeclaration {
                        closed_span: None,
                        name: name.clone(),
                        name_span: span,
                        span,
                        generics: vec![],
                        fields,
                    });
                }
                _ if rava_core::resources::shape(source).is_some() => {
                    let shape = rava_core::resources::shape(source).unwrap();
                    role = if source == "Text" {
                        16
                    } else if shape.kind == "opaque" {
                        33
                    } else if shape.kind == "record" {
                        34
                    } else {
                        35
                    };
                    if shape.kind == "variant" {
                        let slot = self.output.variants.len();
                        self.output.variants.push(ast::VariantDeclaration {
                            closed_span: None,
                            name: name.clone(),
                            name_span: span,
                            span,
                            generics: vec![],
                            cases: vec![],
                        });
                        let mut cases = vec![];
                        for (case, payload) in super::resources::cases(source, args).unwrap() {
                            cases.push(ast::VariantCase {
                                name: case,
                                span,
                                payload: payload
                                    .as_ref()
                                    .map(|t| self.syntax_type(t, span))
                                    .transpose()?,
                            });
                        }
                        self.output.variants[slot].cases = cases;
                    } else {
                        let slot = self.output.records.len();
                        self.output.records.push(ast::RecordDeclaration {
                            closed_span: None,
                            name: name.clone(),
                            name_span: span,
                            span,
                            generics: vec![],
                            fields: vec![],
                        });
                        let mut fields = vec![];
                        for (field, ty) in super::resources::fields(source, args, true).unwrap() {
                            fields.push(ast::RecordField {
                                private_span: None,
                                name: field,
                                span,
                                ty: self.syntax_type(&ty, span)?,
                            });
                        }
                        self.output.records[slot].fields = fields;
                    }
                }
                "Option" | "Outcome" | "List" | "ArithmeticIssue" | "RangeIssue"
                | "AssessmentIssue" => {
                    role = match source.as_str() {
                        "Option" => 1,
                        "Outcome" => 2,
                        "List" => 4,
                        _ => 0,
                    };
                    let slot = self.output.variants.len();
                    self.output.variants.push(ast::VariantDeclaration {
                        closed_span: None,
                        name: name.clone(),
                        name_span: span,
                        span,
                        generics: Vec::new(),
                        cases: Vec::new(),
                    });
                    let cases = self.checker.cases(ty, span)?;
                    let mut fields = Vec::new();
                    for (index, (case, payload)) in cases.into_iter().enumerate() {
                        let case = if role == 0 {
                            case
                        } else {
                            match (source.as_str(), index) {
                                ("Option", 0) => "Present",
                                ("Option", _) => "Absent",
                                ("Outcome", 0) => "Perfect",
                                ("Outcome", _) => "Imperfect",
                                ("List", 0) => "Empty",
                                _ => "Cons",
                            }
                            .into()
                        };
                        let payload = payload
                            .as_ref()
                            .map(|t| self.syntax_type(t, span))
                            .transpose()?;
                        fields.push(ast::VariantCase {
                            name: case,
                            span,
                            payload,
                        });
                    }
                    self.output.variants[slot].cases = fields;
                }
                _ if super::tree::cases(source).is_some() => {
                    role = super::tree::role(source).expect("tree role");
                    let slot = self.output.variants.len();
                    self.output.variants.push(ast::VariantDeclaration {
                        closed_span: None,
                        name: name.clone(),
                        name_span: span,
                        span,
                        generics: vec![],
                        cases: vec![],
                    });
                    let mut cases = Vec::new();
                    for (case, payload) in self.checker.cases(ty, span)? {
                        cases.push(ast::VariantCase {
                            name: case,
                            span,
                            payload: payload
                                .as_ref()
                                .map(|ty| self.syntax_type(ty, span))
                                .transpose()?,
                        });
                    }
                    self.output.variants[slot].cases = cases;
                }
                "Pair" | "Nat" | "Index" | "Position" => {
                    role = match source.as_str() {
                        "Pair" => 3,
                        "Nat" => 6,
                        "Index" => 7,
                        _ => 8,
                    };
                    let members = if source == "Pair" {
                        vec![("left", args[0].clone()), ("right", args[1].clone())]
                    } else {
                        vec![(
                            "value",
                            if source == "Nat" {
                                Ty::Int
                            } else {
                                Ty::named("Nat", vec![])
                            },
                        )]
                    };
                    let mut fields = Vec::new();
                    for (field, ty) in members {
                        fields.push(ast::RecordField {
                            private_span: None,
                            name: field.into(),
                            span,
                            ty: self.syntax_type(&ty, span)?,
                        });
                    }
                    self.output.records.push(ast::RecordDeclaration {
                        closed_span: None,
                        name: name.clone(),
                        name_span: span,
                        span,
                        generics: Vec::new(),
                        fields,
                    });
                }
                _ if super::narrative::builtin_fields(source, args).is_some() => {
                    role = match source.as_str() {
                        "Set" => 9,
                        "Dictionary" => 10,
                        "Group" => 11,
                        "Assessment" => 13,
                        "RuleViolation" => 14,
                        "Concern" => 15,
                        "RuleEvidence" => 57,
                        "Text" => 16,
                        "DuplicateKey" => 17,
                        _ => super::tree::role(source).unwrap_or(12),
                    };
                    let slot = self.output.records.len();
                    self.output.records.push(ast::RecordDeclaration {
                        closed_span: None,
                        name: name.clone(),
                        name_span: span,
                        span,
                        generics: vec![],
                        fields: vec![],
                    });
                    let mut fields = Vec::new();
                    for (field, ty) in
                        super::narrative::builtin_fields(source, args).expect("builtin fields")
                    {
                        fields.push(ast::RecordField {
                            private_span: None,
                            name: field.into(),
                            span,
                            ty: self.syntax_type(&ty, span)?,
                        });
                    }
                    self.output.records[slot].fields = fields;
                }
                _ => {
                    let declaration =
                        self.checker
                            .declarations
                            .get(source)
                            .cloned()
                            .ok_or_else(|| {
                                crate::failures::internal(
                                    crate::failures::Check::MissingSourceTypeDeclaration,
                                    "R013",
                                    span,
                                )
                            })?;
                    let declaration_span = declaration.span();
                    match declaration {
                        Declaration::Record(_) => {
                            let slot = self.output.records.len();
                            self.output.records.push(ast::RecordDeclaration {
                                closed_span: None,
                                name: name.clone(),
                                name_span: declaration_span,
                                span: declaration_span,
                                generics: Vec::new(),
                                fields: Vec::new(),
                            });
                            let members = self.checker.fields(ty, declaration_span)?;
                            let mut fields = Vec::new();
                            for (field, ty, span) in members {
                                fields.push(ast::RecordField {
                                    private_span: None,
                                    name: field,
                                    ty: self.syntax_type(&ty, span)?,
                                    span,
                                });
                            }
                            self.output.records[slot].fields = fields;
                        }
                        Declaration::Variant(original) => {
                            let slot = self.output.variants.len();
                            self.output.variants.push(ast::VariantDeclaration {
                                closed_span: None,
                                name: name.clone(),
                                name_span: declaration_span,
                                span: declaration_span,
                                generics: Vec::new(),
                                cases: Vec::new(),
                            });
                            let members = self.checker.cases(ty, declaration_span)?;
                            let mut cases = Vec::new();
                            for ((case, ty), original_case) in
                                members.into_iter().zip(&original.cases)
                            {
                                cases.push(ast::VariantCase {
                                    name: case,
                                    payload: ty
                                        .as_ref()
                                        .map(|t| self.syntax_type(t, original_case.span))
                                        .transpose()?,
                                    span: original_case.span,
                                });
                            }
                            self.output.variants[slot].cases = cases;
                        }
                    }
                }
            },
            Ty::Function(..) => {
                self.reserve_specialization(span)?;
                role = 5;
                let slot = self.output.variants.len();
                self.output.variants.push(ast::VariantDeclaration {
                    closed_span: None,
                    name: name.clone(),
                    name_span: span,
                    span,
                    generics: Vec::new(),
                    cases: vec![ast::VariantCase {
                        name: "Invalid".into(),
                        span,
                        payload: None,
                    }],
                });
                let dispatch_name = self.fresh("_rava_dispatch");
                self.dispatches.insert(
                    ty.clone(),
                    Dispatch {
                        name: dispatch_name,
                        variant: slot,
                        sites: Vec::new(),
                        keys: BTreeMap::new(),
                        built: false,
                    },
                );
            }
            _ => {
                return Err(crate::failures::internal(
                    crate::failures::Check::InvalidConcreteNominalType,
                    "R014",
                    span,
                ));
            }
        }
        let form = super::export::runtime_type(self.checker, ty, span)?;
        if let Ty::Named(source, arguments) = ty {
            let origin = self
                .checker
                .standard_intrinsics
                .declarations
                .get(source)
                .cloned()
                .or_else(|| match &form {
                    rava_source::identity::InlineType::Named { declaration, .. }
                        if matches!(
                            declaration.module,
                            rava_source::identity::ModuleIdentity::Core { .. }
                        ) =>
                    {
                        Some(crate::standard_intrinsics::DeclarationOrigin {
                            key: declaration.clone(),
                            public: true,
                        })
                    }
                    _ => None,
                });
            if let Some(origin) = origin {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.syntax_type(argument, span))
                    .collect::<Result<Vec<_>, _>>()?;
                self.nominals
                    .insert(name.clone(), NormalizedNominal { origin, arguments });
            }
        }
        if let Ty::Function(parameters, result, _) = ty {
            for (_, parameter) in parameters {
                self.syntax_type(parameter, span)?;
            }
            self.syntax_type(result, span)?;
        }
        let size = form.encoded_len(65_536).expect("admitted checked form");
        self.form_bytes = self.form_bytes.saturating_add(size);
        if self.form_bytes > 1_048_576 {
            return Err(type_diagnostics::limit(
                "type metadata bytes",
                1_048_576,
                self.form_bytes,
                "R068",
                span,
            ));
        }
        if let Ty::Named(rule, _) = ty
            && let Some(rule) = rule.strip_prefix("$Validated:")
        {
            let public = self
                .checker
                .standard_intrinsics
                .symbols
                .get(&(rava_source::identity::SymbolKind::Rule, rule.into()))
                .is_some_and(|origin| origin.public);
            self.rule_public.insert(name.clone(), public);
        }
        self.retain_concept(&name, ty, span)?;
        self.forms.insert(name.clone(), form);
        self.roles
            .push((name.clone(), role, self.checker.display_type(ty, span)?));
        Ok(ast_type(&name, span))
    }
    fn type_name(&mut self, ty: &Ty, span: Span) -> Result<String, Diagnostic> {
        let ast::Type::Named(name) = self.syntax_type(ty, span)? else {
            return Err(crate::failures::internal(
                crate::failures::Check::ExpectedANormalizedNominalType,
                "R013",
                span,
            ));
        };
        Ok(name.name)
    }
    fn case_name(
        &mut self,
        ty: &Ty,
        index: usize,
        span: Span,
    ) -> Result<(String, String), Diagnostic> {
        let owner = self.type_name(ty, span)?;
        let variant = self
            .output
            .variants
            .iter()
            .find(|v| v.name == owner)
            .ok_or_else(|| {
                crate::failures::internal(
                    crate::failures::Check::ExpectedANormalizedVariant,
                    "R023",
                    span,
                )
            })?;
        let case = variant.cases.get(index).ok_or_else(|| {
            crate::failures::internal(
                crate::failures::Check::NormalizedCaseIndexIsUnavailable,
                "R023",
                span,
            )
        })?;
        Ok((owner, case.name.clone()))
    }
    fn constructed(
        &mut self,
        ty: &Ty,
        case: usize,
        payload: Option<ast::Expr>,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let (owner, case) = self.case_name(ty, case, span)?;
        Ok(construct(&owner, &case, payload, span))
    }
    fn pair_value(
        &mut self,
        left_type: &Ty,
        right_type: &Ty,
        left: ast::Expr,
        right: ast::Expr,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let owner = self.type_name(&Ty::pair(left_type.clone(), right_type.clone()), span)?;
        Ok(record(
            &owner,
            vec![("left".into(), left), ("right".into(), right)],
            span,
        ))
    }
    fn request_function(
        &mut self,
        index: usize,
        arguments: Vec<Ty>,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let key = (index, arguments.clone());
        if let Some(name) = self.function_names.get(&key) {
            return Ok(name.clone());
        }
        if self.specialization_count() >= MAX_SPECIALIZATIONS {
            return Err(type_diagnostics::limit(
                "specialized functions",
                MAX_SPECIALIZATIONS,
                self.specialization_count() + 1,
                "R014",
                span,
            ));
        }
        let source = self.checker.functions[index].as_ref().ok_or_else(|| {
            crate::failures::internal(
                crate::failures::Check::FunctionBodyWasNotChecked,
                "R016",
                span,
            )
        })?;
        if source.signature.rigids.len() != arguments.len() {
            return Err(crate::failures::internal(
                crate::failures::Check::SpecializationTypeArgumentCountDiffers,
                "R014",
                span,
            ));
        }
        let name = if source.name == "main" && !self.checker.globals.is_empty() {
            self.fresh("_rava_entry_body")
        } else if arguments.is_empty() && !source.lambda {
            source.name.clone()
        } else {
            self.fresh("_rava_function")
        };
        self.function_names.insert(key, name.clone());
        self.queue.push_back((index, arguments, name.clone()));
        Ok(name)
    }
    fn normalized_signature(
        &mut self,
        ty: &Ty,
        span: Span,
    ) -> Result<NormalizedSignature, Diagnostic> {
        let Ty::Function(params, result, effects) = ty else {
            return Err(crate::failures::internal(
                crate::failures::Check::ExpectedAFunctionSignature,
                "R016",
                span,
            ));
        };
        let mut parameters = Vec::new();
        for (i, (label, ty)) in params.iter().enumerate() {
            parameters.push((
                label.clone(),
                format!("_arg{i}"),
                self.syntax_type(ty, span)?,
            ));
        }
        Ok((parameters, self.syntax_type(result, span)?, *effects))
    }
    fn build_function(
        &mut self,
        index: usize,
        arguments: Vec<Ty>,
        name: String,
    ) -> Result<(), Diagnostic> {
        let source = self.checker.functions[index]
            .as_ref()
            .expect("checked function")
            .clone();
        let substitution = source
            .signature
            .rigids
            .iter()
            .copied()
            .zip(arguments)
            .collect::<BTreeMap<_, _>>();
        super::ownership::check_specialized(self.checker, &source, &substitution)?;
        let mut parameters = Vec::new();
        for (i, binding) in source.captures.iter().enumerate() {
            let ty = self.concrete(&binding.ty, &substitution, binding.span)?;
            parameters.push((
                capture_label(
                    &Ty::Function(
                        source.signature.parameters.clone(),
                        Box::new(source.signature.result.clone()),
                        source.signature.effects,
                    ),
                    i,
                ),
                bind_name(binding),
                self.syntax_type(&ty, binding.span)?,
            ));
        }
        for parameter in &source.parameters {
            let ty = self.concrete(&parameter.binding.ty, &substitution, parameter.binding.span)?;
            parameters.push((
                parameter.label.clone(),
                bind_name(&parameter.binding),
                self.syntax_type(&ty, parameter.binding.span)?,
            ));
        }
        let result = self.concrete(&source.signature.result, &substitution, source.span)?;
        let result = self.syntax_type(&result, source.span)?;
        let body = self.statements(&source.body, &substitution, &mut Vec::new())?;
        self.retain_source_origin(
            &name,
            source.source_origin.as_ref(),
            &substitution,
            source.span,
        )?;
        self.output.functions.push(function(
            name,
            parameters,
            result,
            source.signature.effects,
            body,
            source.span,
        ));
        Ok(())
    }
    fn capture_arguments(&self, index: usize, span: Span) -> Vec<(String, ast::Expr)> {
        let f = self.checker.functions[index]
            .as_ref()
            .expect("checked function");
        let signature = Ty::Function(
            f.signature.parameters.clone(),
            Box::new(f.signature.result.clone()),
            f.signature.effects,
        );
        f.captures
            .iter()
            .enumerate()
            .map(|(i, b)| (capture_label(&signature, i), name(bind_name(b), span)))
            .collect()
    }
    fn initialization_entry(&mut self) -> Result<(), Diagnostic> {
        if self.checker.globals.is_empty() {
            return Ok(());
        }
        let Some(index) = self.checker.names.get("main").copied() else {
            return Ok(());
        };
        let f = self.checker.functions[index]
            .as_ref()
            .expect("checked entry");
        if !f.signature.rigids.is_empty() {
            return Ok(());
        }
        let entry_parameters = f.parameters.clone();
        let entry_origin = f.source_origin.clone().map(|mut origin| {
            let ordinal = if matches!(
                origin.derivation,
                rava_core::source_ownership::SourceDerivation::SourceLowering { ordinal: 0 }
            ) {
                self.checker
                    .source_ordinals
                    .get(&origin.declaration)
                    .copied()
                    .unwrap_or(1)
            } else {
                0
            };
            origin.derivation =
                rava_core::source_ownership::SourceDerivation::SourceLowering { ordinal };
            origin
        });
        let span = f.span;
        let result = self.concrete(&f.signature.result, &BTreeMap::new(), span)?;
        let result = self.syntax_type(&result, span)?;
        let effects = f.signature.effects;
        let mut body = Vec::new();
        for constant in &self.checker.initialization.clone() {
            let binding = self.checker.globals[constant].clone();
            let initializer = self.checker.names[&format!("$init:{constant}")];
            let target = self.request_function(initializer, vec![], binding.span)?;
            body.push(ast::Statement::Let {
                name: bind_name(&binding),
                span: binding.span,
                annotation: None,
                value: call(
                    &target,
                    self.capture_arguments(initializer, binding.span),
                    binding.span,
                ),
            });
        }
        let mut parameters = Vec::new();
        let mut arguments = self.capture_arguments(index, span);
        for parameter in entry_parameters {
            let ty = self.concrete(
                &parameter.binding.ty,
                &BTreeMap::new(),
                parameter.binding.span,
            )?;
            let name = bind_name(&parameter.binding);
            arguments.push((
                parameter.label.clone(),
                self::name(name.clone(), parameter.binding.span),
            ));
            parameters.push((
                parameter.label,
                name,
                self.syntax_type(&ty, parameter.binding.span)?,
            ));
        }
        let target = self.request_function(index, vec![], span)?;
        body.push(ast::Statement::Return(call(&target, arguments, span)));
        self.retain_source_origin("main", entry_origin.as_ref(), &BTreeMap::new(), span)?;
        self.output.functions.push(function(
            "main".into(),
            parameters,
            result,
            effects,
            body,
            span,
        ));
        Ok(())
    }
    pub(super) fn run(mut self) -> Result<Prepared, Diagnostic> {
        self.initialization_entry()?;
        for (source, declaration) in &self.checker.declarations {
            if declaration.generics().is_empty() {
                self.syntax_type(&Ty::Named(source.clone(), Vec::new()), declaration.span())?;
            }
        }
        for (index, source) in self.checker.functions.iter().enumerate() {
            if let Some(source) = source
                && source.signature.rigids.is_empty()
                && !source.lambda
            {
                self.request_function(index, Vec::new(), source.span)?;
            }
        }
        loop {
            while let Some((index, args, name)) = self.queue.pop_front() {
                self.build_function(index, args, name)?;
            }
            let pending = self
                .dispatches
                .iter()
                .find(|(_, d)| !d.built)
                .map(|(ty, _)| ty.clone());
            if let Some(signature) = pending {
                self.build_dispatch(&signature)?;
            } else {
                break;
            }
        }
        self.output.tokens = self.checker.module.tokens.clone();
        self.output.domain = self.checker.module.domain.clone();
        let mut explanations = Vec::new();
        for (name, rule) in &self.checker.rules {
            let legacy_name = self
                .checker
                .module
                .domain
                .as_ref()
                .map_or_else(|| name.clone(), |domain| format!("{domain}.{name}"));
            let p = presentation::Presentation::prepare_iter(
                self.checker.presentation_context(),
                rule.declaration.span,
                std::iter::once(&rule.subject),
                std::iter::once(name.as_str()).chain(rule.selector.as_deref()),
            )?;
            let name = if self.checker.solver.presentation.is_some() {
                p.name(name)?
            } else {
                legacy_name
            };
            explanations.push(rava_core::NarrativeExplanation {
                operation: "rule".into(),
                span: rule.declaration.span,
                name,
                input_type: self
                    .checker
                    .display_type(&rule.subject, rule.declaration.span)?,
                output_type: "Bool / checked evidence / assessment".into(),
                selector: rule
                    .selector
                    .as_deref()
                    .map(|name| p.name(name))
                    .transpose()?,
                counting_policy: rule.policy.clone(),
                threshold: rule.threshold.clone(),
                fingerprint: Some(rule.fingerprint.clone()),
                dependencies: rule.dependencies.clone(),
            });
        }
        for (operation, span, row, _, input, output, _) in &self.checker.query_origins {
            explanations.push(rava_core::NarrativeExplanation {
                operation: operation.clone(),
                span: *span,
                name: row.clone(),
                input_type: self
                    .checker
                    .display_type(&self.checker.solver.resolve_checked(input, *span)?, *span)?,
                output_type: self
                    .checker
                    .display_type(&self.checker.solver.resolve_checked(output, *span)?, *span)?,
                selector: None,
                counting_policy: None,
                threshold: None,
                fingerprint: None,
                dependencies: vec![],
            });
        }
        Ok(Prepared {
            source_concepts: concepts::source_concepts(self.checker)?,
            concepts: self.concepts,
            function_origins: self.function_origins,
            module: self.output,
            roles: self.roles,
            nominals: self.nominals,
            forms: self.forms,
            rule_public: self.rule_public,
            rules: self
                .rules
                .into_values()
                .flat_map(BTreeMap::into_values)
                .collect(),
            explanations,
            semantic_facts: Vec::new(),
        })
    }
    fn dispatch_name(&mut self, signature: &Ty, span: Span) -> Result<String, Diagnostic> {
        self.syntax_type(signature, span)?;
        Ok(self.dispatches[signature].name.clone())
    }
    fn reserve_specialization(&self, span: Span) -> Result<(), Diagnostic> {
        if self.specialization_count() >= MAX_SPECIALIZATIONS {
            Err(type_diagnostics::limit(
                "specialized functions",
                MAX_SPECIALIZATIONS,
                self.specialization_count() + 1,
                "R014",
                span,
            ))
        } else {
            Ok(())
        }
    }
    fn specialization_count(&self) -> usize {
        self.function_names.len()
            + self.helper_names.len()
            + self.dispatches.len()
            + self
                .dispatches
                .values()
                .map(|dispatch| dispatch.sites.len())
                .sum::<usize>()
    }
    fn add_site(
        &mut self,
        signature: &Ty,
        key: String,
        target: SiteTarget,
        captures: Vec<(Ty, ast::Expr)>,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let owner = self.type_name(signature, span)?;
        let existing = self.dispatches[signature].keys.get(&key).copied();
        let index = if let Some(index) = existing {
            index
        } else {
            if self.specialization_count() >= MAX_SPECIALIZATIONS {
                return Err(type_diagnostics::limit(
                    "specialized functions",
                    MAX_SPECIALIZATIONS,
                    self.specialization_count() + 1,
                    "R014",
                    span,
                ));
            }
            if self.dispatches[signature].sites.len() >= 127 {
                return Err(type_diagnostics::limit(
                    "closure alternatives for this signature",
                    127,
                    self.dispatches[signature].sites.len() + 1,
                    "R014",
                    span,
                ));
            }
            let environment = if captures.is_empty() {
                None
            } else {
                Some(self.fresh("RavaEnvironment"))
            };
            let mut fields = Vec::new();
            for (i, (ty, _)) in captures.iter().enumerate() {
                fields.push((format!("capture{i}"), self.syntax_type(ty, span)?));
            }
            if let Some(environment) = &environment {
                self.roles
                    .push((environment.clone(), 0, "closure environment".into()));
                self.output.records.push(ast::RecordDeclaration {
                    closed_span: None,
                    name: environment.clone(),
                    name_span: span,
                    span,
                    generics: Vec::new(),
                    fields: fields
                        .iter()
                        .map(|(name, ty)| ast::RecordField {
                            private_span: None,
                            name: name.clone(),
                            ty: ty.clone(),
                            span,
                        })
                        .collect(),
                });
            }
            // Capture type normalization can itself register dispatchers.
            self.reserve_specialization(span)?;
            let constructor = self.fresh("_rava_closure");
            let dispatch = self
                .dispatches
                .get_mut(signature)
                .expect("registered dispatch");
            let index = dispatch.sites.len();
            let case = format!("Closure{index}");
            self.output.variants[dispatch.variant]
                .cases
                .push(ast::VariantCase {
                    name: case.clone(),
                    span,
                    payload: environment.as_ref().map(|name| ast_type(name, span)),
                });
            dispatch.sites.push(Site {
                case,
                constructor,
                environment,
                fields,
                target,
            });
            dispatch.keys.insert(key, index);
            dispatch.built = false;
            index
        };
        let site = self.dispatches[signature].sites[index].clone();
        if !self.function_origins.contains_key(&site.constructor) {
            let parameters: Vec<_> = site
                .fields
                .iter()
                .enumerate()
                .map(|(i, (_, ty))| (format!("capture{i}"), format!("_capture{i}"), ty.clone()))
                .collect();
            let payload = site.environment.as_ref().map(|environment| {
                record(
                    environment,
                    site.fields
                        .iter()
                        .enumerate()
                        .map(|(i, (field, _))| (field.clone(), name(format!("_capture{i}"), span)))
                        .collect(),
                    span,
                )
            });
            let result = ast_type(&owner, span);
            self.function_origins.insert(
                site.constructor.clone(),
                super::source_origins::NormalizedOrigin::Generated(
                    super::source_origins::LoweringRecipe {
                        kind: super::source_origins::LoweringKind::ClosureConstruct {
                            case: index + 1,
                        },
                        types: parameters
                            .iter()
                            .map(|(_, _, ty)| ty.clone())
                            .chain([result.clone()])
                            .collect(),
                        targets: vec![self.dispatches[signature].name.clone()],
                    },
                ),
            );
            self.output.functions.push(function(
                site.constructor.clone(),
                parameters,
                result,
                0,
                vec![return_stmt(construct(&owner, &site.case, payload, span))],
                span,
            ));
        }
        Ok(call(
            &site.constructor,
            captures
                .into_iter()
                .enumerate()
                .map(|(i, (_, value))| (format!("capture{i}"), value))
                .collect(),
            span,
        ))
    }
    fn closure(
        &mut self,
        target: &Target,
        captures: &[Binding],
        signature: &Ty,
        substitution: &Substitution,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let captures = if let Target::Named(index, _) = target {
            self.checker.functions[*index]
                .as_ref()
                .expect("checked closure")
                .captures
                .clone()
        } else {
            captures.to_vec()
        };
        let (key, target) = match target {
            Target::Named(index, args) => {
                let args = args
                    .iter()
                    .map(|t| self.concrete(t, substitution, span))
                    .collect::<Result<Vec<_>, _>>()?;
                let key = format!("function:{index}:{args:?}");
                let name = self.request_function(*index, args, span)?;
                (key, SiteTarget::Function(name))
            }
            Target::Primitive(name, raw) => {
                let signature = Ty::Function(
                    raw.parameters
                        .iter()
                        .map(|(n, t)| {
                            self.concrete(t, substitution, span)
                                .map(|ty| (n.clone(), ty))
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                    Box::new(self.concrete(&raw.result, substitution, span)?),
                    raw.effects,
                );
                let key = format!("primitive:{name}:{signature:?}");
                let helper = self.helper(name, &signature, span)?;
                (key, SiteTarget::Function(helper))
            }
            Target::Local(value) => return self.expression(value, substitution, &mut Vec::new()),
            Target::Standard(..) | Target::Adapter(..) => {
                return Err(crate::failures::internal(
                    crate::failures::Check::SemanticCallTargetIsAbsent,
                    "R068",
                    span,
                ));
            }
        };
        let captures = captures
            .iter()
            .map(|binding| {
                Ok((
                    self.concrete(&binding.ty, substitution, binding.span)?,
                    name(bind_name(binding), binding.span),
                ))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        self.add_site(signature, key, target, captures, span)
    }
    fn build_dispatch(&mut self, signature: &Ty) -> Result<(), Diagnostic> {
        let dispatch = self.dispatches[signature].clone();
        let span = self.output.variants[dispatch.variant].span;
        let owner = self.output.variants[dispatch.variant].name.clone();
        self.dispatches
            .get_mut(signature)
            .expect("registered dispatch")
            .built = true;
        let (mut parameters, result, effects) = self.normalized_signature(signature, span)?;
        let signature_parameters = parameters.clone();
        let self_label = callee_label(signature);
        parameters.insert(
            0,
            (
                self_label.clone(),
                "_closure".into(),
                ast_type(&owner, span),
            ),
        );
        let mut arms = vec![case_arm(
            &owner,
            "Invalid",
            None,
            vec![ast::Statement::CoreTrap(span)],
            span,
        )];
        let mut targets = Vec::new();
        for site in dispatch.sites {
            let mut arguments = Vec::new();
            let environment_binding = site.environment.as_ref().map(|_| "_environment".to_owned());
            let target = match &site.target {
                SiteTarget::Function(target) => {
                    for (index, _) in site.fields.iter().enumerate() {
                        arguments.push((
                            capture_label(signature, index),
                            field(name("_environment", span), &format!("capture{index}"), span),
                        ));
                    }
                    target.clone()
                }
                SiteTarget::Adapter(source) => {
                    let source_dispatch = self.dispatch_name(source, span)?;
                    arguments.push((
                        callee_label(source),
                        field(name("_environment", span), "capture0", span),
                    ));
                    source_dispatch
                }
            };
            for (label, local, _) in &signature_parameters {
                arguments.push((label.clone(), name(local, span)));
            }
            targets.push(target.clone());
            arms.push(case_arm(
                &owner,
                &site.case,
                environment_binding,
                vec![return_stmt(call(&target, arguments, span))],
                span,
            ));
        }
        let body = vec![return_stmt(match_expr(name("_closure", span), arms, span))];
        self.function_origins.insert(
            dispatch.name.clone(),
            super::source_origins::NormalizedOrigin::Generated(
                super::source_origins::LoweringRecipe {
                    kind: super::source_origins::LoweringKind::ClosureDispatch,
                    types: parameters
                        .iter()
                        .map(|(_, _, ty)| ty.clone())
                        .chain([result.clone()])
                        .collect(),
                    targets,
                },
            ),
        );
        let generated = function(
            dispatch.name.clone(),
            parameters,
            result,
            effects,
            body,
            span,
        );
        if let Some(index) = self
            .output
            .functions
            .iter()
            .position(|f| f.name == dispatch.name)
        {
            self.output.functions[index] = generated;
        } else {
            self.output.functions.push(generated);
        }
        Ok(())
    }
    fn expression(
        &mut self,
        e: &Expr,
        substitution: &Substitution,
        loops: &mut Vec<LoopContext>,
    ) -> Result<ast::Expr, Diagnostic> {
        self.tick(e.span)?;
        let span = e.span;
        let ty = self.concrete(&e.ty, substitution, span)?;
        match &e.kind {
            Kind::Record(fields) => self.record_expression(fields, &ty, substitution, loops, span),
            _ => self.general_expression(e, substitution, loops, ty, span),
        }
    }

    #[inline(never)]
    fn record_expression(
        &mut self,
        fields: &[(String, Expr)],
        ty: &Ty,
        substitution: &Substitution,
        loops: &mut Vec<LoopContext>,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let owner = self.type_name(ty, span)?;
        let mut values = Vec::new();
        for (name, e) in fields {
            values.push((name.clone(), self.expression(e, substitution, loops)?));
        }
        Ok(record(&owner, values, span))
    }

    #[inline(never)]
    fn general_expression(
        &mut self,
        e: &Expr,
        substitution: &Substitution,
        loops: &mut Vec<LoopContext>,
        ty: Ty,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let result = match &e.kind {
            Kind::Missing(_) => {
                return Err(crate::failures::lowered(
                    crate::failures::Check::CompleteNormalizedExpression,
                    "E_PARSE",
                    "R007",
                    "An expression is needed here.",
                    span,
                ));
            }
            Kind::Literal(kind) => ast::Expr::new(kind.clone(), span),
            Kind::Binding(binding) => name(bind_name(binding), span),
            Kind::Construct { case, payload } => {
                let payload = payload
                    .as_ref()
                    .map(|p| self.expression(p, substitution, loops))
                    .transpose()?;
                self.constructed(&ty, *case, payload, span)?
            }
            Kind::Record(fields) => {
                self.record_expression(fields, &ty, substitution, loops, span)?
            }
            Kind::Project(value, property, property_span) => field(
                self.expression(value, substitution, loops)?,
                property,
                *property_span,
            ),
            Kind::Pair(left, right) => {
                let owner = self.type_name(&ty, span)?;
                record(
                    &owner,
                    vec![
                        ("left".into(), self.expression(left, substitution, loops)?),
                        ("right".into(), self.expression(right, substitution, loops)?),
                    ],
                    span,
                )
            }
            Kind::List(elements) => {
                let Ty::Named(_, args) = &ty else {
                    return Err(crate::failures::internal(
                        crate::failures::Check::ListTypeExpected,
                        "R014",
                        span,
                    ));
                };
                let owner = self.type_name(&ty, span)?;
                let link = self.type_name(&Ty::pair(args[0].clone(), ty.clone()), span)?;
                let elements = elements
                    .iter()
                    .map(|e| self.expression(e, substitution, loops))
                    .collect::<Result<_, _>>()?;
                ast::Expr::new(
                    ast::ExprKind::CoreList(Box::new(ast::CoreListExpr {
                        list: owner,
                        link,
                        elements,
                    })),
                    span,
                )
            }
            Kind::Unary(op, value) => ast::Expr::new(
                ast::ExprKind::Unary(*op, Box::new(self.expression(value, substitution, loops)?)),
                span,
            ),
            Kind::Binary(op, left, right) => {
                let left_value = self.expression(left, substitution, loops)?;
                let right_value = self.expression(right, substitution, loops)?;
                if *op == ast::Binary::Divide {
                    let input = self.concrete(&left.ty, substitution, span)?;
                    let sig = Ty::Function(
                        vec![("left".into(), input.clone()), ("right".into(), input)],
                        Box::new(ty.clone()),
                        0,
                    );
                    let helper = self.helper("_divide", &sig, span)?;
                    call(
                        &helper,
                        vec![("left".into(), left_value), ("right".into(), right_value)],
                        span,
                    )
                } else if matches!(op, ast::Binary::Add | ast::Binary::Multiply)
                    && matches!(self.concrete(&left.ty, substitution, span)?, Ty::Named(ref name, _) if name == "Nat")
                {
                    // Closed over the naturals (Design 117). Only a prelude
                    // helper may build a Nat from its Int.
                    let nat = Ty::named("Nat", vec![]);
                    let sig = Ty::Function(
                        vec![("left".into(), nat.clone()), ("right".into(), nat.clone())],
                        Box::new(nat),
                        0,
                    );
                    let operation = if *op == ast::Binary::Add {
                        "_nat_add"
                    } else {
                        "_nat_multiply"
                    };
                    let helper = self.helper(operation, &sig, span)?;
                    call(
                        &helper,
                        vec![("left".into(), left_value), ("right".into(), right_value)],
                        span,
                    )
                } else if matches!(
                    op,
                    ast::Binary::Less
                        | ast::Binary::LessEqual
                        | ast::Binary::Greater
                        | ast::Binary::GreaterEqual
                ) && matches!(self.concrete(&left.ty,substitution, span)?,Ty::Named(ref name,_) if ["Nat","Index","Position","Instant","Duration"].contains(&name.as_str()))
                {
                    let source = self.concrete(&left.ty, substitution, span)?;
                    binary(
                        *op,
                        self.opaque_integer(&source, left_value, span),
                        self.opaque_integer(&source, right_value, span),
                        span,
                    )
                } else {
                    binary(*op, left_value, right_value, span)
                }
            }
            Kind::Call { target, arguments } => {
                if let Target::Primitive(operation, signature) = target
                    && let Some(path) = operation.strip_prefix("_extract_path:")
                {
                    let input = self.expression(&arguments[0].1, substitution, loops)?;
                    let input_type =
                        self.concrete(&signature.parameters[0].1, substitution, span)?;
                    return self.path_expression(path, input_type, input, &ty, span);
                }
                // Only attested calls from the bundled List source can enter
                // this branch. Evaluation remains in written argument order.
                if let Target::Standard(intrinsic, _) = target
                    && matches!(
                        intrinsic.operation,
                        rava_core::CollectionOp::ListPrepend | rava_core::CollectionOp::ListReverse
                    )
                {
                    let mut evaluated = BTreeMap::new();
                    let mut statements = Vec::new();
                    for (label, value) in arguments {
                        let local = self.temp();
                        let normalized = self.expression(value, substitution, loops)?;
                        statements.push(let_stmt(local.clone(), normalized, value.span));
                        evaluated.insert(label.as_str(), name(local, value.span));
                    }
                    let result = if intrinsic.operation == rava_core::CollectionOp::ListPrepend {
                        let Ty::Named(_, elements) = &ty else {
                            return Err(crate::failures::internal(
                                crate::failures::Check::ListTypeExpected,
                                "R014",
                                span,
                            ));
                        };
                        let link = self.pair_value(
                            &elements[0],
                            &ty,
                            evaluated.remove("value").unwrap(),
                            evaluated.remove("to").unwrap(),
                            span,
                        )?;
                        self.constructed(&ty, 1, Some(link), span)?
                    } else {
                        let signature = Ty::Function(
                            vec![("input".into(), ty.clone()), ("onto".into(), ty.clone())],
                            Box::new(ty.clone()),
                            0,
                        );
                        let helper = self.helper("_reverse", &signature, span)?;
                        let empty = self.constructed(&ty, 0, None, span)?;
                        call(
                            &helper,
                            vec![
                                ("input".into(), evaluated.remove("in").unwrap()),
                                ("onto".into(), empty),
                            ],
                            span,
                        )
                    };
                    return Ok(core_block(statements, result, span));
                }
                let direct = match target {
                    Target::Standard(intrinsic, signature)
                        if intrinsic.operation == rava_core::CollectionOp::HttpServe =>
                    {
                        let handler =
                            self.concrete(&signature.parameters[2].1, substitution, span)?;
                        Some((
                            ast::Intrinsic::HttpServe {
                                dispatcher: self.dispatch_name(&handler, span)?,
                            },
                            signature,
                        ))
                    }
                    // `run workers` runs each plan's work closure through the
                    // dispatcher of the closure's type (Design 112).
                    Target::Standard(intrinsic, signature)
                        if intrinsic.operation == rava_core::CollectionOp::RunWorkers =>
                    {
                        let plans =
                            self.concrete(&signature.parameters[0].1, substitution, span)?;
                        let Ty::Named(_, elements) = &plans else {
                            return Err(crate::failures::internal(
                                crate::failures::Check::TaskListExpected,
                                "R058",
                                span,
                            ));
                        };
                        let work = self
                            .checker
                            .fields(&elements[0], span)?
                            .into_iter()
                            .find(|(name, ..)| name == "work")
                            .map(|(_, ty, ..)| ty)
                            .ok_or_else(|| {
                                crate::failures::internal(
                                    crate::failures::Check::TaskListExpected,
                                    "R058",
                                    span,
                                )
                            })?;
                        let work = self.concrete(&work, substitution, span)?;
                        Some((
                            ast::Intrinsic::Workers {
                                dispatcher: self.dispatch_name(&work, span)?,
                            },
                            signature,
                        ))
                    }
                    Target::Standard(intrinsic, signature) => Some((
                        ast::Intrinsic::Collection(intrinsic.operation as u32),
                        signature,
                    )),
                    Target::Adapter(bridge, signature) => {
                        // Each callback argument runs through its closure's
                        // dispatch function (Design 61 section 5).
                        let mut callbacks = Vec::new();
                        for (index, (_, parameter)) in signature.parameters.iter().enumerate() {
                            let concrete = self.concrete(parameter, substitution, span)?;
                            if matches!(concrete, Ty::Function(..)) {
                                callbacks
                                    .push((index as u32, self.dispatch_name(&concrete, span)?));
                            }
                        }
                        Some((
                            ast::Intrinsic::Adapter {
                                adapter: bridge.adapter,
                                operation: bridge.operation,
                                callbacks,
                            },
                            signature,
                        ))
                    }
                    _ => None,
                };
                if let Some((operation, signature)) = direct {
                    let mut evaluated = BTreeMap::new();
                    let mut statements = Vec::new();
                    for (label, value) in arguments {
                        let local = self.temp();
                        let normalized = self.expression(value, substitution, loops)?;
                        statements.push(let_stmt(local.clone(), normalized, value.span));
                        evaluated.insert(label.clone(), name(local, value.span));
                    }
                    let values = signature
                        .parameters
                        .iter()
                        .map(|(label, _)| {
                            evaluated.remove(label).ok_or_else(|| {
                                crate::failures::internal(
                                    crate::failures::Check::SemanticCallSignatureIsAbsent,
                                    "R068",
                                    span,
                                )
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let result = self.syntax_type(&ty, span)?;
                    return Ok(core_block(
                        statements,
                        ast::Expr::new(
                            ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                                operation,
                                arguments: values,
                                result,
                            })),
                            span,
                        ),
                        span,
                    ));
                }
                let mut values = Vec::new();
                let target_name = match target {
                    Target::Named(index, args) => {
                        values.extend(self.capture_arguments(*index, span));
                        let args = args
                            .iter()
                            .map(|t| self.concrete(t, substitution, span))
                            .collect::<Result<Vec<_>, _>>()?;
                        self.request_function(*index, args, span)?
                    }
                    Target::Primitive(name, sig) => {
                        let signature = Ty::Function(
                            sig.parameters
                                .iter()
                                .map(|(n, t)| {
                                    self.concrete(t, substitution, span)
                                        .map(|ty| (n.clone(), ty))
                                })
                                .collect::<Result<Vec<_>, _>>()?,
                            Box::new(self.concrete(&sig.result, substitution, span)?),
                            sig.effects,
                        );
                        self.helper(name, &signature, span)?
                    }
                    Target::Local(value) => {
                        let signature = self.concrete(&value.ty, substitution, span)?;
                        let dispatch = self.dispatch_name(&signature, span)?;
                        values.push((
                            callee_label(&signature),
                            self.expression(value, substitution, loops)?,
                        ));
                        dispatch
                    }
                    Target::Standard(..) | Target::Adapter(..) => {
                        unreachable!("handled direct standard and adapter calls")
                    }
                };
                for (label, value) in arguments {
                    values.push((label.clone(), self.expression(value, substitution, loops)?));
                }
                call(&target_name, values, span)
            }
            Kind::Function { target, captures } => {
                self.closure(target, captures, &ty, substitution, span)?
            }
            Kind::Coerce(value) => {
                let source = self.concrete(&value.ty, substitution, span)?;
                let value = self.expression(value, substitution, loops)?;
                if matches!(&source,Ty::Named(n,_) if n=="List") {
                    let sig = Ty::Function(vec![("in".into(), source)], Box::new(ty.clone()), 0);
                    let helper = self.helper("_coerce_function_list", &sig, span)?;
                    call(&helper, vec![("in".into(), value)], span)
                } else {
                    self.add_site(
                        &ty,
                        format!("adapter:{source:?}"),
                        SiteTarget::Adapter(source.clone()),
                        vec![(source, value)],
                        span,
                    )?
                }
            }
            Kind::Conditional(condition, yes, no) => conditional(
                self.expression(condition, substitution, loops)?,
                self.expression(yes, substitution, loops)?,
                self.expression(no, substitution, loops)?,
                span,
            ),
            Kind::Match { subject, arms, .. } => {
                let subject_type = self.concrete(&subject.ty, substitution, span)?;
                let subject = self.expression(subject, substitution, loops)?;
                let mut converted = Vec::new();
                let mut tested = false;
                for arm in arms {
                    let (pattern, test, prefix) =
                        self.pattern(&arm.pattern, &subject_type, substitution, arm.span)?;
                    tested |= test.is_some();
                    let guard = if let Some(guard) = &arm.guard {
                        let value = self.expression(guard, substitution, loops)?;
                        let value = if prefix.is_empty() {
                            value
                        } else {
                            core_block(prefix.clone(), value, guard.span)
                        };
                        // The nested test runs first, so the guard reads only
                        // names its pattern has bound.
                        Some(match test {
                            Some(test) => {
                                conditional(test, value, bool_expr(false, guard.span), guard.span)
                            }
                            None => value,
                        })
                    } else {
                        test
                    };
                    let mut statements = prefix;
                    statements.extend(self.statements(&arm.body, substitution, loops)?);
                    converted.push(ast::MatchArm {
                        pattern,
                        guard,
                        statements,
                        span: arm.span,
                    });
                }
                // The checker proved the nested arms exhaustive; the lowered
                // arms test nested parts in guards, so the core needs a final
                // arm that the checked program never reaches.
                if tested && !self.unguarded_cover(&subject_type, &converted, span)? {
                    converted.push(anything_arm(vec![ast::Statement::CoreTrap(span)], span));
                }
                match_expr(subject, converted, span)
            }
            Kind::Pipeline {
                initial,
                stages,
                subject,
                result,
            } => {
                let mut statements = Vec::new();
                let initial_value = self.expression(initial, substitution, loops)?;
                let initial_name = stages
                    .first()
                    .map_or_else(|| bind_name(subject), |(binding, _)| bind_name(binding));
                statements.push(let_stmt(initial_name, initial_value, initial.span));
                for (i, (_, value)) in stages.iter().enumerate() {
                    let target = stages
                        .get(i + 1)
                        .map_or_else(|| bind_name(subject), |(binding, _)| bind_name(binding));
                    statements.push(let_stmt(
                        target,
                        self.expression(value, substitution, loops)?,
                        value.span,
                    ));
                }
                let result = self.expression(result, substitution, loops)?;
                core_block(statements, result, span)
            }
            Kind::Repeat {
                state,
                initial,
                body,
                target,
            } => {
                let initial = self.expression(initial, substitution, loops)?;
                loops.push(LoopContext {
                    id: *target,
                    next: None,
                });
                let statements = self.statements(body, substitution, loops)?;
                loops.pop();
                ast::Expr::new(
                    ast::ExprKind::Repeat(Box::new(ast::RepeatExpr {
                        state: bind_name(state),
                        state_span: state.span,
                        initial: Box::new(initial),
                        statements,
                    })),
                    span,
                )
            }
            Kind::Propagate(value, result_type) => {
                let outcome_type = self.concrete(&value.ty, substitution, span)?;
                let outer_type = self.concrete(result_type, substitution, span)?;
                let value = self.expression(value, substitution, loops)?;
                let (owner, perfect) = self.case_name(&outcome_type, 0, span)?;
                let (_, imperfect) = self.case_name(&outcome_type, 1, span)?;
                let success = self.temp();
                let reason = self.temp();
                let carried = name(&reason, span);
                let returned = self.constructed(&outer_type, 1, Some(carried), span)?;
                match_expr(
                    value,
                    vec![
                        case_arm(
                            &owner,
                            &perfect,
                            Some(success.clone()),
                            vec![ast::Statement::Yield(name(success, span))],
                            span,
                        ),
                        case_arm(
                            &owner,
                            &imperfect,
                            Some(reason),
                            vec![return_stmt(returned)],
                            span,
                        ),
                    ],
                    span,
                )
            }
            Kind::Extract(value, index) => {
                let list_type = self.concrete(&value.ty, substitution, span)?;
                let mut parameters = Vec::new();
                let mut arguments = Vec::new();
                let helper_kind = if let Some(index) = index {
                    let index_type = self.concrete(&index.ty, substitution, index.span)?;
                    parameters.push(("index".into(), index_type));
                    arguments.push(("index".into(), self.expression(index, substitution, loops)?));
                    "_extract_index"
                } else {
                    "_extract_first"
                };
                parameters.push(("input".into(), list_type));
                arguments.push(("input".into(), self.expression(value, substitution, loops)?));
                let signature = Ty::Function(parameters, Box::new(ty), 0);
                let helper = self.helper(helper_kind, &signature, span)?;
                call(&helper, arguments, span)
            }
        };
        Ok(result)
    }
    /// The shallow pattern of a checked arm, the test its nested parts add
    /// (Design 117) and the statements that bind its nested names.
    #[allow(clippy::type_complexity)]
    fn pattern(
        &mut self,
        pattern: &Pattern,
        subject: &Ty,
        _substitution: &Substitution,
        _span: Span,
    ) -> Result<(ast::Pattern, Option<ast::Expr>, Vec<ast::Statement>), Diagnostic> {
        let span = pattern.span();
        let mut prefix = Vec::new();
        let mut test = None;
        let kind = match pattern {
            Pattern::Any(_) => ast::PatternKind::Anything,
            Pattern::Literal(value) => ast::PatternKind::Literal(value.clone()),
            Pattern::Bind(binding) => {
                return Err(crate::failures::internal(
                    crate::failures::Check::NestedPatternRequiresNormalization,
                    "R023",
                    binding.span,
                ));
            }
            Pattern::Case { case, payload, .. } => {
                let (owner, name) = self.case_name(subject, *case, span)?;
                let binding = match payload {
                    Some(payload) => {
                        let payload_type = self.payload_type(subject, *case, span)?;
                        let (local, nested, bindings) =
                            self.position(payload, &payload_type, span)?;
                        test = nested;
                        prefix = bindings;
                        Some((local, payload.span()))
                    }
                    None => None,
                };
                ast::PatternKind::Constructor(ast::ConstructorPattern::binding(
                    format!("{owner}.{name}"),
                    span,
                    binding,
                ))
            }
            Pattern::Fields(fields, _) => ast::PatternKind::Fields(
                fields
                    .iter()
                    .map(|(field, b)| ast::FieldPattern {
                        field: field.clone(),
                        field_span: span,
                        local: bind_name(b),
                        local_span: b.span,
                    })
                    .collect(),
            ),
            Pattern::Pair { left, right, .. } => {
                let (left_type, right_type) = pair_types(subject, span)?;
                let (left_local, left_test, left_bindings) =
                    self.position(left, &left_type, span)?;
                let (right_local, right_test, right_bindings) =
                    self.position(right, &right_type, span)?;
                test = both(left_test, right_test, span);
                prefix = left_bindings;
                prefix.extend(right_bindings);
                ast::PatternKind::Fields(vec![
                    ast::FieldPattern {
                        field: "left".into(),
                        field_span: span,
                        local: left_local,
                        local_span: left.span(),
                    },
                    ast::FieldPattern {
                        field: "right".into(),
                        field_span: span,
                        local: right_local,
                        local_span: right.span(),
                    },
                ])
            }
            Pattern::Cons { head, tail, .. } => {
                let (owner, case) = self.case_name(subject, 1, span)?;
                let payload = self.temp();
                prefix.push(let_stmt(
                    bind_name(head),
                    field(name(&payload, span), "left", head.span),
                    head.span,
                ));
                prefix.push(let_stmt(
                    bind_name(tail),
                    field(name(&payload, span), "right", tail.span),
                    tail.span,
                ));
                ast::PatternKind::Constructor(ast::ConstructorPattern::binding(
                    format!("{owner}.{case}"),
                    span,
                    Some((payload, span)),
                ))
            }
        };
        Ok((ast::Pattern { kind, span }, test, prefix))
    }
    /// The name holding the value at a nested position, the test of the
    /// pattern there and the statements binding its names.
    #[allow(clippy::type_complexity)]
    fn position(
        &mut self,
        pattern: &Pattern,
        ty: &Ty,
        span: Span,
    ) -> Result<(String, Option<ast::Expr>, Vec<ast::Statement>), Diagnostic> {
        if let Pattern::Bind(binding) = pattern {
            return Ok((bind_name(binding), None, Vec::new()));
        }
        let local = self.temp();
        let test = self.pattern_test(pattern, ty, name(&local, span), span)?;
        let bindings = self.pattern_bindings(pattern, ty, name(&local, span), span)?;
        Ok((local, test, bindings))
    }
    /// True when `value`, a name or a projection of one, matches `pattern`;
    /// `None` when every value does. It binds fresh names only.
    fn pattern_test(
        &mut self,
        pattern: &Pattern,
        ty: &Ty,
        value: ast::Expr,
        span: Span,
    ) -> Result<Option<ast::Expr>, Diagnostic> {
        self.tick(span)?;
        Ok(match pattern {
            Pattern::Any(_) | Pattern::Bind(_) => None,
            Pattern::Literal(literal) => {
                Some(binary(ast::Binary::Equal, value, literal.clone(), span))
            }
            Pattern::Pair { left, right, .. } => {
                let (left_type, right_type) = pair_types(ty, span)?;
                let left =
                    self.pattern_test(left, &left_type, field(value.clone(), "left", span), span)?;
                let right =
                    self.pattern_test(right, &right_type, field(value, "right", span), span)?;
                both(left, right, span)
            }
            Pattern::Case { case, payload, .. } => {
                let (owner, case_name) = self.case_name(ty, *case, span)?;
                let inner = match payload {
                    Some(payload) => {
                        let payload_type = self.payload_type(ty, *case, span)?;
                        let local = self.temp();
                        let test =
                            self.pattern_test(payload, &payload_type, name(&local, span), span)?;
                        Some((local, test))
                    }
                    None => None,
                };
                let only = self.case_count(ty, span)? == 1;
                match inner {
                    Some((_, None)) | None if only => None,
                    Some((local, test)) => {
                        let mut arms = vec![case_arm(
                            &owner,
                            &case_name,
                            Some(local),
                            vec![ast::Statement::Yield(
                                test.unwrap_or_else(|| bool_expr(true, span)),
                            )],
                            span,
                        )];
                        if !only {
                            arms.push(anything_arm(
                                vec![ast::Statement::Yield(bool_expr(false, span))],
                                span,
                            ));
                        }
                        Some(match_expr(value, arms, span))
                    }
                    None => Some(match_expr(
                        value,
                        vec![
                            case_arm(
                                &owner,
                                &case_name,
                                None,
                                vec![ast::Statement::Yield(bool_expr(true, span))],
                                span,
                            ),
                            anything_arm(vec![ast::Statement::Yield(bool_expr(false, span))], span),
                        ],
                        span,
                    )),
                }
            }
            Pattern::Fields(..) | Pattern::Cons { .. } => {
                return Err(crate::failures::internal(
                    crate::failures::Check::NestedPatternRequiresNormalization,
                    "R023",
                    span,
                ));
            }
        })
    }
    /// The statements binding the names of `pattern` from `value`, which run
    /// only where its test passed.
    fn pattern_bindings(
        &mut self,
        pattern: &Pattern,
        ty: &Ty,
        value: ast::Expr,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        self.tick(span)?;
        Ok(match pattern {
            Pattern::Any(_) | Pattern::Literal(_) => Vec::new(),
            Pattern::Bind(binding) => vec![let_stmt(bind_name(binding), value, binding.span)],
            Pattern::Pair { left, right, .. } => {
                let (left_type, right_type) = pair_types(ty, span)?;
                let mut out = self.pattern_bindings(
                    left,
                    &left_type,
                    field(value.clone(), "left", span),
                    span,
                )?;
                out.extend(self.pattern_bindings(
                    right,
                    &right_type,
                    field(value, "right", span),
                    span,
                )?);
                out
            }
            Pattern::Case {
                case,
                payload: Some(payload),
                ..
            } if !payload.bindings().is_empty() => {
                let (owner, case_name) = self.case_name(ty, *case, span)?;
                let payload_type = self.payload_type(ty, *case, span)?;
                let local = match &**payload {
                    Pattern::Bind(binding) => bind_name(binding),
                    _ => self.temp(),
                };
                let extracted = self.temp();
                let mut arms = vec![case_arm(
                    &owner,
                    &case_name,
                    Some(extracted.clone()),
                    vec![ast::Statement::Yield(name(&extracted, span))],
                    span,
                )];
                if self.case_count(ty, span)? > 1 {
                    arms.push(anything_arm(vec![ast::Statement::CoreTrap(span)], span));
                }
                let mut out = vec![let_stmt(&local, match_expr(value, arms, span), span)];
                if !matches!(&**payload, Pattern::Bind(_)) {
                    out.extend(self.pattern_bindings(
                        payload,
                        &payload_type,
                        name(&local, span),
                        span,
                    )?);
                }
                out
            }
            Pattern::Case { .. } => Vec::new(),
            Pattern::Fields(..) | Pattern::Cons { .. } => {
                return Err(crate::failures::internal(
                    crate::failures::Check::NestedPatternRequiresNormalization,
                    "R023",
                    span,
                ));
            }
        })
    }
    fn payload_type(&self, ty: &Ty, case: usize, span: Span) -> Result<Ty, Diagnostic> {
        self.checker.cases(ty, span)?[case]
            .1
            .clone()
            .ok_or_else(|| {
                crate::failures::internal(crate::failures::Check::PatternPayloadArity, "R023", span)
            })
    }
    fn case_count(&mut self, ty: &Ty, span: Span) -> Result<usize, Diagnostic> {
        let owner = self.type_name(ty, span)?;
        self.output
            .variants
            .iter()
            .find(|v| v.name == owner)
            .map(|variant| variant.cases.len())
            .ok_or_else(|| {
                crate::failures::internal(
                    crate::failures::Check::ExpectedANormalizedVariant,
                    "R023",
                    span,
                )
            })
    }
    /// Whether the unguarded arms of a lowered match cover every value, as the
    /// core's own coverage check decides it.
    fn unguarded_cover(
        &mut self,
        subject: &Ty,
        arms: &[ast::MatchArm],
        span: Span,
    ) -> Result<bool, Diagnostic> {
        let mut keys = BTreeSet::new();
        for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
            match &arm.pattern.kind {
                ast::PatternKind::Anything | ast::PatternKind::Fields(_) => return Ok(true),
                ast::PatternKind::Constructor(constructor) => {
                    keys.insert(constructor.name.clone());
                }
                ast::PatternKind::Literal(literal) => {
                    keys.insert(super::check::literal_pattern_key(literal)?);
                }
                _ => {}
            }
        }
        Ok(match subject {
            Ty::Bool => keys.contains("bool:true") && keys.contains("bool:false"),
            Ty::Unit => keys.contains("unit"),
            Ty::Named(..) if keys.iter().any(|key| !key.contains(':')) => {
                keys.len() == self.case_count(subject, span)?
            }
            _ => false,
        })
    }
    fn statements(
        &mut self,
        body: &[Statement],
        substitution: &Substitution,
        loops: &mut Vec<LoopContext>,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let mut result = Vec::new();
        for statement in body {
            match statement {
                Statement::Let(binding, value) => {
                    let expression = self.expression(value, substitution, loops)?;
                    let ty = self.concrete(&binding.ty, substitution, binding.span)?;
                    result.push(ast::Statement::Let {
                        name: bind_name(binding),
                        span: binding.span,
                        annotation: if ty == Ty::Never {
                            None
                        } else {
                            Some(self.syntax_type(&ty, binding.span)?)
                        },
                        value: expression,
                    });
                }
                Statement::Return(value) => result.push(ast::Statement::Return(self.expression(
                    value,
                    substitution,
                    loops,
                )?)),
                Statement::Yield(value, _) => result.push(ast::Statement::Yield(self.expression(
                    value,
                    substitution,
                    loops,
                )?)),
                Statement::Perform(value) => result.push(ast::Statement::Perform(
                    self.expression(value, substitution, loops)?,
                )),
                Statement::Exit {
                    kind,
                    target,
                    value,
                    span,
                } => {
                    let index = loops.iter().rposition(|l| l.id == *target).ok_or_else(|| {
                        crate::failures::internal(
                            crate::failures::Check::MissingNormalizedLoopDestination,
                            "R020",
                            *span,
                        )
                    })?;
                    let depth = loops.len() - 1 - index;
                    let context = loops[index].clone();
                    let (kind, value) = match kind {
                        ast::LoopExit::Skip => (
                            ast::LoopExit::Next,
                            context.next.ok_or_else(|| {
                                crate::failures::internal(
                                    crate::failures::Check::MissingForEachContinuation,
                                    "R020",
                                    *span,
                                )
                            })?,
                        ),
                        ast::LoopExit::Stop => (ast::LoopExit::Finish, unit(*span)),
                        kind => (
                            *kind,
                            self.expression(
                                value.as_ref().ok_or_else(|| {
                                    crate::failures::internal(
                                        crate::failures::Check::LoopTransferRequiresItsValue,
                                        "R020",
                                        *span,
                                    )
                                })?,
                                substitution,
                                loops,
                            )?,
                        ),
                    };
                    result.push(ast::Statement::CoreExit {
                        kind,
                        value,
                        depth,
                        span: *span,
                    });
                }
                Statement::ForEach {
                    item,
                    index,
                    input,
                    body,
                    target,
                    span,
                } => {
                    let input_type = self.concrete(&input.ty, substitution, *span)?;
                    let element_type = self.concrete(&item.ty, substitution, *span)?;
                    let input = self.expression(input, substitution, loops)?;
                    let state_name = self.temp();
                    let payload_name = self.temp();
                    let counter_type = Ty::Int;
                    let initial = self.pair_value(
                        &input_type,
                        &counter_type,
                        input,
                        integer(0, *span),
                        *span,
                    )?;
                    let tail = field(name(&payload_name, *span), "right", *span);
                    let current = field(name(&state_name, *span), "right", *span);
                    let next = self.pair_value(
                        &input_type,
                        &counter_type,
                        tail,
                        binary(ast::Binary::Add, current.clone(), integer(1, *span), *span),
                        *span,
                    )?;
                    loops.push(LoopContext {
                        id: *target,
                        next: Some(next.clone()),
                    });
                    let mut iteration = vec![let_stmt(
                        bind_name(item),
                        field(name(&payload_name, *span), "left", item.span),
                        item.span,
                    )];
                    if let Some((index, position)) = index {
                        let value = self.index_value(current, *position, *span)?;
                        iteration.push(let_stmt(bind_name(index), value, index.span));
                    }
                    iteration.extend(self.statements(body, substitution, loops)?);
                    if body_continues(body) {
                        iteration.push(ast::Statement::CoreExit {
                            kind: ast::LoopExit::Next,
                            value: next,
                            depth: 0,
                            span: *span,
                        });
                    }
                    loops.pop();
                    let (owner, empty) = self.case_name(&input_type, 0, *span)?;
                    let (_, cons) = self.case_name(&input_type, 1, *span)?;
                    let arms = vec![
                        case_arm(
                            &owner,
                            &empty,
                            None,
                            vec![ast::Statement::LoopExit {
                                kind: ast::LoopExit::Finish,
                                value: Some(unit(*span)),
                                span: *span,
                            }],
                            *span,
                        ),
                        case_arm(&owner, &cons, Some(payload_name), iteration, *span),
                    ];
                    let iteration = ast::Statement::Match(match_expr(
                        field(name(&state_name, *span), "left", *span),
                        arms,
                        *span,
                    ));
                    let repeat = ast::Expr::new(
                        ast::ExprKind::Repeat(Box::new(ast::RepeatExpr {
                            state: state_name,
                            state_span: *span,
                            initial: Box::new(initial),
                            statements: vec![iteration],
                        })),
                        *span,
                    );
                    let _ = element_type;
                    result.push(ast::Statement::Perform(repeat));
                }
            }
        }
        Ok(result)
    }
    fn opaque_integer(&self, ty: &Ty, value: ast::Expr, span: Span) -> ast::Expr {
        if matches!(ty,Ty::Named(name,_) if ["Instant","Duration"].contains(&name.as_str())) {
            return ast::Expr::new(
                ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                    operation: ast::Intrinsic::Collection(63),
                    arguments: vec![value],
                    result: ast::Type::Int,
                })),
                span,
            );
        }
        let first = field(value, "value", span);
        if matches!(ty,Ty::Named(name,_) if name=="Nat") {
            first
        } else {
            field(first, "value", span)
        }
    }
}
fn body_continues(body: &[Statement]) -> bool {
    let mut active = true;
    for statement in body {
        if !active {
            break;
        }
        active = match statement {
            Statement::Let(_, e) | Statement::Perform(e) => e.exits.contains(&Exit::Local),
            Statement::ForEach { input, .. } => input.exits.contains(&Exit::Local),
            _ => false,
        };
    }
    active
}
fn callee_label(signature: &Ty) -> String {
    let mut label = "_callee".to_owned();
    if let Ty::Function(params, ..) = signature {
        while params.iter().any(|(name, _)| name == &label) {
            label.insert(0, '_');
        }
    }
    label
}
fn capture_label(signature: &Ty, index: usize) -> String {
    let mut label = format!("_capture{index}");
    if let Ty::Function(params, ..) = signature {
        while params.iter().any(|(name, _)| name == &label) {
            label.insert(0, '_');
        }
    }
    label
}
