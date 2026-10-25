use super::*;
use crate::source_ownership::{SourceDeclaration, SourceDerivation, SourceOwnership};
use crate::{
    Block, Comparison, Instruction, NominalIdentity, Operation, Parameter, RecordField, RecordId,
    Register, RegisterInfo, Terminator, TypeRole, VariantCase, VariantId,
};
use rava_source::{
    SourceLimit, SourceStore,
    identity::{InlineType, ModuleIdentity, SymbolKind},
};
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct Fixture {
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    sources: Vec<Arc<SourceSnapshot>>,
    owners: Vec<SourceOwnership>,
    input: ConceptInput,
}
fn module(name: &str) -> ModuleIdentity {
    ModuleIdentity::Project {
        domain: name.into(),
    }
}
fn key(owner: &str, kind: SymbolKind, names: &[&str]) -> SymbolKey {
    SymbolKey {
        module: module(owner),
        kind,
        name: names.iter().map(|n| (*n).into()).collect(),
    }
}
fn scalar_plans() -> Vec<ComparisonPlan> {
    [
        Type::Int,
        Type::Bool,
        Type::Unit,
        Type::Number,
        Type::String,
    ]
    .into_iter()
    .flat_map(|ty| {
        [ComparisonCapability::Equality, ComparisonCapability::Order].map(move |capability| {
            ComparisonPlan {
                ty,
                capability,
                kind: if capability == ComparisonCapability::Equality
                    || matches!(ty, Type::Int | Type::Number | Type::String)
                {
                    PlanKind::Legacy
                } else {
                    PlanKind::None
                },
            }
        })
    })
    .collect()
}
fn metadata(ty: Type, declaration: SymbolKey, members: usize) -> TypeMetadata {
    TypeMetadata {
        ty,
        role: TypeRole::Nominal,
        display_name: declaration.name[0].clone(),
        nominal: Some(NominalIdentity {
            declaration: declaration.clone(),
            arguments: vec![],
            public: true,
        }),
        form: Some(InlineType::Named {
            declaration,
            arguments: vec![],
            opaque: false,
        }),
        rule_public: None,
        semantics: Some(TypeSemantics {
            access: RepresentationAccess::Ordinary {
                fields: vec![MemberAccess::Public; members],
            },
            construction: Construction::Public,
            comparison: ComparisonSemantics::Structural,
            safety: safety::SAFE,
        }),
    }
}
impl Fixture {
    fn new(consumer: bool) -> Self {
        let mut store = SourceStore::default();
        let sources: Vec<_> = ["Owner", "Consumer"]
            .into_iter()
            .map(|name| {
                store
                    .add(name, " ".repeat(512).as_bytes(), SourceLimit::default())
                    .unwrap()
            })
            .collect();
        let mut owners: Vec<_> = sources
            .iter()
            .zip(["Owner", "Consumer"])
            .map(|(source, name)| SourceOwnership {
                snapshot: source.clone(),
                content_digest: format!("{:x}", Sha256::digest(source.text().as_bytes())),
                module: module(name),
                declarations: vec![],
            })
            .collect();
        for (kind, names, range) in [
            (SymbolKind::Record, vec!["Token"], 0..50),
            (SymbolKind::Field, vec!["Token", "value"], 10..20),
            (SymbolKind::Field, vec!["Token", "label"], 21..30),
            (SymbolKind::Function, vec!["key"], 100..140),
            (SymbolKind::Function, vec!["equal"], 200..240),
        ] {
            owners[0].declarations.push(SourceDeclaration {
                key: key("Owner", kind, &names),
                kind,
                declaration_span: sources[0].span(range).unwrap(),
            });
        }
        owners[1].declarations.push(SourceDeclaration {
            key: key("Consumer", SymbolKind::Function, &["read"]),
            kind: SymbolKind::Function,
            declaration_span: sources[1].span(100..140).unwrap(),
        });
        let ownership = Arc::new(SourceOwnershipTable::new(owners.clone()).unwrap());
        let owner = if consumer { "Consumer" } else { "Owner" };
        let name = if consumer { "read" } else { "key" };
        let declaration = ownership
            .declaration(&key(owner, SymbolKind::Function, &[name]))
            .unwrap();
        let at = declaration.declaration_span();
        let ty = Type::Record(RecordId(0));
        let function = Function {
            name: name.into(),
            span: at,
            parameters: vec![Parameter {
                label: "value".into(),
                register: Register(0),
                ty,
                span: at,
            }],
            result_type: Type::Int,
            effects: 0,
            registers: vec![
                RegisterInfo {
                    ty,
                    span: at,
                    name: None,
                },
                RegisterInfo {
                    ty: Type::Int,
                    span: at,
                    name: None,
                },
            ],
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: Register(1),
                    operation: Operation::ProjectField {
                        value: Register(0),
                        record: RecordId(0),
                        field: 0,
                    },
                    span: at,
                }],
                terminator: Terminator::Return(Register(1)),
            }],
        };
        let origin = SourceFunctionOrigin {
            declaration: declaration.key().clone(),
            type_arguments: vec![],
            derivation: SourceDerivation::Body,
            source: declaration.snapshot_ref(),
            declaration_span: at,
        };
        let mut comparison_plans = scalar_plans();
        comparison_plans.extend([
            ComparisonPlan {
                ty,
                capability: ComparisonCapability::Equality,
                kind: PlanKind::Structural {
                    children: vec![PlanId(0), PlanId(8)],
                    rule: ContainerRule::Record,
                },
            },
            ComparisonPlan {
                ty,
                capability: ComparisonCapability::Order,
                kind: PlanKind::None,
            },
        ]);
        let source = &sources[0];
        Self {
            functions: vec![function],
            records: vec![RecordType {
                name: "Token".into(),
                span: source.span(0..50).unwrap(),
                fields: vec![
                    RecordField {
                        name: "value".into(),
                        ty: Type::Int,
                        span: source.span(10..20).unwrap(),
                    },
                    RecordField {
                        name: "label".into(),
                        ty: Type::String,
                        span: source.span(21..30).unwrap(),
                    },
                ],
            }],
            variants: vec![],
            metadata: vec![metadata(
                ty,
                key("Owner", SymbolKind::Record, &["Token"]),
                2,
            )],
            sources: sources.clone(),
            owners,
            input: ConceptInput {
                ownership,
                source_concepts: vec![SourceConcept {
                    declaration: key("Owner", SymbolKind::Record, &["Token"]),
                    public: true,
                    type_parameters: 0,
                    members: vec![
                        SourceMember {
                            name: "value".into(),
                            access: MemberAccess::Public,
                        },
                        SourceMember {
                            name: "label".into(),
                            access: MemberAccess::Public,
                        },
                    ],
                    representation: SourceRepresentation::Ordinary,
                    comparison: SourceComparison::Structural,
                }],
                function_origins: vec![FunctionOrigin::Source(origin)],
                comparison_plans,
            },
        }
    }
    fn run(self) -> Result<VerifiedProgram, VerificationError> {
        verify_with_concepts(
            self.functions,
            self.records,
            self.variants,
            self.metadata,
            &self.sources,
            self.input,
        )
    }
    fn expect(self, check: V) {
        let error = self.run().unwrap_err();
        assert_eq!(error.1.check, check, "{error:?}");
    }
    fn semantic(&mut self) -> &mut TypeSemantics {
        self.metadata[0].semantics.as_mut().unwrap()
    }
    fn private_field(&mut self) {
        self.input.source_concepts[0].members[0].access = MemberAccess::Owner;
        self.semantic().access = RepresentationAccess::Ordinary {
            fields: vec![MemberAccess::Owner, MemberAccess::Public],
        };
        self.semantic().construction = Construction::Owner;
    }
    fn closed(&mut self, selected: bool) {
        self.input.source_concepts[0].representation = SourceRepresentation::Closed;
        self.semantic().access = RepresentationAccess::Closed;
        self.semantic().construction = Construction::Owner;
        if selected {
            self.input.source_concepts[0].comparison = SourceComparison::OrderedKey {
                function: key("Owner", SymbolKind::Function, &["key"]),
                result: int_form(),
                substitution: vec![],
                requirements: vec![],
            };
            self.semantic().comparison = ComparisonSemantics::OrderedKey {
                function: Some(FunctionId(0)),
                result: Type::Int,
            };
            for (id, child) in [(10, 0), (11, 1)] {
                self.input.comparison_plans[id].kind = PlanKind::SelectedKey {
                    function: FunctionId(0),
                    result: Type::Int,
                    result_plan: PlanId(child),
                };
            }
        } else {
            self.input.source_concepts[0].comparison = SourceComparison::None;
            self.semantic().comparison = ComparisonSemantics::None;
            self.input.comparison_plans[10].kind = PlanKind::None;
        }
    }
    fn compare_function(&mut self) {
        let d = self
            .input
            .ownership
            .declaration(&key("Owner", SymbolKind::Function, &["equal"]))
            .unwrap();
        let at = d.declaration_span();
        let ty = Type::Record(RecordId(0));
        self.input
            .function_origins
            .push(FunctionOrigin::Source(SourceFunctionOrigin {
                declaration: d.key().clone(),
                type_arguments: vec![],
                derivation: SourceDerivation::Body,
                source: d.snapshot_ref(),
                declaration_span: at,
            }));
        self.functions.push(Function {
            name: "equal".into(),
            span: at,
            parameters: vec![Parameter {
                label: "value".into(),
                register: Register(0),
                ty,
                span: at,
            }],
            result_type: Type::Bool,
            effects: 0,
            registers: vec![
                RegisterInfo {
                    ty,
                    span: at,
                    name: None,
                },
                RegisterInfo {
                    ty: Type::Bool,
                    span: at,
                    name: None,
                },
            ],
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: Register(1),
                    operation: Operation::Compare(Comparison::Equal, Register(0), Register(0)),
                    span: at,
                }],
                terminator: Terminator::Return(Register(1)),
            }],
        });
    }
}
#[test]
fn ordinary_private_and_closed_record_projection_matrix() {
    for consumer in [false, true] {
        for mode in 0..3 {
            let mut f = Fixture::new(consumer);
            if mode == 1 {
                f.private_field();
            }
            if mode == 2 {
                f.closed(false);
            }
            if consumer && mode != 0 {
                f.expect(V::ConceptRepresentationAccessDenied);
            } else {
                assert!(f.run().is_ok());
            }
        }
    }
}
#[test]
fn construction_and_nominal_visibility_follow_original_owner() {
    for consumer in [false, true] {
        for private in [false, true] {
            let mut f = Fixture::new(consumer);
            if private {
                f.private_field();
            }
            let at = f.functions[0].span;
            let fun = &mut f.functions[0];
            fun.result_type = Type::Record(RecordId(0));
            fun.registers.extend([
                RegisterInfo {
                    ty: Type::String,
                    span: at,
                    name: None,
                },
                RegisterInfo {
                    ty: Type::Record(RecordId(0)),
                    span: at,
                    name: None,
                },
            ]);
            fun.blocks[0].instructions = vec![
                Instruction {
                    destination: Register(1),
                    operation: Operation::Integer {
                        radix: 10,
                        digits: "1".into(),
                    },
                    span: at,
                },
                Instruction {
                    destination: Register(2),
                    operation: Operation::String("a".into()),
                    span: at,
                },
                Instruction {
                    destination: Register(3),
                    operation: Operation::ConstructRecord {
                        record: RecordId(0),
                        fields: vec![Register(1), Register(2)],
                    },
                    span: at,
                },
            ];
            fun.blocks[0].terminator = Terminator::Return(Register(3));
            if consumer && private {
                f.expect(V::ConceptRepresentationAccessDenied);
            } else {
                assert!(f.run().is_ok());
            }
        }
    }
    let mut f = Fixture::new(true);
    f.input.source_concepts[0].public = false;
    f.metadata[0].nominal.as_mut().unwrap().public = false;
    f.semantic().construction = Construction::Owner;
    f.expect(V::ConceptRepresentationAccessDenied);
}
#[test]
fn original_concepts_bind_access_visibility_selection_and_layout_order() {
    for change in 0..5 {
        let mut f = Fixture::new(false);
        match change {
            0 => {
                f.closed(false);
                f.semantic().access = RepresentationAccess::Ordinary {
                    fields: vec![MemberAccess::Public; 2],
                };
            }
            1 => f.metadata[0].nominal.as_mut().unwrap().public = false,
            2 => f.input.source_concepts[0].members.reverse(),
            3 => f.input.source_concepts[0]
                .members
                .pop()
                .map(|_| ())
                .unwrap(),
            _ => {
                f.closed(true);
                f.input.source_concepts[0].comparison = SourceComparison::EqualityKey {
                    function: key("Owner", SymbolKind::Function, &["key"]),
                    result: int_form(),
                    substitution: vec![],
                    requirements: vec![],
                };
            }
        };
        f.expect(V::ConceptSourceTypeMismatch);
    }
}
#[test]
fn complete_rows_and_legacy_profile_are_distinct_boundaries() {
    let f = Fixture::new(false);
    assert_eq!(
        crate::verify_with_sources(
            f.functions.clone(),
            f.records.clone(),
            f.variants.clone(),
            f.metadata.clone(),
            &f.sources
        )
        .unwrap_err()
        .1
        .check,
        V::ConceptProfileRequired
    );
    let mut m = f.clone();
    m.metadata[0].semantics = None;
    m.expect(V::ConceptSemanticRowsIncomplete);
    let mut m = f.clone();
    m.metadata.clear();
    m.expect(V::ConceptSemanticRowsIncomplete);
    let mut m = f.clone();
    m.metadata.push(m.metadata[0].clone());
    m.expect(V::DuplicateTypeMetadata);
    let mut m = f.clone();
    m.input.function_origins.clear();
    m.expect(V::ConceptFunctionOriginsIncomplete);
    let mut m = f;
    m.input.source_concepts.clear();
    m.expect(V::ConceptSourceTypeMissing);
}
#[test]
fn selected_key_signature_owner_and_result_are_checked() {
    let mut f = Fixture::new(false);
    f.closed(true);
    let p = f.clone().run().unwrap();
    let c = p.concepts().unwrap();
    assert_eq!(c.needs_source_comparison(PlanId(10)), Some(true));
    assert_eq!(c.needs_source_comparison(PlanId(11)), Some(true));
    let mut m = f.clone();
    m.functions[0].effects = 1;
    m.expect(V::ConceptSelectedKeyMismatch);
    let mut m = f.clone();
    m.semantic().comparison = ComparisonSemantics::OrderedKey {
        function: Some(FunctionId(0)),
        result: Type::String,
    };
    m.expect(V::ConceptSelectedKeyMismatch);
    let mut m = f;
    m.input.source_concepts[0].comparison = SourceComparison::OrderedKey {
        function: key("Consumer", SymbolKind::Function, &["read"]),
        result: int_form(),
        substitution: vec![],
        requirements: vec![],
    };
    m.expect(V::ConceptSelectedKeyMismatch);
}
#[test]
fn raw_comparison_cannot_bypass_a_selected_key_or_missing_capability() {
    let mut f = Fixture::new(false);
    f.compare_function();
    assert!(f.run().is_ok());
    let mut f = Fixture::new(false);
    f.closed(true);
    f.compare_function();
    f.expect(V::ConceptRawComparisonBypass);
    let mut f = Fixture::new(false);
    f.closed(false);
    f.compare_function();
    f.expect(V::ConceptComparisonUnsupported);
}
#[test]
fn plan_rows_child_order_result_edges_and_cycles_are_verified() {
    for change in 0..4 {
        let mut f = Fixture::new(false);
        match change {
            0 => {
                f.input.comparison_plans.pop();
            }
            1 => f.input.comparison_plans[11] = f.input.comparison_plans[10].clone(),
            2 => {
                f.input.comparison_plans[10].kind = PlanKind::Structural {
                    children: vec![PlanId(8), PlanId(0)],
                    rule: ContainerRule::Record,
                }
            }
            _ => {
                f.closed(true);
                f.input.comparison_plans[10].kind = PlanKind::SelectedKey {
                    function: FunctionId(0),
                    result: Type::Int,
                    result_plan: PlanId(1),
                };
            }
        };
        f.expect(match change {
            0 => V::ConceptPlansIncomplete,
            1 => V::ConceptPlanDuplicate,
            _ => V::ConceptPlanInvalid,
        });
    }
    let mut f = Fixture::new(false);
    f.closed(true);
    let ty = Type::Record(RecordId(0));
    if let SourceComparison::OrderedKey { result, .. } = &mut f.input.source_concepts[0].comparison
    {
        *result = f.metadata[0].form.clone().unwrap();
    }
    f.functions[0].result_type = ty;
    f.functions[0].blocks[0].instructions.clear();
    f.functions[0].registers.truncate(1);
    f.functions[0].blocks[0].terminator = Terminator::Return(Register(0));
    f.semantic().comparison = ComparisonSemantics::OrderedKey {
        function: Some(FunctionId(0)),
        result: ty,
    };
    f.input.comparison_plans[10].kind = PlanKind::SelectedKey {
        function: FunctionId(0),
        result: ty,
        result_plan: PlanId(10),
    };
    f.input.comparison_plans[11].kind = PlanKind::SelectedKey {
        function: FunctionId(0),
        result: ty,
        result_plan: PlanId(11),
    };
    f.expect(V::ConceptSelectedCycle);
}
#[test]
fn safety_and_collected_original_locations_are_checked() {
    let mut f = Fixture::new(false);
    f.semantic().safety.copyable = false;
    f.expect(V::ConceptSafetyMismatch);
    let mut f = Fixture::new(false);
    f.records[0].span = f.sources[0].span(0..49).unwrap();
    f.expect(V::ConceptSourceTypeMismatch);
    let mut f = Fixture::new(false);
    f.records[0].fields[0].span = f.sources[0].span(30..31).unwrap();
    f.expect(V::ConceptSourceTypeMismatch);
    let mut f = Fixture::new(false);
    f.functions[0].span = f.sources[0].span(101..140).unwrap();
    f.expect(V::SourceFunctionDerivationMismatch);
}
#[test]
fn generated_recipes_require_their_canonical_verifier() {
    let mut f = Fixture::new(false);
    f.input.function_origins[0] = FunctionOrigin::Generated {
        recipe: GeneratedRecipe::ExistingLowering(LoweringRecipe {
            version: 1,
            kind: LoweringKind::ClosureDispatch,
            types: vec![],
            targets: vec![],
        }),
    };
    f.expect(V::ConceptGeneratedRecipeUnavailable);
}
#[test]
fn duplicate_source_derivations_and_inexact_source_snapshots_reject() {
    let mut f = Fixture::new(false);
    f.compare_function();
    f.input.function_origins[1] = f.input.function_origins[0].clone();
    f.functions[1].span = f.functions[0].span;
    f.expect(V::ConceptDuplicateFunctionOrigin);
    let mut f = Fixture::new(false);
    let mut alternate = SourceStore::default();
    f.sources[1] = alternate
        .add("Owner", "x".repeat(512).as_bytes(), SourceLimit::default())
        .unwrap();
    f.expect(V::ConceptSourceMapMismatch);
}
#[test]
fn callable_rule_constant_and_lambda_origins_preserve_the_original_span() {
    for kind in [
        SymbolKind::Function,
        SymbolKind::Rule,
        SymbolKind::Constant,
        SymbolKind::Record,
    ] {
        for derivation in [
            SourceDerivation::Body,
            SourceDerivation::Lambda { ordinal: 0 },
            SourceDerivation::SourceLowering { ordinal: 0 },
        ] {
            let f = Fixture::new(false);
            let mut owners = f.owners;
            owners[0].declarations[3].kind = kind;
            owners[0].declarations[3].key.kind = kind;
            if kind == SymbolKind::Record {
                owners[0].declarations[3].key.name = vec!["Other".into()];
            }
            let lookup = owners[0].declarations[3].key.clone();
            let table = SourceOwnershipTable::new(owners).unwrap();
            let d = table.declaration(&lookup).unwrap();
            let origin = SourceFunctionOrigin {
                declaration: d.key().clone(),
                type_arguments: vec![],
                derivation,
                source: d.snapshot_ref(),
                declaration_span: d.declaration_span(),
            };
            let accepted = kind != SymbolKind::Record
                && !(kind == SymbolKind::Constant && derivation == SourceDerivation::Body);
            assert_eq!(
                table
                    .verify_function_origin(&origin, d.declaration_span(), &[], &[])
                    .is_ok(),
                accepted,
                "{kind:?} {derivation:?}"
            );
        }
    }
}

fn variant_fixture(consumer: bool) -> Fixture {
    let mut f = Fixture::new(consumer);
    let ty = Type::Variant(VariantId(0));
    let declaration = key("Owner", SymbolKind::Variant, &["Token"]);
    f.owners[0].declarations[0].kind = SymbolKind::Variant;
    f.owners[0].declarations[0].key = declaration.clone();
    for (i, name) in [(1, "First"), (2, "Second")] {
        f.owners[0].declarations[i].kind = SymbolKind::Case;
        f.owners[0].declarations[i].key = key("Owner", SymbolKind::Case, &["Token", name]);
    }
    f.input.ownership = Arc::new(SourceOwnershipTable::new(f.owners.clone()).unwrap());
    f.records.clear();
    f.variants.push(VariantType {
        name: "Token".into(),
        span: f.sources[0].span(0..50).unwrap(),
        cases: vec![
            VariantCase {
                name: "First".into(),
                payload: None,
                span: f.sources[0].span(10..20).unwrap(),
            },
            VariantCase {
                name: "Second".into(),
                payload: None,
                span: f.sources[0].span(21..30).unwrap(),
            },
        ],
    });
    f.metadata[0] = metadata(ty, declaration.clone(), 0);
    f.input.source_concepts[0].declaration = declaration;
    f.input.source_concepts[0].members = ["First", "Second"]
        .into_iter()
        .map(|name| SourceMember {
            name: name.into(),
            access: MemberAccess::Public,
        })
        .collect();
    let fun = &mut f.functions[0];
    fun.result_type = Type::Bool;
    fun.parameters[0].ty = ty;
    fun.registers[0].ty = ty;
    fun.registers[1].ty = Type::Bool;
    fun.blocks[0].instructions[0].operation = Operation::IsCase {
        value: Register(0),
        variant: VariantId(0),
        case: 0,
    };
    f.input.comparison_plans[10] = ComparisonPlan {
        ty,
        capability: ComparisonCapability::Equality,
        kind: PlanKind::Structural {
            children: vec![],
            rule: ContainerRule::Variant,
        },
    };
    f.input.comparison_plans[11] = ComparisonPlan {
        ty,
        capability: ComparisonCapability::Order,
        kind: PlanKind::Legacy,
    };
    f
}
#[test]
fn ordinary_and_closed_variant_access_and_construction_matrix() {
    for consumer in [false, true] {
        for closed in [false, true] {
            for construct in [false, true] {
                let mut f = variant_fixture(consumer);
                if closed {
                    f.closed(false);
                    f.input.comparison_plans[11].kind = PlanKind::None;
                }
                if construct {
                    let fun = &mut f.functions[0];
                    fun.result_type = Type::Variant(VariantId(0));
                    fun.registers[1].ty = fun.result_type;
                    fun.blocks[0].instructions[0].operation = Operation::ConstructVariant {
                        variant: VariantId(0),
                        case: 0,
                        payload: None,
                    };
                }
                if consumer && closed {
                    f.expect(V::ConceptRepresentationAccessDenied);
                } else {
                    assert!(f.run().is_ok());
                }
            }
        }
    }
}
#[test]
fn structural_recursion_is_admitted_and_selected_cycles_are_rejected_iteratively() {
    let mut graph = vec![vec![]; 4096];
    for (i, edges) in graph.iter_mut().enumerate() {
        edges.push((i + 1) % 4096);
    }
    assert!(plans::acyclic_selected(&graph, &vec![false; graph.len()]).is_ok());
    let mut selected = vec![false; graph.len()];
    selected[2048] = true;
    assert_eq!(
        plans::acyclic_selected(&graph, &selected)
            .unwrap_err()
            .1
            .check,
        V::ConceptSelectedCycle
    );
}
#[test]
fn safety_conjoins_hidden_storage_and_preserves_actual_capture_transfer() {
    let mut p = Fixture::new(false).run().unwrap();
    let at = p.records[0].span;
    let record = |name: &str, fields: Vec<Type>| RecordType {
        name: name.into(),
        span: at,
        fields: fields
            .into_iter()
            .enumerate()
            .map(|(i, ty)| RecordField {
                name: format!("capture{i}"),
                ty,
                span: at,
            })
            .collect(),
    };
    p.records[0].fields[0].ty = Type::Variant(VariantId(0));
    p.records
        .push(record("Environment", vec![Type::Record(RecordId(2))]));
    p.records.push(RecordType {
        name: "CellValue".into(),
        span: at,
        fields: ["_task", "_grant", "_value"]
            .into_iter()
            .map(|name| RecordField {
                name: name.into(),
                ty: Type::Int,
                span: at,
            })
            .collect(),
    });
    p.variants.push(VariantType {
        name: "Function".into(),
        span: at,
        cases: vec![VariantCase {
            name: "Closure".into(),
            payload: Some(Type::Record(RecordId(1))),
            span: at,
        }],
    });
    let mut function = metadata(
        Type::Variant(VariantId(0)),
        key("Owner", SymbolKind::Variant, &["Function"]),
        0,
    );
    function.role = TypeRole::Function;
    function.nominal = None;
    function.form = Some(InlineType::Function {
        parameters: vec![],
        result: Box::new(int_form()),
        effects: vec![],
    });
    let mut cell = metadata(
        Type::Record(RecordId(2)),
        SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec!["Cell".into()],
        },
        0,
    );
    cell.role = TypeRole::RuntimeOpaque;
    cell.nominal.as_mut().unwrap().arguments = vec![Type::Int.native_kind()];
    cell.form = Some(core_form("Cell", vec![int_form()], true));
    cell.display_name = "Bytes".into();
    let mut environment = metadata(
        Type::Record(RecordId(1)),
        key("Owner", SymbolKind::Record, &["Environment"]),
        1,
    );
    environment.nominal = None;
    environment.form = None;
    p.metadata.extend([environment, cell, function]);
    let facts = safety::derive(&p).unwrap();
    assert!(!facts[&Type::Record(RecordId(0))].comparison_safe);
    assert_eq!(
        facts[&Type::Record(RecordId(0))].transferable,
        TransferSafety::InspectValue
    );
    assert_eq!(
        facts[&Type::Record(RecordId(1))].transferable,
        TransferSafety::Forbidden
    );
    assert!(!facts[&Type::Record(RecordId(2))].comparison_safe);
    p.records[0].fields[0].ty = Type::Record(RecordId(0));
    assert_eq!(
        safety::derive(&p).unwrap()[&Type::Record(RecordId(0))],
        safety::SAFE
    );
    p.metadata[2].nominal.as_mut().unwrap().declaration.name = vec!["Stream".into()];
    p.records[0].fields[0].ty = Type::Record(RecordId(2));
    assert!(safety::derive(&p).is_err());
}
#[test]
fn display_names_cannot_grant_catalog_semantics_and_budgets_precede_indexes() {
    let mut f = Fixture::new(false);
    f.metadata[0].display_name = "Bytes".into();
    f.semantic().comparison = ComparisonSemantics::ExistingBuiltin {
        contract: key("Owner", SymbolKind::Record, &["Token"]),
    };
    f.expect(V::ConceptSourceTypeMismatch);
    let mut f = Fixture::new(false);
    f.input.source_concepts[0].members[0].name = "a".repeat(MAX_CONCEPT_METADATA_BYTES);
    f.expect(V::ConceptBudgetExceeded);
}

#[test]
fn selected_generic_substitution_keeps_original_parameter_order() {
    let mut f = Fixture::new(false);
    f.closed(true);
    let scalar = |name: &str| InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name.into()],
        },
        arguments: vec![],
        opaque: false,
    };
    f.metadata[0].nominal.as_mut().unwrap().arguments = vec![0, 4];
    let Some(InlineType::Named { arguments, .. }) = f.metadata[0].form.as_mut() else {
        unreachable!()
    };
    *arguments = vec![scalar("Int"), scalar("String")];
    f.input.source_concepts[0].type_parameters = 2;
    let SourceComparison::OrderedKey { substitution, .. } =
        &mut f.input.source_concepts[0].comparison
    else {
        unreachable!()
    };
    *substitution = vec![1, 0];
    let FunctionOrigin::Source(origin) = &mut f.input.function_origins[0] else {
        unreachable!()
    };
    origin.type_arguments = vec![Type::String, Type::Int];
    assert!(f.clone().run().is_ok());
    let mut wrong = f.clone();
    let FunctionOrigin::Source(origin) = &mut wrong.input.function_origins[0] else {
        unreachable!()
    };
    origin.type_arguments.reverse();
    wrong.expect(V::ConceptSelectedKeyMismatch);
    let SourceComparison::OrderedKey { substitution, .. } =
        &mut f.input.source_concepts[0].comparison
    else {
        unreachable!()
    };
    *substitution = vec![0, 0];
    f.expect(V::ConceptSelectedKeyMismatch);
}

fn add_box(f: &mut Fixture, child: Type) {
    let declaration = key("Owner", SymbolKind::Record, &["Box"]);
    f.owners[0].declarations.extend([
        SourceDeclaration {
            key: declaration.clone(),
            kind: SymbolKind::Record,
            declaration_span: f.sources[0].span(250..300).unwrap(),
        },
        SourceDeclaration {
            key: key("Owner", SymbolKind::Field, &["Box", "item"]),
            kind: SymbolKind::Field,
            declaration_span: f.sources[0].span(260..270).unwrap(),
        },
    ]);
    f.input.ownership = Arc::new(SourceOwnershipTable::new(f.owners.clone()).unwrap());
    let ty = Type::Record(RecordId(1));
    f.records.push(RecordType {
        name: "Box".into(),
        span: f.sources[0].span(250..300).unwrap(),
        fields: vec![RecordField {
            name: "item".into(),
            ty: child,
            span: f.sources[0].span(260..270).unwrap(),
        }],
    });
    f.metadata.push(metadata(ty, declaration.clone(), 1));
    f.input.source_concepts.push(SourceConcept {
        declaration,
        public: true,
        type_parameters: 0,
        members: vec![SourceMember {
            name: "item".into(),
            access: MemberAccess::Public,
        }],
        representation: SourceRepresentation::Ordinary,
        comparison: SourceComparison::Structural,
    });
    f.input.comparison_plans.extend([
        ComparisonPlan {
            ty,
            capability: ComparisonCapability::Equality,
            kind: PlanKind::Structural {
                children: vec![if child == ty { PlanId(12) } else { PlanId(10) }],
                rule: ContainerRule::Record,
            },
        },
        ComparisonPlan {
            ty,
            capability: ComparisonCapability::Order,
            kind: PlanKind::None,
        },
    ]);
}
#[test]
fn transitive_plans_preserve_selected_dispatch_and_missing_capabilities() {
    let mut f = Fixture::new(false);
    f.closed(true);
    add_box(&mut f, Type::Record(RecordId(0)));
    let program = f.clone().run().unwrap();
    assert_eq!(
        program
            .concepts()
            .unwrap()
            .needs_source_comparison(PlanId(12)),
        Some(true)
    );
    f.compare_function();
    f.functions[1].parameters[0].ty = Type::Record(RecordId(1));
    f.functions[1].registers[0].ty = Type::Record(RecordId(1));
    f.expect(V::ConceptRawComparisonBypass);
    let mut f = Fixture::new(false);
    f.closed(false);
    add_box(&mut f, Type::Record(RecordId(0)));
    f.clone().expect(V::ConceptPlanInvalid);
    f.input.comparison_plans[12].kind = PlanKind::None;
    assert!(f.run().is_ok());
}
#[test]
fn a_fully_admitted_structural_recursive_type_reaches_a_bounded_fixed_point() {
    let mut f = Fixture::new(false);
    add_box(&mut f, Type::Record(RecordId(1)));
    let program = f.run().unwrap();
    assert_eq!(
        program
            .concepts()
            .unwrap()
            .safety(Type::Record(RecordId(1))),
        Some(safety::SAFE)
    );
    assert_eq!(
        program
            .concepts()
            .unwrap()
            .needs_source_comparison(PlanId(12)),
        Some(false)
    );
}

fn selected_requirement(
    f: &mut Fixture,
    argument: Type,
    form: InlineType,
    capability: ComparisonCapability,
) {
    f.metadata[0].nominal.as_mut().unwrap().arguments = vec![argument.native_kind()];
    let Some(InlineType::Named { arguments, .. }) = f.metadata[0].form.as_mut() else {
        unreachable!()
    };
    *arguments = vec![form];
    f.input.source_concepts[0].type_parameters = 1;
    let SourceComparison::OrderedKey {
        substitution,
        requirements,
        ..
    } = &mut f.input.source_concepts[0].comparison
    else {
        unreachable!()
    };
    *substitution = vec![0];
    *requirements = vec![SourceRequirement {
        argument: 0,
        capability,
    }];
    let FunctionOrigin::Source(origin) = &mut f.input.function_origins[0] else {
        unreachable!()
    };
    origin.type_arguments = vec![argument];
}
fn bool_form() -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec!["Bool".into()],
        },
        arguments: vec![],
        opaque: false,
    }
}
#[test]
fn explicit_key_bounds_participate_in_selected_cycle_detection() {
    let mut f = Fixture::new(false);
    f.closed(true);
    add_box(&mut f, Type::Record(RecordId(0)));
    let form = f.metadata[1].form.clone().unwrap();
    selected_requirement(
        &mut f,
        Type::Record(RecordId(1)),
        form,
        ComparisonCapability::Equality,
    );
    // Token<Box> has an Int key constrained by Box equality; Box stores Token<Box>.
    // The key's Int result cannot close the bound-only selected cycle.
    f.expect(V::ConceptSelectedCycle);
}
#[test]
fn explicit_key_bounds_control_availability_without_becoming_execution_children() {
    let mut f = Fixture::new(false);
    f.closed(true);
    selected_requirement(
        &mut f,
        Type::Bool,
        bool_form(),
        ComparisonCapability::Equality,
    );
    let program = f.clone().run().unwrap();
    assert_eq!(
        program.concepts().unwrap().plans()[10].kind,
        PlanKind::SelectedKey {
            function: FunctionId(0),
            result: Type::Int,
            result_plan: PlanId(0)
        }
    );
    let SourceComparison::OrderedKey { requirements, .. } =
        &mut f.input.source_concepts[0].comparison
    else {
        unreachable!()
    };
    requirements[0].capability = ComparisonCapability::Order;
    f.clone().expect(V::ConceptPlanInvalid);
    f.input.comparison_plans[10].kind = PlanKind::None;
    f.input.comparison_plans[11].kind = PlanKind::None;
    assert!(f.run().is_ok());
}
#[test]
fn original_key_bounds_require_unique_in_range_owner_ordinals() {
    for duplicate in [false, true] {
        let mut f = Fixture::new(false);
        f.closed(true);
        selected_requirement(
            &mut f,
            Type::Bool,
            bool_form(),
            ComparisonCapability::Equality,
        );
        let SourceComparison::OrderedKey { requirements, .. } =
            &mut f.input.source_concepts[0].comparison
        else {
            unreachable!()
        };
        if duplicate {
            requirements.push(requirements[0]);
        } else {
            requirements[0].argument = 1;
        }
        f.expect(V::ConceptSelectedKeyMismatch);
    }
}

fn int_form() -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec!["Int".into()],
        },
        arguments: vec![],
        opaque: false,
    }
}
#[test]
fn validated_projection_stays_public_and_its_constructor_cannot_be_forged() {
    let mut f = Fixture::new(true);
    f.records[0].fields.truncate(1);
    f.metadata[0].nominal = None;
    f.metadata[0].role = TypeRole::Validated;
    f.metadata[0].form = Some(InlineType::Validated {
        value: Box::new(int_form()),
        rule: key("Owner", SymbolKind::Rule, &["valid"]),
        fingerprint: "a".repeat(64),
    });
    f.metadata[0].rule_public = Some(true);
    f.semantic().access = RepresentationAccess::Ordinary {
        fields: vec![MemberAccess::Public],
    };
    f.semantic().construction = Construction::RuntimeOnly;
    f.input.comparison_plans[10].kind = PlanKind::Structural {
        children: vec![PlanId(0)],
        rule: ContainerRule::Record,
    };
    assert!(f.clone().run().is_ok());
    f.semantic().construction = Construction::Public;
    f.expect(V::ConceptCatalogIdentityInvalid);
}
fn core_form(name: &str, arguments: Vec<InlineType>, opaque: bool) -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name.into()],
        },
        arguments,
        opaque,
    }
}
fn core_meta(
    ty: Type,
    role: TypeRole,
    form: InlineType,
    arguments: Vec<Type>,
    fields: usize,
) -> TypeMetadata {
    let InlineType::Named { declaration, .. } = &form else {
        unreachable!()
    };
    let declaration = declaration.clone();
    let mut m = metadata(ty, declaration.clone(), fields);
    m.role = role;
    m.form = Some(form);
    m.nominal.as_mut().unwrap().arguments = arguments.into_iter().map(Type::native_kind).collect();
    let (access, construction) = existing_type_permissions(&m, fields).unwrap();
    m.semantics = Some(TypeSemantics {
        access,
        construction,
        comparison: ComparisonSemantics::ExistingBuiltin {
            contract: declaration,
        },
        safety: safety::SAFE,
    });
    m
}
fn add_set(f: &mut Fixture) {
    let link = Type::Record(RecordId(1));
    let set = Type::Record(RecordId(2));
    let list = Type::Variant(VariantId(0));
    let at = f.sources[0].span(310..340).unwrap();
    f.records.push(RecordType {
        name: "Link".into(),
        span: at,
        fields: vec![
            RecordField {
                name: "left".into(),
                ty: Type::Int,
                span: at,
            },
            RecordField {
                name: "right".into(),
                ty: list,
                span: at,
            },
        ],
    });
    f.records.push(RecordType {
        name: "SetValues".into(),
        span: at,
        fields: vec![RecordField {
            name: "values".into(),
            ty: list,
            span: at,
        }],
    });
    f.variants.push(VariantType {
        name: "ListValues".into(),
        span: at,
        cases: vec![
            VariantCase {
                name: "Empty".into(),
                payload: None,
                span: at,
            },
            VariantCase {
                name: "Cons".into(),
                payload: Some(link),
                span: at,
            },
        ],
    });
    let list_form = core_form("List", vec![int_form()], false);
    f.metadata.extend([
        core_meta(
            link,
            TypeRole::Pair,
            core_form("Pair", vec![int_form(), list_form.clone()], false),
            vec![Type::Int, list],
            2,
        ),
        core_meta(
            set,
            TypeRole::Set,
            core_form("Set", vec![int_form()], true),
            vec![Type::Int],
            1,
        ),
        core_meta(list, TypeRole::List, list_form, vec![Type::Int], 0),
    ]);
    f.input.comparison_plans.extend([
        ComparisonPlan {
            ty: link,
            capability: ComparisonCapability::Equality,
            kind: PlanKind::Structural {
                children: vec![PlanId(0), PlanId(16)],
                rule: ContainerRule::Record,
            },
        },
        ComparisonPlan {
            ty: link,
            capability: ComparisonCapability::Order,
            kind: PlanKind::None,
        },
        ComparisonPlan {
            ty: set,
            capability: ComparisonCapability::Equality,
            kind: PlanKind::Structural {
                children: vec![PlanId(0)],
                rule: ContainerRule::Set,
            },
        },
        ComparisonPlan {
            ty: set,
            capability: ComparisonCapability::Order,
            kind: PlanKind::None,
        },
        ComparisonPlan {
            ty: list,
            capability: ComparisonCapability::Equality,
            kind: PlanKind::Structural {
                children: vec![PlanId(0)],
                rule: ContainerRule::List,
            },
        },
        ComparisonPlan {
            ty: list,
            capability: ComparisonCapability::Order,
            kind: PlanKind::None,
        },
    ]);
}
#[test]
fn admitted_set_carriers_keep_private_construction_and_representation() {
    let mut f = Fixture::new(false);
    add_set(&mut f);
    assert!(f.clone().run().is_ok());
    let mut forged = f.clone();
    let semantic = forged.metadata[2].semantics.as_mut().unwrap();
    semantic.access = RepresentationAccess::Ordinary {
        fields: vec![MemberAccess::Public],
    };
    semantic.construction = Construction::Public;
    forged.expect(V::ConceptCatalogIdentityInvalid);
    let fun = &mut f.functions[0];
    let at = fun.span;
    fun.parameters[0].ty = Type::Variant(VariantId(0));
    fun.registers[0].ty = fun.parameters[0].ty;
    fun.result_type = Type::Record(RecordId(2));
    fun.registers[1].ty = fun.result_type;
    fun.blocks[0].instructions[0] = Instruction {
        destination: Register(1),
        operation: Operation::ConstructRecord {
            record: RecordId(2),
            fields: vec![Register(0)],
        },
        span: at,
    };
    f.expect(V::ConceptRepresentationAccessDenied);
}
#[test]
fn catalog_permissions_distinguish_public_fields_and_checked_construction() {
    for (role, name) in [
        (TypeRole::Nat, "Nat"),
        (TypeRole::Index, "Index"),
        (TypeRole::Position, "Position"),
        (TypeRole::FiniteDecimal, "FiniteDecimal"),
        (TypeRole::ValidatedTree, "ValidatedTree"),
        (TypeRole::Text, "Text"),
    ] {
        let mut meta = metadata(
            Type::Record(RecordId(0)),
            SymbolKey {
                module: ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                },
                kind: SymbolKind::Builtin,
                name: vec![name.into()],
            },
            1,
        );
        meta.role = role;
        assert_eq!(
            existing_type_permissions(&meta, 1),
            Some((
                RepresentationAccess::Ordinary {
                    fields: vec![MemberAccess::Public]
                },
                Construction::RuntimeOnly
            ))
        );
    }
    for (role, name) in [
        (TypeRole::Dictionary, "Dictionary"),
        (TypeRole::Selector, "Selector"),
        (TypeRole::RuntimeOpaque, "Cell"),
    ] {
        let mut meta = metadata(
            Type::Record(RecordId(0)),
            SymbolKey {
                module: ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                },
                kind: SymbolKind::Builtin,
                name: vec![name.into()],
            },
            1,
        );
        meta.role = role;
        assert_eq!(
            existing_type_permissions(&meta, 1),
            Some((RepresentationAccess::RuntimeOnly, Construction::RuntimeOnly))
        );
    }
}

#[test]
fn unavailable_selected_specialization_retains_facts_without_a_function() {
    let mut f = Fixture::new(false);
    f.closed(true);
    selected_requirement(&mut f, Type::Bool, bool_form(), ComparisonCapability::Order);
    f.functions.clear();
    f.input.function_origins.clear();
    f.semantic().comparison = ComparisonSemantics::OrderedKey {
        function: None,
        result: Type::Int,
    };
    f.input.comparison_plans[10].kind = PlanKind::None;
    f.input.comparison_plans[11].kind = PlanKind::None;
    let checked = f.clone().run().unwrap();
    assert_eq!(
        checked
            .concepts()
            .unwrap()
            .needs_source_comparison(PlanId(10)),
        Some(false)
    );
    let SourceComparison::OrderedKey { requirements, .. } =
        &mut f.input.source_concepts[0].comparison
    else {
        unreachable!()
    };
    requirements.clear();
    f.expect(V::ConceptPlanInvalid);
}
#[test]
fn absent_key_body_cannot_forge_selected_result_or_owner_substitution() {
    for mismatch in 0..3 {
        let mut f = Fixture::new(false);
        f.closed(true);
        selected_requirement(&mut f, Type::Bool, bool_form(), ComparisonCapability::Order);
        f.functions.clear();
        f.input.function_origins.clear();
        f.semantic().comparison = ComparisonSemantics::OrderedKey {
            function: None,
            result: Type::Bool,
        };
        f.input.comparison_plans[10].kind = PlanKind::None;
        f.input.comparison_plans[11].kind = PlanKind::None;
        let SourceComparison::OrderedKey { result, .. } =
            &mut f.input.source_concepts[0].comparison
        else {
            unreachable!()
        };
        *result = InlineType::Parameter {
            owner: key("Owner", SymbolKind::Record, &["Token"]),
            ordinal: 0,
        };
        assert!(f.clone().run().is_ok());
        match mismatch {
            0 => {
                f.semantic().comparison = ComparisonSemantics::OrderedKey {
                    function: None,
                    result: Type::Int,
                }
            }
            1 => {
                let SourceComparison::OrderedKey { result, .. } =
                    &mut f.input.source_concepts[0].comparison
                else {
                    unreachable!()
                };
                *result = InlineType::Parameter {
                    owner: key("Consumer", SymbolKind::Record, &["Token"]),
                    ordinal: 0,
                };
            }
            _ => {
                let SourceComparison::OrderedKey { result, .. } =
                    &mut f.input.source_concepts[0].comparison
                else {
                    unreachable!()
                };
                *result = InlineType::Parameter {
                    owner: key("Owner", SymbolKind::Record, &["Token"]),
                    ordinal: 1,
                };
            }
        }
        f.expect(V::ConceptSelectedKeyMismatch);
    }
}
#[test]
fn selected_result_order_is_an_eligibility_edge_for_equality() {
    let mut f = Fixture::new(false);
    f.closed(true);
    f.functions.clear();
    f.input.function_origins.clear();
    f.semantic().comparison = ComparisonSemantics::OrderedKey {
        function: None,
        result: Type::Bool,
    };
    let SourceComparison::OrderedKey { result, .. } = &mut f.input.source_concepts[0].comparison
    else {
        unreachable!()
    };
    *result = bool_form();
    f.input.comparison_plans[10].kind = PlanKind::None;
    f.input.comparison_plans[11].kind = PlanKind::None;
    assert!(f.run().is_ok());
}

#[test]
fn layout_safety_adapter_checks_catalog_identity_children_and_rows() {
    let f = Fixture::new(false);
    assert_eq!(
        derive_layout_safety(&f.records, &f.variants, &f.metadata).unwrap()
            [&Type::Record(RecordId(0))],
        safety::SAFE
    );
    let mut missing = f.clone();
    missing.metadata.clear();
    assert!(derive_layout_safety(&missing.records, &missing.variants, &missing.metadata).is_err());
    let mut malformed = f.clone();
    malformed.records[0].fields[0].ty = Type::Record(RecordId(usize::MAX));
    assert!(
        derive_layout_safety(&malformed.records, &malformed.variants, &malformed.metadata).is_err()
    );
    let mut forged = f;
    forged.metadata[0].role = TypeRole::RuntimeOpaque;
    assert!(derive_layout_safety(&forged.records, &forged.variants, &forged.metadata).is_err());
}
#[test]
fn layout_safety_propagates_affine_stream_storage() {
    let mut f = Fixture::new(false);
    add_set(&mut f);
    let at = f.records[0].span;
    let option = Type::Variant(VariantId(1));
    let stream = Type::Record(RecordId(3));
    f.variants.push(VariantType {
        name: "OptionalInteger".into(),
        span: at,
        cases: vec![
            VariantCase {
                name: "Present".into(),
                payload: Some(Type::Int),
                span: at,
            },
            VariantCase {
                name: "Absent".into(),
                payload: None,
                span: at,
            },
        ],
    });
    f.metadata.push(core_meta(
        option,
        TypeRole::Option,
        core_form("Option", vec![int_form()], false),
        vec![Type::Int],
        0,
    ));
    f.records.push(RecordType {
        name: "StreamValue".into(),
        span: at,
        fields: vec![
            RecordField {
                name: "_task".into(),
                ty: Type::Int,
                span: at,
            },
            RecordField {
                name: "_items".into(),
                ty: Type::Variant(VariantId(0)),
                span: at,
            },
            RecordField {
                name: "_closed".into(),
                ty: Type::Bool,
                span: at,
            },
            RecordField {
                name: "_grant".into(),
                ty: Type::Int,
                span: at,
            },
            RecordField {
                name: "_failure".into(),
                ty: option,
                span: at,
            },
        ],
    });
    f.metadata.push(core_meta(
        stream,
        TypeRole::RuntimeOpaque,
        core_form("Stream", vec![int_form(), int_form()], true),
        vec![Type::Int, Type::Int],
        5,
    ));
    f.records[0].fields[0].ty = stream;
    let derived = derive_layout_safety(&f.records, &f.variants, &f.metadata).unwrap();
    assert_eq!(
        derived[&stream],
        ConcreteSafety {
            copyable: false,
            comparison_safe: false,
            transferable: TransferSafety::Forbidden
        }
    );
    assert_eq!(derived[&Type::Record(RecordId(0))], derived[&stream]);
}

#[test]
fn semantic_registration_rechecks_plans_safety_and_source_propagation() {
    let mut f = Fixture::new(false);
    f.closed(true);
    let p = f.run().unwrap();
    let registration = p.semantic_registration().unwrap();
    let kinds = vec![Type::Record(RecordId(0)).native_kind()];
    let checked = registration::validate(&p, &kinds, &registration).unwrap();
    assert!(!checked.permits_raw(kinds[0], ComparisonCapability::Equality));
    for mutation in 0..5 {
        let mut table = registration.clone();
        match mutation {
            0 => table.rows.clear(),
            1 => table.rows.push(table.rows[0].clone()),
            2 => table.rows[0].needs_source_comparison = false,
            3 => table.rows[0].safety.copyable = false,
            _ => table.rows[0].equality = registration::Rule::Selected { result: u32::MAX },
        }
        assert!(registration::validate(&p, &kinds, &table).is_err());
    }
    let p = Fixture::new(false).run().unwrap();
    let table = p.semantic_registration().unwrap();
    assert!(
        registration::validate(&p, &kinds, &table)
            .unwrap()
            .permits_raw(kinds[0], ComparisonCapability::Equality)
    );
}

fn lowering_fixture(operation: &str, canonical: bool) -> Fixture {
    let mut f = Fixture::new(false);
    add_set(&mut f);
    let function = &mut f.functions[0];
    let list = Type::Variant(VariantId(0));
    let result = if operation == "unique values" {
        Type::Record(RecordId(2))
    } else {
        Type::Int
    };
    function.parameters[0].ty = list;
    function.registers[0].ty = list;
    function.result_type = result;
    function.registers[1].ty = result;
    function.blocks[0].instructions[0].operation = if operation == "unique values" {
        Operation::Collection {
            operation: CollectionOp::SetFromList,
            arguments: vec![Register(0)],
        }
    } else {
        Operation::Integer {
            radix: 10,
            digits: "0".into(),
        }
    };
    if operation == "unique values" && !canonical {
        let at = function.span;
        function.registers.push(RegisterInfo {
            ty: Type::Int,
            span: at,
            name: None,
        });
        function.blocks[0].instructions.push(Instruction {
            destination: Register(2),
            operation: Operation::Integer {
                radix: 10,
                digits: "0".into(),
            },
            span: at,
        });
    }
    f.input.function_origins[0] = FunctionOrigin::Generated {
        recipe: GeneratedRecipe::ExistingLowering(LoweringRecipe {
            version: 1,
            kind: LoweringKind::Prelude {
                operation: operation.into(),
            },
            types: vec![list, result],
            targets: vec![],
        }),
    };
    f
}

#[test]
fn canonical_and_neutral_lowering_join_concept_admission() {
    assert!(lowering_fixture("unique values", true).run().is_ok());
    assert!(lowering_fixture("total", false).run().is_ok());
    lowering_fixture("unique values", false).expect(V::ConceptGeneratedRecipeUnavailable);
    lowering_fixture("invented helper", false).expect(V::ConceptGeneratedRecipeUnavailable);
}

#[test]
fn neutral_lowering_keeps_public_access_and_cannot_open_work_regions() {
    let mut f = lowering_fixture("total", false);
    f.private_field();
    let function = &mut f.functions[0];
    let at = function.span;
    function.registers.push(RegisterInfo {
        ty: Type::String,
        span: at,
        name: None,
    });
    function.blocks[0].instructions.push(Instruction {
        destination: Register(2),
        operation: Operation::String("label".into()),
        span: at,
    });
    function.registers.push(RegisterInfo {
        ty: Type::Record(RecordId(0)),
        span: at,
        name: None,
    });
    function.blocks[0].instructions.push(Instruction {
        destination: Register(3),
        operation: Operation::ConstructRecord {
            record: RecordId(0),
            fields: vec![Register(1), Register(2)],
        },
        span: at,
    });
    f.expect(V::ConceptRepresentationAccessDenied);
    let mut f = lowering_fixture("total", false);
    let function = &mut f.functions[0];
    let at = function.span;
    function.registers.push(RegisterInfo {
        ty: Type::Unit,
        span: at,
        name: None,
    });
    function.blocks[0].instructions.push(Instruction {
        destination: Register(2),
        operation: Operation::BeginSemanticWork,
        span: at,
    });
    f.expect(V::ConceptGeneratedRecipeUnavailable);
}

#[test]
fn lowering_recipe_metadata_has_preflight_limits() {
    for kind in [
        LoweringKind::Prelude {
            operation: "x".repeat(MAX_CONCEPT_METADATA_BYTES),
        },
        LoweringKind::RuleCheck {
            rule: key("Owner", SymbolKind::Rule, &["positive"]),
            fingerprint: "1".repeat(64),
            label: "x".repeat(MAX_CONCEPT_METADATA_BYTES),
            case: 1,
            must: true,
        },
    ] {
        let mut f = lowering_fixture("total", false);
        let FunctionOrigin::Generated {
            recipe: GeneratedRecipe::ExistingLowering(recipe),
        } = &mut f.input.function_origins[0]
        else {
            unreachable!()
        };
        recipe.kind = kind;
        f.expect(V::ConceptBudgetExceeded);
    }
    let mut f = lowering_fixture("total", false);
    let FunctionOrigin::Generated {
        recipe: GeneratedRecipe::ExistingLowering(recipe),
    } = &mut f.input.function_origins[0]
    else {
        unreachable!()
    };
    recipe.targets = vec![FunctionId(0); crate::MAX_SEMANTIC_FACTS + 1];
    f.expect(V::ConceptBudgetExceeded);
}

#[test]
fn concept_rule_metadata_is_admitted_atomically_and_remains_bound() {
    let f = Fixture::new(false);
    let rule = crate::RuleMetadata {
        key: key("Owner", SymbolKind::Rule, &["positive"]),
        fingerprint: "1".repeat(64),
        public: true,
        subject: Type::Int.native_kind(),
    };
    let rules = vec![rule];
    let verify = || {
        verify_with_concepts_and_rules(
            f.functions.clone(),
            f.records.clone(),
            f.variants.clone(),
            f.metadata.clone(),
            &f.sources,
            f.input.clone(),
            rules.clone(),
        )
        .unwrap()
    };
    assert_eq!(verify().rules(), rules);
    assert!(verify().with_rules(rules.clone()).is_ok());
    assert_eq!(
        verify().with_rules(Vec::new()).unwrap_err().1.check,
        V::RuleMetadataIdentityOrSubjectIsInvalid
    );
    let mut changed = rules.clone();
    changed[0].fingerprint = "2".repeat(64);
    assert_eq!(
        verify().with_rules(changed).unwrap_err().1.check,
        V::RuleMetadataIdentityOrSubjectIsInvalid
    );
}
