use super::*;
use crate::{NominalIdentity, RecordField, RecordId, VariantCase, VariantId};
use rava_source::{SourceLimit, SourceStore, Span, identity::InlineParameter};

fn span() -> Span {
    SourceStore::default()
        .add("lowering", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
fn scalar(name: &str) -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name.into()],
        },
        arguments: vec![],
        opaque: false,
    }
}
fn prototype(types: &[Type], result_type: Type) -> Function {
    let span = span();
    Function {
        name: "helper".into(),
        span,
        result_type,
        effects: 0,
        parameters: types
            .iter()
            .enumerate()
            .map(|(i, ty)| Parameter {
                label: format!("p{i}"),
                register: Register(i),
                ty: *ty,
                span,
            })
            .collect(),
        registers: types
            .iter()
            .map(|ty| RegisterInfo {
                ty: *ty,
                span,
                name: None,
            })
            .collect(),
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Trap,
        }],
    }
}
fn generated(kind: LoweringKind, types: Vec<Type>, targets: Vec<FunctionId>) -> FunctionOrigin {
    FunctionOrigin::Generated {
        recipe: GeneratedRecipe::ExistingLowering(LoweringRecipe {
            version: 1,
            kind,
            types,
            targets,
        }),
    }
}
struct Fixture {
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    origins: Vec<FunctionOrigin>,
}
impl Fixture {
    fn closure() -> Self {
        let span = span();
        let closure = Type::Variant(VariantId(0));
        let env = Type::Record(RecordId(0));
        let dispatch = prototype(&[closure, Type::Int], Type::Int);
        let constructor = prototype(&[Type::Int], closure);
        let target = prototype(&[Type::Int, Type::Int], Type::Int);
        Self {
            functions: vec![dispatch, constructor, target],
            records: vec![RecordType {
                name: "Environment".into(),
                span,
                fields: vec![RecordField {
                    name: "capture0".into(),
                    ty: Type::Int,
                    span,
                }],
            }],
            variants: vec![VariantType {
                name: "Closure".into(),
                span,
                cases: vec![
                    VariantCase {
                        name: "Invalid".into(),
                        payload: None,
                        span,
                    },
                    VariantCase {
                        name: "Closure0".into(),
                        payload: Some(env),
                        span,
                    },
                ],
            }],
            metadata: vec![TypeMetadata {
                ty: closure,
                role: TypeRole::Function,
                display_name: "arbitrary".into(),
                nominal: None,
                rule_public: None,
                semantics: None,
                form: Some(InlineType::Function {
                    parameters: vec![InlineParameter {
                        label: "value".into(),
                        ty: scalar("Int"),
                    }],
                    result: Box::new(scalar("Int")),
                    effects: vec![],
                }),
            }],
            origins: vec![
                generated(
                    LoweringKind::ClosureDispatch,
                    vec![closure, Type::Int, Type::Int],
                    vec![FunctionId(2)],
                ),
                generated(
                    LoweringKind::ClosureConstruct { case: 1 },
                    vec![Type::Int, closure],
                    vec![FunctionId(0)],
                ),
                generated(
                    LoweringKind::Prelude {
                        operation: "_divide".into(),
                    },
                    vec![Type::Int, Type::Int, Type::Int],
                    vec![],
                ),
            ],
        }
    }
    fn context(&self) -> Context<'_> {
        Context {
            functions: &self.functions,
            records: &self.records,
            variants: &self.variants,
            metadata: &self.metadata,
            rules: &[],
            origins: &self.origins,
        }
    }
    fn body(&self, id: usize) -> Result<Function, VerificationError> {
        let context = self.context();
        instantiate(
            &context,
            context.lowering(FunctionId(id))?,
            &self.functions[id],
        )
        .map(Option::unwrap)
    }
}
#[test]
fn closure_templates_bind_capture_order_case_and_direct_target() {
    let f = Fixture::closure();
    let constructor = f.body(1).unwrap();
    assert!(
        matches!(constructor.blocks[0].instructions[0].operation, Operation::ConstructRecord { record: RecordId(0), ref fields } if fields == &[Register(0)])
    );
    assert!(matches!(
        constructor.blocks[0].instructions[1].operation,
        Operation::ConstructVariant {
            variant: VariantId(0),
            case: 1,
            payload: Some(Register(1))
        }
    ));
    let dispatch = f.body(0).unwrap();
    assert!(
        matches!(dispatch.blocks[1].terminator, Terminator::TailCall { function: FunctionId(2), ref arguments } if arguments == &[Register(4), Register(1)])
    );
    assert!(matches!(dispatch.blocks[2].terminator, Terminator::Trap));
    assert!(super::super::templates::canonical::equivalent(&dispatch, &dispatch).is_ok());
}
#[test]
fn canonical_comparison_preserves_expected_traps_and_rejects_added_traps() {
    let f = Fixture::closure();
    let expected = f.body(0).unwrap();
    assert!(super::super::templates::canonical::equivalent(&expected, &expected).is_ok());
    let mut changed = expected.clone();
    changed.blocks[1].terminator = Terminator::Trap;
    assert!(super::super::templates::canonical::equivalent(&changed, &expected).is_err());

    let expected = f.body(1).unwrap();
    assert!(super::super::templates::canonical::equivalent(&expected, &expected).is_ok());
    let mut changed = expected.clone();
    changed.blocks[0].terminator = Terminator::Trap;
    assert!(super::super::templates::canonical::equivalent(&changed, &expected).is_err());
}
#[test]
fn closure_templates_reject_changed_capture_layout_and_callable_contract() {
    let mut f = Fixture::closure();
    f.records[0].fields[0].name = "private".into();
    assert!(f.body(1).is_err());
    assert!(f.body(0).is_err());
    let mut f = Fixture::closure();
    f.functions[2].parameters[0].ty = Type::String;
    assert!(f.body(1).is_err());
    assert!(f.body(0).is_err());
    let mut f = Fixture::closure();
    f.functions[2].effects = 1;
    assert!(f.body(1).is_err());
    assert!(f.body(0).is_err());
    let mut f = Fixture::closure();
    let Some(InlineType::Function { result, .. }) = &mut f.metadata[0].form else {
        panic!()
    };
    **result = scalar("String");
    assert!(f.body(0).is_err());
}
#[test]
fn canonical_comparison_rejects_changed_case_target_and_added_read() {
    let f = Fixture::closure();
    let expected = f.body(0).unwrap();
    let mut changed = expected.clone();
    if let Terminator::TailCall { function, .. } = &mut changed.blocks[1].terminator {
        *function = FunctionId(1);
    }
    assert!(super::super::templates::canonical::equivalent(&changed, &expected).is_err());
    let mut changed = f.body(1).unwrap();
    let expected = changed.clone();
    if let Operation::ConstructVariant { case, .. } =
        &mut changed.blocks[0].instructions[1].operation
    {
        *case = 0;
    }
    assert!(super::super::templates::canonical::equivalent(&changed, &expected).is_err());
    let mut changed = expected.clone();
    let added = changed.blocks[0].instructions[0].clone();
    changed.blocks[0].instructions.push(added);
    assert!(super::super::templates::canonical::equivalent(&changed, &expected).is_err());
}
#[test]
fn natural_literal_template_checks_before_protected_construction() {
    let mut f = Fixture::closure();
    let nat = Type::Record(RecordId(1));
    let span = span();
    f.records.push(RecordType {
        name: "Natural".into(),
        span,
        fields: vec![RecordField {
            name: "value".into(),
            ty: Type::Int,
            span,
        }],
    });
    let InlineType::Named { declaration, .. } = scalar("Nat") else {
        panic!()
    };
    f.metadata.push(TypeMetadata {
        ty: nat,
        role: TypeRole::Nat,
        display_name: "Int".into(),
        nominal: Some(NominalIdentity {
            declaration: declaration.clone(),
            arguments: vec![],
            public: true,
        }),
        form: Some(scalar("Nat")),
        rule_public: None,
        semantics: None,
    });
    f.functions.push(prototype(&[Type::Int], nat));
    f.origins.push(generated(
        LoweringKind::Prelude {
            operation: "_nat_literal".into(),
        },
        vec![Type::Int, nat],
        vec![],
    ));
    let body = f.body(3).unwrap();
    assert!(matches!(
        body.blocks[0].terminator,
        Terminator::Branch { .. }
    ));
    assert!(matches!(body.blocks[1].terminator, Terminator::Trap));
    assert!(matches!(
        body.blocks[2].instructions[0].operation,
        Operation::ConstructRecord {
            record: RecordId(1),
            ..
        }
    ));
    let mut changed = body.clone();
    changed.blocks[0].terminator = Terminator::Return(Register(0));
    assert!(super::super::templates::canonical::equivalent(&changed, &body).is_err());
}

#[test]
fn json_decimal_template_extracts_only_a_checked_finite_value() {
    let mut f = Fixture::closure();
    let span = span();
    let decimal = Type::Record(RecordId(1));
    let issue = Type::Variant(VariantId(1));
    let outcome = Type::Variant(VariantId(2));
    f.records.push(RecordType {
        name: "FiniteDecimal".into(),
        span,
        fields: vec![RecordField {
            name: "value".into(),
            ty: Type::Number,
            span,
        }],
    });
    f.variants.push(VariantType {
        name: "JsonIssue".into(),
        span,
        cases: vec![VariantCase {
            name: "NonTerminatingNumber".into(),
            payload: None,
            span,
        }],
    });
    f.variants.push(VariantType {
        name: "Outcome".into(),
        span,
        cases: vec![
            VariantCase {
                name: "perfect".into(),
                payload: Some(decimal),
                span,
            },
            VariantCase {
                name: "imperfect".into(),
                payload: Some(issue),
                span,
            },
        ],
    });
    for (ty, role, name) in [
        (decimal, TypeRole::FiniteDecimal, "FiniteDecimal"),
        (issue, TypeRole::JsonIssue, "JsonIssue"),
        (outcome, TypeRole::Outcome, "Outcome"),
    ] {
        let InlineType::Named { declaration, .. } = scalar(name) else {
            panic!()
        };
        f.metadata.push(TypeMetadata {
            ty,
            role,
            display_name: name.into(),
            nominal: Some(NominalIdentity {
                declaration,
                arguments: vec![],
                public: true,
            }),
            form: Some(scalar(name)),
            rule_public: None,
            semantics: None,
        });
    }
    f.functions.push(prototype(&[Type::Number], decimal));
    f.origins.push(generated(
        LoweringKind::Prelude {
            operation: "_json_decimal".into(),
        },
        vec![Type::Number, decimal],
        vec![],
    ));
    let body = f.body(3).unwrap();
    assert!(matches!(
        body.blocks[0].instructions[0].operation,
        Operation::Collection {
            operation: CollectionOp::FiniteDecimal,
            ..
        }
    ));
    assert!(matches!(
        body.blocks[1].instructions[0].operation,
        Operation::VariantPayload { case: 0, .. }
    ));
    assert!(matches!(body.blocks[2].terminator, Terminator::Trap));
    assert!(super::super::templates::canonical::equivalent(&body, &body).is_ok());
    let mut changed = body.clone();
    if let Terminator::Branch { yes, no, .. } = &mut changed.blocks[0].terminator {
        std::mem::swap(yes, no);
    }
    assert!(super::super::templates::canonical::equivalent(&changed, &body).is_err());
    f.functions[3].effects = 1;
    assert!(f.body(3).is_err());
    f.functions[3].effects = 0;
    f.variants[2].cases[1].payload = Some(Type::String);
    assert!(f.body(3).is_err());
}

#[test]
fn rule_template_binds_original_rule_fingerprint_case_and_captures() {
    let mut f = Fixture::closure();
    let span = span();
    let rule = SymbolKey {
        module: ModuleIdentity::Standalone {
            domain: Some("Rules".into()),
        },
        kind: SymbolKind::Rule,
        name: vec!["positive".into()],
    };
    let fingerprint = "a".repeat(64);
    let Some(InlineType::Function { result, .. }) = &mut f.metadata[0].form else {
        panic!()
    };
    **result = scalar("Bool");
    for id in [0, 2] {
        f.functions[id].result_type = Type::Bool;
    }
    let closure = Type::Variant(VariantId(0));
    f.origins[0] = generated(
        LoweringKind::ClosureDispatch,
        vec![closure, Type::Int, Type::Bool],
        vec![FunctionId(2)],
    );
    f.origins[2] = FunctionOrigin::Source(crate::source_ownership::SourceFunctionOrigin {
        declaration: rule.clone(),
        type_arguments: vec![],
        derivation: crate::source_ownership::SourceDerivation::Body,
        source: crate::source_ownership::SnapshotRef {
            file: span.file(),
            revision: span.revision(),
            content_digest: "b".repeat(64),
        },
        declaration_span: span,
    });
    let evidence = Type::Record(RecordId(1));
    let issue = Type::Record(RecordId(2));
    let text = Type::Record(RecordId(3));
    let outcome = Type::Variant(VariantId(1));
    for (name, fields) in [
        ("Evidence", vec![("value", Type::Int)]),
        (
            "Issue",
            vec![
                ("subject", Type::Int),
                ("rule_name", Type::String),
                ("rule_fingerprint", Type::String),
                ("explanation", text),
            ],
        ),
        ("Text", vec![]),
    ] {
        f.records.push(RecordType {
            name: name.into(),
            span,
            fields: fields
                .into_iter()
                .map(|(name, ty)| RecordField {
                    name: name.into(),
                    ty,
                    span,
                })
                .collect(),
        });
    }
    f.variants.push(VariantType {
        name: "Outcome".into(),
        span,
        cases: vec![
            VariantCase {
                name: "perfect".into(),
                payload: Some(evidence),
                span,
            },
            VariantCase {
                name: "imperfect".into(),
                payload: Some(issue),
                span,
            },
        ],
    });
    for (ty, role, form, nominal) in [
        (
            evidence,
            TypeRole::Validated,
            Some(InlineType::Validated {
                value: Box::new(scalar("Int")),
                rule: rule.clone(),
                fingerprint: fingerprint.clone(),
            }),
            None,
        ),
        (issue, TypeRole::RuleViolation, None, None),
        (outcome, TypeRole::Outcome, None, None),
        (
            text,
            TypeRole::Text,
            Some(scalar("Text")),
            if let InlineType::Named { declaration, .. } = scalar("Text") {
                Some(NominalIdentity {
                    declaration,
                    arguments: vec![],
                    public: true,
                })
            } else {
                unreachable!()
            },
        ),
    ] {
        f.metadata.push(TypeMetadata {
            ty,
            role,
            display_name: "display".into(),
            nominal,
            form,
            rule_public: None,
            semantics: None,
        });
    }
    let check = prototype(&[Type::Int, closure], outcome);
    f.functions.push(check);
    let recipe = LoweringRecipe {
        version: 1,
        kind: LoweringKind::RuleCheck {
            rule: rule.clone(),
            fingerprint: fingerprint.clone(),
            label: "Rules.positive".into(),
            case: 1,
            must: true,
        },
        types: vec![Type::Int, closure, outcome],
        targets: vec![FunctionId(2), FunctionId(0)],
    };
    let rules = [RuleMetadata {
        key: rule.clone(),
        fingerprint: fingerprint.clone(),
        public: true,
        subject: Type::Int.native_kind(),
    }];
    let mut context = f.context();
    context.rules = &rules;
    let expected = instantiate(&context, &recipe, &f.functions[3])
        .unwrap()
        .unwrap();
    let call = &expected.blocks[1].instructions[2].operation;
    assert!(
        matches!(call, Operation::Call { function: FunctionId(2), arguments } if arguments == &[Register(4), Register(0)])
    );
    assert!(matches!(expected.blocks[2].terminator, Terminator::Trap));
    let mut wrong = recipe.clone();
    if let LoweringKind::RuleCheck { fingerprint, .. } = &mut wrong.kind {
        *fingerprint = "c".repeat(64);
    }
    assert!(instantiate(&context, &wrong, &f.functions[3]).is_err());
    let mut wrong = recipe.clone();
    if let LoweringKind::RuleCheck { rule, .. } = &mut wrong.kind {
        rule.name = vec!["other".into()];
    }
    assert!(instantiate(&context, &wrong, &f.functions[3]).is_err());
    let mut wrong = recipe;
    wrong.targets.swap(0, 1);
    assert!(instantiate(&context, &wrong, &f.functions[3]).is_err());
    let mut altered = expected.clone();
    if let Terminator::Branch { yes, no, .. } = &mut altered.blocks[1].terminator {
        std::mem::swap(yes, no);
    }
    assert!(super::super::templates::canonical::equivalent(&altered, &expected).is_err());
}
