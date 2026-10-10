use super::*;
use crate::{
    Block, Comparison, Instruction, Operation, Parameter, RecordField, Register, RegisterInfo,
    Terminator, VariantCase, VariantId,
};
use rava_source::{SourceLimit, SourceStore};

struct Fixture {
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    plans: Vec<ComparisonPlan>,
    span: Span,
    token: Type,
}
impl Fixture {
    fn new() -> Self {
        let mut store = SourceStore::default();
        let source = store
            .add("templates", b"original source", SourceLimit::default())
            .unwrap();
        let span = source.span(0..8).unwrap();
        let mut f = Self {
            records: vec![],
            variants: vec![],
            metadata: vec![],
            plans: vec![],
            span,
            token: Type::Unit,
        };
        for ty in [
            Type::Int,
            Type::Bool,
            Type::Unit,
            Type::Number,
            Type::String,
        ] {
            f.add_plans(
                ty,
                PlanKind::Legacy,
                if matches!(ty, Type::Int | Type::Number | Type::String) {
                    PlanKind::Legacy
                } else {
                    PlanKind::None
                },
            );
        }
        let token = f.record(TypeRole::Nominal, &[Type::Int, Type::Int]);
        f.token = token;
        for capability in [ComparisonCapability::Equality, ComparisonCapability::Order] {
            let id = f.context().plan_for(token, capability).unwrap();
            let result_plan = f.context().plan_for(Type::Int, capability).unwrap();
            f.plans[id.0].kind = PlanKind::SelectedKey {
                function: FunctionId(0),
                result: Type::Int,
                result_plan,
            };
        }
        f
    }
    fn context(&self) -> Context<'_> {
        Context {
            records: &self.records,
            variants: &self.variants,
            metadata: &self.metadata,
            plans: &self.plans,
        }
    }
    fn add_plans(&mut self, ty: Type, equality: PlanKind, order: PlanKind) {
        self.plans.push(ComparisonPlan {
            ty,
            capability: ComparisonCapability::Equality,
            kind: equality,
        });
        self.plans.push(ComparisonPlan {
            ty,
            capability: ComparisonCapability::Order,
            kind: order,
        });
    }
    fn metadata(&mut self, ty: Type, role: TypeRole) {
        self.metadata.push(TypeMetadata {
            ty,
            role,
            display_name: format!("Type{}", ty.native_kind()),
            nominal: None,
            form: None,
            rule_public: None,
            semantics: None,
        });
    }
    fn record(&mut self, role: TypeRole, fields: &[Type]) -> Type {
        let ty = Type::Record(RecordId(self.records.len()));
        self.records.push(RecordType {
            name: format!("Record{}", self.records.len()),
            fields: fields
                .iter()
                .enumerate()
                .map(|(i, ty)| RecordField {
                    name: format!("field{i}"),
                    ty: *ty,
                    span: self.span,
                })
                .collect(),
            span: self.span,
        });
        self.metadata(ty, role);
        let children = fields
            .iter()
            .map(|ty| {
                self.context()
                    .plan_for(*ty, ComparisonCapability::Equality)
                    .unwrap()
            })
            .collect();
        self.add_plans(
            ty,
            PlanKind::Structural {
                children,
                rule: ContainerRule::Record,
            },
            PlanKind::None,
        );
        ty
    }
    fn pair(&mut self, a: Type, b: Type) -> Type {
        let shape = CarrierShape::pair(CarrierShape::Existing(a), CarrierShape::Existing(b));
        if let Ok(ty) = self.context().carrier(&shape) {
            ty
        } else {
            self.record(TypeRole::Pair, &[a, b])
        }
    }
    fn list(&mut self, element: Type) -> Type {
        let shape = CarrierShape::list(CarrierShape::Existing(element));
        if let Ok(ty) = self.context().carrier(&shape) {
            return ty;
        }
        let id = VariantId(self.variants.len());
        let ty = Type::Variant(id);
        self.variants.push(VariantType {
            name: format!("Variant{}", id.0),
            cases: vec![],
            span: self.span,
        });
        self.metadata(ty, TypeRole::List);
        self.add_plans(ty, PlanKind::None, PlanKind::None);
        let link = self.pair(element, ty);
        self.variants[id.0].cases = vec![
            VariantCase {
                name: "Empty".into(),
                payload: None,
                span: self.span,
            },
            VariantCase {
                name: "More".into(),
                payload: Some(link),
                span: self.span,
            },
        ];
        let id = self
            .context()
            .plan_for(ty, ComparisonCapability::Equality)
            .unwrap();
        self.plans[id.0].kind = PlanKind::Structural {
            children: vec![
                self.context()
                    .plan_for(element, ComparisonCapability::Equality)
                    .unwrap(),
            ],
            rule: ContainerRule::List,
        };
        ty
    }
    fn tagged(&mut self, role: TypeRole, payloads: &[Option<Type>]) -> Type {
        let ty = Type::Variant(VariantId(self.variants.len()));
        self.variants.push(VariantType {
            name: format!("Variant{}", self.variants.len()),
            cases: payloads
                .iter()
                .enumerate()
                .map(|(i, payload)| VariantCase {
                    name: format!("Case{i}"),
                    payload: *payload,
                    span: self.span,
                })
                .collect(),
            span: self.span,
        });
        self.metadata(ty, role);
        let children = payloads
            .iter()
            .flatten()
            .map(|ty| {
                self.context()
                    .plan_for(*ty, ComparisonCapability::Equality)
                    .unwrap()
            })
            .collect();
        self.add_plans(
            ty,
            PlanKind::Structural {
                children,
                rule: ContainerRule::Variant,
            },
            PlanKind::None,
        );
        ty
    }
    fn set(&mut self, element: Type) -> Type {
        let list = self.list(element);
        let ty = self.record(TypeRole::Set, &[list]);
        let id = self
            .context()
            .plan_for(ty, ComparisonCapability::Equality)
            .unwrap();
        self.plans[id.0].kind = PlanKind::Structural {
            children: vec![
                self.context()
                    .plan_for(element, ComparisonCapability::Equality)
                    .unwrap(),
            ],
            rule: ContainerRule::Set,
        };
        ty
    }
    fn dictionary(&mut self, key: Type, value: Type) -> Type {
        let pair = self.pair(key, value);
        let list = self.list(pair);
        let ty = self.record(TypeRole::Dictionary, &[list]);
        let id = self
            .context()
            .plan_for(ty, ComparisonCapability::Equality)
            .unwrap();
        self.plans[id.0].kind = PlanKind::Structural {
            children: vec![
                self.context()
                    .plan_for(key, ComparisonCapability::Equality)
                    .unwrap(),
                self.context()
                    .plan_for(value, ComparisonCapability::Equality)
                    .unwrap(),
            ],
            rule: ContainerRule::Dictionary,
        };
        ty
    }
    fn carrier(&mut self, shape: &CarrierShape) -> Type {
        match shape {
            CarrierShape::Existing(ty) => *ty,
            CarrierShape::Pair(a, b) => {
                let a = self.carrier(a);
                let b = self.carrier(b);
                self.pair(a, b)
            }
            CarrierShape::List(a) => {
                let a = self.carrier(a);
                self.list(a)
            }
        }
    }
    fn recipe(&self, operation: CollectionOp, types: Vec<Type>) -> HelperRecipe {
        let (ty, cap) = compared_collection(&self.context(), operation, &types[..types.len() - 1])
            .unwrap()
            .unwrap();
        HelperRecipe {
            version: 1,
            operation: HelperOperation::Collection(operation),
            types,
            plans: vec![self.context().plan_for(ty, cap).unwrap()],
        }
    }
    fn key(&self) -> Function {
        let Type::Record(record) = self.token else {
            unreachable!()
        };
        Function {
            name: "key".into(),
            span: self.span,
            parameters: vec![Parameter {
                label: "from".into(),
                register: Register(0),
                ty: self.token,
                span: self.span,
            }],
            result_type: Type::Int,
            effects: 0,
            registers: vec![
                RegisterInfo {
                    ty: self.token,
                    span: self.span,
                    name: None,
                },
                RegisterInfo {
                    ty: Type::Int,
                    span: self.span,
                    name: None,
                },
            ],
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: Register(1),
                    operation: Operation::ProjectField {
                        value: Register(0),
                        record,
                        field: 0,
                    },
                    span: self.span,
                }],
                terminator: Terminator::Return(Register(1)),
            }],
        }
    }
    fn build(&mut self, root: HelperRecipe) -> (Vec<Function>, FunctionId) {
        let mut queue = std::collections::VecDeque::from([root.clone()]);
        let mut recipes = vec![];
        while let Some(recipe) = queue.pop_front() {
            if recipes.contains(&recipe) {
                continue;
            }
            let needs = requirements(&self.context(), &recipe).unwrap();
            recipes.push(recipe);
            for carrier in needs.carriers {
                self.carrier(&carrier);
            }
            queue.extend(needs.helpers);
        }
        let bindings = Bindings {
            helpers: recipes
                .iter()
                .enumerate()
                .map(|(i, r)| (r.clone(), FunctionId(i + 1)))
                .collect(),
        };
        let mut functions = vec![self.key()];
        for recipe in &recipes {
            let mut f = instantiate(&self.context(), &bindings, recipe, self.span).unwrap();
            f.name = format!("helper{}", functions.len());
            functions.push(f);
        }
        crate::verify_data_structure(
            functions.clone(),
            self.records.clone(),
            self.variants.clone(),
        )
        .unwrap();
        for function in functions.iter().skip(1) {
            canonical::equivalent(function, function).unwrap();
        }
        (functions, bindings.helper(&root).unwrap())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Int(i64),
    Bool(bool),
    Unit,
    Record(Vec<Value>),
    Variant(usize, Option<Box<Value>>),
}
fn token(key: i64, label: i64) -> Value {
    Value::Record(vec![Value::Int(key), Value::Int(label)])
}
fn pair(a: Value, b: Value) -> Value {
    Value::Record(vec![a, b])
}
fn list(values: Vec<Value>) -> Value {
    values
        .into_iter()
        .rev()
        .fold(Value::Variant(0, None), |tail, head| {
            Value::Variant(1, Some(Box::new(pair(head, tail))))
        })
}
fn set(values: Vec<Value>) -> Value {
    Value::Record(vec![list(values)])
}
fn values(mut value: Value) -> Vec<Value> {
    let mut result = vec![];
    loop {
        match value {
            Value::Variant(0, None) => return result,
            Value::Variant(1, Some(v)) => {
                let Value::Record(mut fields) = *v else {
                    panic!()
                };
                value = fields.pop().unwrap();
                result.push(fields.pop().unwrap());
            }
            _ => panic!("not a list: {value:?}"),
        }
    }
}
fn integer(value: &Value) -> i64 {
    let Value::Int(v) = value else {
        panic!("not Int: {value:?}")
    };
    *v
}
fn field(value: Value, index: usize) -> Value {
    let Value::Record(fields) = value else {
        panic!()
    };
    fields[index].clone()
}
struct Machine<'a> {
    functions: &'a [Function],
    trace: Vec<i64>,
    steps: usize,
    work: usize,
    depth: usize,
}
impl Machine<'_> {
    fn run(&mut self, id: FunctionId, args: Vec<Value>) -> Value {
        if id.0 == 0 {
            self.trace.push(integer(&field(args[0].clone(), 1)));
        }
        let f = &self.functions[id.0];
        let mut regs = vec![Value::Unit; f.registers.len()];
        for (p, v) in f.parameters.iter().zip(args) {
            regs[p.register.0] = v;
        }
        let mut block = 0;
        loop {
            self.steps += 1;
            assert!(self.steps < 100000, "loop did not settle");
            for i in &f.blocks[block].instructions {
                use Operation::*;
                let r = |r: Register| regs[r.0].clone();
                regs[i.destination.0] = match &i.operation {
                    BeginSemanticWork => {
                        self.depth += 1;
                        Value::Unit
                    }
                    SemanticWorkTick => {
                        assert!(self.depth > 0);
                        self.work += 1;
                        Value::Unit
                    }
                    EndSemanticWork => {
                        self.depth -= 1;
                        Value::Unit
                    }
                    BeginScope => Value::Unit,
                    RenewScope(v) | EndScope(v) => r(*v),
                    Bool(v) => Value::Bool(*v),
                    Unit => Value::Unit,
                    Integer { digits, .. } => Value::Int(digits.parse().unwrap()),
                    Negate(v) => Value::Int(-integer(&r(*v))),
                    Not(v) => {
                        let Value::Bool(v) = r(*v) else { panic!() };
                        Value::Bool(!v)
                    }
                    Add(a, b) => Value::Int(integer(&r(*a)) + integer(&r(*b))),
                    Subtract(a, b) => Value::Int(integer(&r(*a)) - integer(&r(*b))),
                    Multiply(a, b) => Value::Int(integer(&r(*a)) * integer(&r(*b))),
                    Compare(op, a, b) => {
                        let a = r(*a);
                        let b = r(*b);
                        Value::Bool(match op {
                            Comparison::Equal => a == b,
                            Comparison::Unequal => a != b,
                            Comparison::Less => integer(&a) < integer(&b),
                            Comparison::LessEqual => integer(&a) <= integer(&b),
                            Comparison::Greater => integer(&a) > integer(&b),
                            Comparison::GreaterEqual => integer(&a) >= integer(&b),
                        })
                    }
                    ConstructRecord { fields, .. } => {
                        Value::Record(fields.iter().map(|v| r(*v)).collect())
                    }
                    ProjectField {
                        value,
                        field: index,
                        ..
                    } => field(r(*value), *index),
                    ConstructVariant { case, payload, .. } => {
                        Value::Variant(*case, payload.map(|v| Box::new(r(v))))
                    }
                    IsCase { value, case, .. } => {
                        let Value::Variant(actual, _) = r(*value) else {
                            panic!()
                        };
                        Value::Bool(actual == *case)
                    }
                    VariantPayload { value, case, .. } => {
                        let Value::Variant(actual, Some(v)) = r(*value) else {
                            panic!()
                        };
                        assert_eq!(actual, *case);
                        *v
                    }
                    Call {
                        function,
                        arguments,
                    } => self.run(*function, arguments.iter().map(|v| r(*v)).collect()),
                    other => panic!("unsupported test instruction {other:?}"),
                };
            }
            match &f.blocks[block].terminator {
                Terminator::Return(r) => return regs[r.0].clone(),
                Terminator::Jump { target, arguments } => {
                    let args: Vec<_> = arguments.iter().map(|r| regs[r.0].clone()).collect();
                    block = target.0;
                    for (r, v) in f.blocks[block].parameters.iter().zip(args) {
                        regs[r.0] = v;
                    }
                }
                Terminator::Branch { condition, yes, no } => {
                    let Value::Bool(test) = regs[condition.0] else {
                        panic!()
                    };
                    block = if test { yes.0 } else { no.0 };
                }
                other => panic!("unsupported {other:?}"),
            }
        }
    }
}
fn execute(fixture: &mut Fixture, recipe: HelperRecipe, args: Vec<Value>) -> (Value, Vec<i64>) {
    let (functions, id) = fixture.build(recipe);
    let mut machine = Machine {
        functions: &functions,
        trace: vec![],
        steps: 0,
        work: 0,
        depth: 0,
    };
    let value = machine.run(id, args);
    assert_eq!(machine.depth, 0);
    (value, machine.trace)
}

#[test]
fn selected_keys_run_left_then_right_even_for_equal_operands() {
    let mut f = Fixture::new();
    let recipe = comparison_recipe(
        &f.context(),
        f.context()
            .plan_for(f.token, ComparisonCapability::Equality)
            .unwrap(),
    )
    .unwrap();
    let value = token(3, 7);
    let (result, trace) = execute(&mut f, recipe, vec![value.clone(), value]);
    assert_eq!(result, Value::Bool(true));
    assert_eq!(trace, [7, 7]);
}
#[test]
fn selected_order_has_exact_negative_zero_positive_results() {
    for (a, b, want) in [(2, 3, -1), (3, 3, 0), (4, 3, 1)] {
        let mut f = Fixture::new();
        let recipe = comparison_recipe(
            &f.context(),
            f.context()
                .plan_for(f.token, ComparisonCapability::Order)
                .unwrap(),
        )
        .unwrap();
        let (result, trace) = execute(&mut f, recipe, vec![token(a, 10), token(b, 20)]);
        assert_eq!(result, Value::Int(want));
        assert_eq!(trace, [10, 20]);
    }
}
#[test]
fn records_variants_and_lists_preserve_short_circuit_order() {
    for kind in 0..3 {
        let mut f = Fixture::new();
        let t = f.token;
        let (ty, left, right) = match kind {
            0 => {
                let ty = f.record(TypeRole::Nominal, &[t, t]);
                (
                    ty,
                    pair(token(1, 1), token(2, 2)),
                    pair(token(9, 3), token(2, 4)),
                )
            }
            1 => {
                let ty = f.tagged(TypeRole::Nominal, &[Some(t), None]);
                (
                    ty,
                    Value::Variant(0, Some(Box::new(token(1, 1)))),
                    Value::Variant(0, Some(Box::new(token(9, 3)))),
                )
            }
            _ => {
                let ty = f.list(t);
                (
                    ty,
                    list(vec![token(1, 1), token(2, 2)]),
                    list(vec![token(9, 3), token(2, 4)]),
                )
            }
        };
        let recipe = comparison_recipe(
            &f.context(),
            f.context()
                .plan_for(ty, ComparisonCapability::Equality)
                .unwrap(),
        )
        .unwrap();
        let (result, trace) = execute(&mut f, recipe, vec![left, right]);
        assert_eq!(result, Value::Bool(false));
        assert_eq!(trace, [1, 3]);
    }
}
#[test]
fn set_creation_membership_and_set_operations_keep_encounter_order() {
    let mut f = Fixture::new();
    let t = f.token;
    let s = f.set(t);
    let l = f.context().field(s, 0).unwrap();
    let recipe = f.recipe(CollectionOp::SetFromList, vec![l, s]);
    let (result, trace) = execute(
        &mut f,
        recipe,
        vec![list(vec![token(1, 10), token(2, 20), token(1, 30)])],
    );
    assert_eq!(result, set(vec![token(1, 10), token(2, 20)]));
    assert_eq!(trace, [20, 10, 30, 10]);
    for (op, want) in [
        (
            CollectionOp::SetUnion,
            vec![token(1, 10), token(2, 20), token(3, 40)],
        ),
        (CollectionOp::SetIntersection, vec![token(2, 20)]),
        (CollectionOp::SetDifference, vec![token(1, 10)]),
    ] {
        let recipe = f.recipe(op, vec![s, s, s]);
        let (result, _) = execute(
            &mut f,
            recipe,
            vec![
                set(vec![token(1, 10), token(2, 20)]),
                set(vec![token(2, 30), token(3, 40)]),
            ],
        );
        assert_eq!(result, set(want));
    }
    let recipe = f.recipe(CollectionOp::Contains, vec![t, s, Type::Bool]);
    let (result, trace) = execute(
        &mut f,
        recipe,
        vec![token(2, 90), set(vec![token(1, 10), token(2, 20)])],
    );
    assert_eq!(result, Value::Bool(true));
    assert_eq!(trace, [90, 10, 90, 20]);
}
#[test]
fn dictionary_replacement_checked_duplicate_and_lookup_follow_key_direction() {
    let mut f = Fixture::new();
    let t = f.token;
    let d = f.dictionary(t, Type::Int);
    let l = f.context().field(d, 0).unwrap();
    let pairs = vec![
        pair(token(1, 10), Value::Int(5)),
        pair(token(2, 20), Value::Int(6)),
        pair(token(1, 30), Value::Int(7)),
    ];
    let recipe = f.recipe(CollectionOp::DictionaryFromPairs, vec![l, d]);
    let (result, trace) = execute(&mut f, recipe, vec![list(pairs.clone())]);
    assert_eq!(result, set(vec![pairs[2].clone(), pairs[1].clone()]));
    assert_eq!(trace, [20, 10, 30, 10]);
    let issue = f.record(TypeRole::DuplicateKey, &[t]);
    let out = f.tagged(TypeRole::Outcome, &[Some(d), Some(issue)]);
    let recipe = f.recipe(CollectionOp::CheckedDictionary, vec![l, out]);
    let (result, trace) = execute(&mut f, recipe, vec![list(pairs)]);
    assert_eq!(
        result,
        Value::Variant(1, Some(Box::new(Value::Record(vec![token(1, 30)]))))
    );
    assert_eq!(trace, [20, 10, 30, 10]);
    let option = f.tagged(TypeRole::Option, &[Some(Type::Int), None]);
    let recipe = f.recipe(CollectionOp::DictionaryLookup, vec![t, d, option]);
    let (result, trace) = execute(
        &mut f,
        recipe,
        vec![
            token(2, 90),
            set(vec![
                pair(token(1, 10), Value::Int(5)),
                pair(token(2, 20), Value::Int(6)),
            ]),
        ],
    );
    assert_eq!(result, Value::Variant(0, Some(Box::new(Value::Int(6)))));
    assert_eq!(trace, [10, 90, 20, 90]);
}
#[test]
fn unique_and_group_keep_first_key_and_row_order() {
    let mut f = Fixture::new();
    let t = f.token;
    let p = f.pair(t, Type::Int);
    let input = f.list(p);
    let output = f.list(Type::Int);
    let data = list(vec![
        pair(token(1, 10), Value::Int(5)),
        pair(token(2, 20), Value::Int(6)),
        pair(token(1, 30), Value::Int(7)),
    ]);
    let recipe = f.recipe(CollectionOp::Unique, vec![input, output]);
    let (result, trace) = execute(&mut f, recipe, vec![data.clone()]);
    assert_eq!(values(result), [Value::Int(5), Value::Int(6)]);
    assert_eq!(trace, [20, 10, 30, 10]);
    let group = f.record(TypeRole::Group, &[t, output]);
    let output = f.list(group);
    let recipe = f.recipe(CollectionOp::Group, vec![input, output]);
    let (result, trace) = execute(&mut f, recipe, vec![data]);
    assert_eq!(
        values(result),
        [
            pair(token(1, 10), list(vec![Value::Int(5), Value::Int(7)])),
            pair(token(2, 20), list(vec![Value::Int(6)]))
        ]
    );
    assert_eq!(trace, [20, 10, 30, 10]);
}
#[test]
fn sort_is_stable_in_both_directions_and_covers_ordered_carriers() {
    for descending in [false, true] {
        let mut f = Fixture::new();
        let t = f.token;
        let p = f.pair(t, Type::Int);
        let input = f.list(p);
        let output = f.list(Type::Int);
        let op = if descending {
            CollectionOp::SortDescending
        } else {
            CollectionOp::SortAscending
        };
        let recipe = f.recipe(op, vec![input, output]);
        let data = [(2, 20), (1, 10), (2, 21), (1, 11), (3, 30)];
        let (result, trace) = execute(
            &mut f,
            recipe,
            vec![list(
                data.iter()
                    .map(|(k, v)| pair(token(*k, *v), Value::Int(*v)))
                    .collect(),
            )],
        );
        assert_eq!(
            values(result),
            if descending {
                vec![30, 20, 21, 10, 11]
            } else {
                vec![10, 11, 20, 21, 30]
            }
            .into_iter()
            .map(Value::Int)
            .collect::<Vec<_>>()
        );
        assert_eq!(&trace[..4], &[20, 10, 21, 11]);
    }
    let mut f = Fixture::new();
    let t = f.token;
    let s = f.set(t);
    let output = f.context().field(s, 0).unwrap();
    let recipe = f.recipe(CollectionOp::OrderedValues, vec![s, output]);
    let (result, _) = execute(&mut f, recipe, vec![set(vec![token(2, 20), token(1, 10)])]);
    assert_eq!(values(result), [token(1, 10), token(2, 20)]);
    let d = f.dictionary(t, Type::Int);
    let output = f.context().field(d, 0).unwrap();
    let recipe = f.recipe(CollectionOp::OrderedEntries, vec![d, output]);
    let (result, _) = execute(
        &mut f,
        recipe,
        vec![set(vec![
            pair(token(2, 20), Value::Int(8)),
            pair(token(1, 10), Value::Int(9)),
        ])],
    );
    assert_eq!(
        values(result),
        [
            pair(token(1, 10), Value::Int(9)),
            pair(token(2, 20), Value::Int(8))
        ]
    );
}
#[test]
fn unordered_equality_marks_used_candidates_and_compares_dictionary_values() {
    for dictionary in [false, true] {
        let mut f = Fixture::new();
        let t = f.token;
        let ty = if dictionary {
            f.dictionary(t, Type::Int)
        } else {
            f.set(t)
        };
        let recipe = comparison_recipe(
            &f.context(),
            f.context()
                .plan_for(ty, ComparisonCapability::Equality)
                .unwrap(),
        )
        .unwrap();
        let wrap = |k, l, v| {
            if dictionary {
                pair(token(k, l), Value::Int(v))
            } else {
                token(k, l)
            }
        };
        let (result, trace) = execute(
            &mut f,
            recipe,
            vec![
                set(vec![wrap(1, 10, 5), wrap(2, 20, 6)]),
                set(vec![wrap(2, 30, 6), wrap(1, 40, 5)]),
            ],
        );
        assert_eq!(result, Value::Bool(true));
        assert_eq!(trace, [10, 30, 10, 40, 20, 30]);
    }
}

#[test]
fn canonical_body_rejects_changed_calls_ticks_exits_dead_registers_and_unreachable_blocks() {
    let mut fixture = Fixture::new();
    let recipe = comparison_recipe(
        &fixture.context(),
        fixture
            .context()
            .plan_for(fixture.token, ComparisonCapability::Equality)
            .unwrap(),
    )
    .unwrap();
    let (functions, id) = fixture.build(recipe);
    let expected = &functions[id.0];
    for mutation in 0..7 {
        let mut actual = expected.clone();
        match mutation {
            0 => {
                let calls: Vec<_> = actual.blocks[0]
                    .instructions
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| matches!(i.operation, Operation::Call { .. }))
                    .map(|(i, _)| i)
                    .collect();
                actual.blocks[0].instructions.swap(calls[0], calls[1]);
            }
            1 => {
                actual.blocks[0]
                    .instructions
                    .retain(|i| !matches!(i.operation, Operation::SemanticWorkTick));
            }
            2 => {
                actual.blocks[0]
                    .instructions
                    .retain(|i| !matches!(i.operation, Operation::EndSemanticWork));
            }
            3 => actual.registers.push(RegisterInfo {
                ty: Type::Unit,
                span: actual.span,
                name: None,
            }),
            4 => actual.blocks.push(Block {
                parameters: vec![],
                instructions: vec![],
                terminator: Terminator::Return(Register(0)),
            }),
            5 => {
                let call = actual.blocks[0]
                    .instructions
                    .iter_mut()
                    .find(|i| matches!(i.operation, Operation::Call { .. }))
                    .unwrap();
                if let Operation::Call { function, .. } = &mut call.operation {
                    *function = id;
                }
            }
            _ => {
                let call = actual.blocks[0]
                    .instructions
                    .iter_mut()
                    .find(|i| matches!(i.operation, Operation::Call { .. }))
                    .unwrap();
                if let Operation::Call { arguments, .. } = &mut call.operation {
                    arguments[0] = actual.parameters[1].register;
                }
            }
        }
        assert!(
            canonical::equivalent(&actual, expected).is_err(),
            "mutation {mutation}"
        );
    }
}

#[test]
fn canonical_body_accepts_pure_register_and_block_renumbering() {
    let mut fixture = Fixture::new();
    let recipe = comparison_recipe(
        &fixture.context(),
        fixture
            .context()
            .plan_for(Type::Int, ComparisonCapability::Order)
            .unwrap(),
    )
    .unwrap();
    let (functions, id) = fixture.build(recipe);
    let expected = &functions[id.0];
    let mut actual = expected.clone();
    let count = actual.registers.len();
    let register = |r: Register| Register(count - 1 - r.0);
    let blocks = actual.blocks.len();
    let block = |b: crate::BlockId| {
        if b.0 == 0 {
            b
        } else {
            crate::BlockId(blocks - b.0)
        }
    };
    actual.registers.reverse();
    for parameter in &mut actual.parameters {
        parameter.register = register(parameter.register);
        parameter.label.push_str(" cosmetic");
    }
    for info in &mut actual.registers {
        info.name = Some("cosmetic".into());
    }
    actual.name = "renumbered".into();
    for b in &mut actual.blocks {
        for r in &mut b.parameters {
            *r = register(*r);
        }
        for instruction in &mut b.instructions {
            instruction.destination = register(instruction.destination);
            instruction.operation = match &instruction.operation {
                Operation::Compare(op, a, b) => Operation::Compare(*op, register(*a), register(*b)),
                Operation::Negate(r) => Operation::Negate(register(*r)),
                other => other.clone(),
            };
        }
        b.terminator = match &b.terminator {
            Terminator::Return(r) => Terminator::Return(register(*r)),
            Terminator::Branch { condition, yes, no } => Terminator::Branch {
                condition: register(*condition),
                yes: block(*yes),
                no: block(*no),
            },
            other => panic!("unexpected {other:?}"),
        };
    }
    actual.blocks[1..].reverse();
    canonical::equivalent(&actual, expected).unwrap();
}

#[test]
fn canonical_loop_rejects_altered_scope_and_iteration_policy() {
    let mut fixture = Fixture::new();
    let ty = fixture.list(fixture.token);
    let recipe = comparison_recipe(
        &fixture.context(),
        fixture
            .context()
            .plan_for(ty, ComparisonCapability::Equality)
            .unwrap(),
    )
    .unwrap();
    let (functions, id) = fixture.build(recipe);
    let expected = &functions[id.0];
    let mut actual = expected.clone();
    let renewal = actual
        .blocks
        .iter_mut()
        .flat_map(|b| &mut b.instructions)
        .find(|i| matches!(i.operation, Operation::RenewScope(_)))
        .unwrap();
    if let Operation::RenewScope(value) = renewal.operation {
        renewal.operation = Operation::EndScope(value);
    }
    assert_eq!(
        canonical::equivalent(&actual, expected),
        Err(TemplateError::Body)
    );
    let mut actual = expected.clone();
    let branch = actual
        .blocks
        .iter_mut()
        .find(|b| matches!(b.terminator, Terminator::Branch { .. }))
        .unwrap();
    if let Terminator::Branch { yes, no, .. } = &mut branch.terminator {
        std::mem::swap(yes, no);
    }
    assert!(canonical::equivalent(&actual, expected).is_err());
}

#[test]
fn recipes_and_carriers_reject_unsupported_or_ambiguous_bindings() {
    let mut fixture = Fixture::new();
    let id = fixture
        .context()
        .plan_for(fixture.token, ComparisonCapability::Equality)
        .unwrap();
    let mut recipe = comparison_recipe(&fixture.context(), id).unwrap();
    recipe.version = 2;
    assert_eq!(
        requirements(&fixture.context(), &recipe),
        Err(TemplateError::Recipe)
    );
    recipe.version = 1;
    recipe.types[0] = Type::Int;
    assert_eq!(
        requirements(&fixture.context(), &recipe),
        Err(TemplateError::Plan)
    );
    let shape = CarrierShape::pair(
        CarrierShape::Existing(Type::Int),
        CarrierShape::Existing(Type::Bool),
    );
    fixture.record(TypeRole::Pair, &[Type::Int, Type::Bool]);
    fixture.record(TypeRole::Pair, &[Type::Int, Type::Bool]);
    assert_eq!(
        fixture.context().carrier(&shape),
        Err(TemplateError::Binding)
    );
}

#[test]
fn recursive_structural_helpers_reserve_their_identity_before_body_construction() {
    let mut fixture = Fixture::new();
    let tree = Type::Variant(VariantId(fixture.variants.len()));
    fixture.variants.push(VariantType {
        name: "Tree".into(),
        cases: vec![],
        span: fixture.span,
    });
    fixture.metadata(tree, TypeRole::Nominal);
    fixture.add_plans(tree, PlanKind::None, PlanKind::None);
    let payload = fixture.pair(fixture.token, tree);
    let Type::Variant(id) = tree else {
        unreachable!()
    };
    fixture.variants[id.0].cases = vec![
        VariantCase {
            name: "End".into(),
            payload: None,
            span: fixture.span,
        },
        VariantCase {
            name: "Next".into(),
            payload: Some(payload),
            span: fixture.span,
        },
    ];
    let root = fixture
        .context()
        .plan_for(tree, ComparisonCapability::Equality)
        .unwrap();
    fixture.plans[root.0].kind = PlanKind::Structural {
        children: vec![
            fixture
                .context()
                .plan_for(payload, ComparisonCapability::Equality)
                .unwrap(),
        ],
        rule: ContainerRule::Variant,
    };
    let value = |label| {
        Value::Variant(
            1,
            Some(Box::new(pair(token(1, label), Value::Variant(0, None)))),
        )
    };
    let recipe = comparison_recipe(&fixture.context(), root).unwrap();
    let (result, trace) = execute(&mut fixture, recipe, vec![value(10), value(20)]);
    assert_eq!(result, Value::Bool(true));
    assert_eq!(trace, [10, 20]);
}

#[test]
fn stable_sort_matches_independent_sequence_oracle_for_728_small_inputs() {
    for descending in [false, true] {
        let mut fixture = Fixture::new();
        let item = fixture.pair(fixture.token, Type::Int);
        let input = fixture.list(item);
        let output = fixture.list(Type::Int);
        let operation = if descending {
            CollectionOp::SortDescending
        } else {
            CollectionOp::SortAscending
        };
        let recipe = fixture.recipe(operation, vec![input, output]);
        let (functions, id) = fixture.build(recipe);
        for length in 0..=5 {
            for encoded in 0..3_usize.pow(length as u32) {
                let mut n = encoded;
                let mut rows = vec![];
                for position in 0..length {
                    rows.push(((n % 3) as i64, position as i64));
                    n /= 3;
                }
                let original = list(
                    rows.iter()
                        .map(|(key, position)| pair(token(*key, *position), Value::Int(*position)))
                        .collect(),
                );
                rows.sort_by(|a, b| {
                    if descending {
                        b.0.cmp(&a.0)
                    } else {
                        a.0.cmp(&b.0)
                    }
                });
                let expected: Vec<_> = rows
                    .into_iter()
                    .map(|(_, position)| Value::Int(position))
                    .collect();
                let mut machine = Machine {
                    functions: &functions,
                    trace: vec![],
                    steps: 0,
                    work: 0,
                    depth: 0,
                };
                assert_eq!(
                    values(machine.run(id, vec![original])),
                    expected,
                    "descending={descending}, length={length}, encoded={encoded}"
                );
                assert_eq!(machine.depth, 0);
            }
        }
    }
}

#[test]
fn concrete_dispatch_preserves_each_source_span_and_compared_component() {
    let mut fixture = Fixture::new();
    let token = fixture.token;
    let plan = fixture
        .context()
        .plan_for(token, ComparisonCapability::Order)
        .unwrap();
    let recipe = comparison_recipe(&fixture.context(), plan).unwrap();
    let mut b = builder::Builder::new(&[token, token], Type::Bool, fixture.span).unwrap();
    let result = b.compare(Comparison::Greater, b.arg(0), b.arg(1)).unwrap();
    b.done(result).unwrap();
    let source = b.finish().unwrap();
    let bindings = Bindings {
        helpers: vec![(recipe, FunctionId(8))],
    };
    let lowered = rewrite_function(&fixture.context(), &bindings, &source).unwrap();
    let calls: Vec<_> = lowered.blocks[0]
        .instructions
        .iter()
        .filter(|i| matches!(i.operation, Operation::Call { .. }))
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].span, fixture.span);
    assert!(
        lowered.blocks[0]
            .instructions
            .iter()
            .all(|i| i.span == fixture.span)
    );
    if let Operation::Call { arguments, .. } = &calls[0].operation {
        assert_eq!(
            arguments,
            &[source.parameters[0].register, source.parameters[1].register]
        );
    }
    let dictionary = fixture.dictionary(Type::Int, token);
    let option = fixture.tagged(TypeRole::Option, &[Some(token), None]);
    let mut b = builder::Builder::new(&[Type::Int, dictionary], option, fixture.span).unwrap();
    let result = b
        .emit(
            option,
            Operation::Collection {
                operation: CollectionOp::DictionaryLookup,
                arguments: vec![b.arg(0), b.arg(1)],
            },
        )
        .unwrap();
    b.done(result).unwrap();
    let source = b.finish().unwrap();
    let unchanged = rewrite_function(&fixture.context(), &Bindings::default(), &source).unwrap();
    assert_eq!(unchanged, source);
}

#[test]
fn template_budget_errors_retain_the_measured_resource() {
    let fixture = Fixture::new();
    let too_many = vec![Type::Unit; crate::MAX_PARAMETERS + 1];
    let error = match builder::Builder::new(&too_many, Type::Unit, fixture.span) {
        Ok(_) => panic!("expected parameter limit"),
        Err(error) => error,
    };
    assert_eq!(
        error,
        TemplateError::Budget {
            resource: "comparison helper parameters",
            maximum: crate::MAX_PARAMETERS,
            observed: crate::MAX_PARAMETERS + 1
        }
    );
    let mut builder = builder::Builder::new(&[], Type::Unit, fixture.span).unwrap();
    let register = builder.function.registers[0].clone();
    builder
        .function
        .registers
        .resize(crate::MAX_REGISTERS, register);
    assert_eq!(
        builder.register(Type::Unit).unwrap_err(),
        TemplateError::Budget {
            resource: "comparison helper registers",
            maximum: crate::MAX_REGISTERS,
            observed: crate::MAX_REGISTERS + 1
        }
    );
    let mut builder = builder::Builder::new(&[], Type::Unit, fixture.span).unwrap();
    let block = builder.function.blocks[0].clone();
    builder.function.blocks.resize(crate::MAX_BLOCKS, block);
    assert_eq!(
        builder.block(&[]).unwrap_err(),
        TemplateError::Budget {
            resource: "comparison helper blocks",
            maximum: crate::MAX_BLOCKS,
            observed: crate::MAX_BLOCKS + 1
        }
    );
}
