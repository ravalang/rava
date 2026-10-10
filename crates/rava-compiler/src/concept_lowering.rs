//! Concrete selected-comparison dispatch after ordinary operand lowering.
use rava_core::concepts::templates::{self, Bindings, CarrierShape, Context, TemplateError};
use rava_core::concepts::{FunctionOrigin, GeneratedRecipe, HelperRecipe};
use rava_core::{self as core, Function, FunctionId, Instruction};
use rava_source::{Diagnostic, Span};

#[derive(Clone)]
struct Request {
    function: usize,
    block: usize,
    instruction: usize,
    original: Instruction,
}
#[derive(Clone)]
struct Reserved {
    recipe: HelperRecipe,
    anchor: Span,
}
/// Carrier interning occurs between preparation and publication. Existing concrete
/// identities and plan rows retain their indices while those carriers are added.
pub(crate) struct Prepared {
    pub carriers: Vec<CarrierShape>,
    requests: Vec<Request>,
    helpers: Vec<Reserved>,
    original_functions: usize,
}
fn failure(error: TemplateError, span: Span) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let reason = if matches!(error, TemplateError::Budget { .. }) {
        Reason::BackendLimit
    } else {
        Reason::CoreVerification
    };
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Operation("construct checked comparison helpers".into()),
        Some(span),
    );
    match error {
        TemplateError::Budget {
            resource,
            maximum,
            observed,
        } => {
            explanation.fact(
                FactValue::Budget {
                    name: resource.into(),
                    maximum: Some(maximum as u64),
                    observed: Some(observed as u64),
                },
                Some(span),
            );
        }
        _ => {
            let check = match error {
                TemplateError::Recipe => "comparison_recipe",
                TemplateError::Plan => "comparison_plan",
                TemplateError::Shape => "comparison_carrier_shape",
                TemplateError::Binding => "comparison_binding",
                TemplateError::Body => "comparison_canonical_body",
                TemplateError::WorkBalance => "comparison_work_balance",
                TemplateError::Budget { .. } => unreachable!(),
            };
            explanation.fact(
                FactValue::Invariant {
                    phase: "comparison lowering".into(),
                    check: check.into(),
                    subject: None,
                    expected: Some("the admitted canonical comparison recipe".into()),
                    observed: None,
                },
                Some(span),
            );
            explanation.fact(
                FactValue::Requirement {
                    rule: "R068".into(),
                    detail: error.to_string(),
                },
                Some(span),
            );
        }
    }
    Diagnostic::at(
        if reason == Reason::BackendLimit {
            "E_LIMIT"
        } else {
            "E_INTERNAL"
        },
        "R068",
        error.to_string(),
        span,
    )
    .explained(explanation)
}

impl Prepared {
    pub(crate) fn carrier_anchor(&self) -> Option<Span> {
        self.requests.first().map(|request| request.original.span)
    }

    fn reserve(
        &mut self,
        context: &Context<'_>,
        recipe: HelperRecipe,
        anchor: Span,
    ) -> Result<(), TemplateError> {
        let mut queue = std::collections::VecDeque::from([recipe]);
        while let Some(recipe) = queue.pop_front() {
            if self.helpers.iter().any(|h| h.recipe == recipe) {
                continue;
            }
            if self.original_functions + self.helpers.len() >= core::MAX_FUNCTIONS {
                return Err(TemplateError::Budget {
                    resource: "comparison lowering functions",
                    maximum: core::MAX_FUNCTIONS,
                    observed: self
                        .original_functions
                        .saturating_add(self.helpers.len())
                        .saturating_add(1),
                });
            }
            let requirements = templates::requirements(context, &recipe)?;
            self.helpers.push(Reserved { recipe, anchor });
            for carrier in requirements.carriers {
                if !self.carriers.contains(&carrier) {
                    self.carriers.push(carrier);
                }
            }
            queue.extend(requirements.helpers);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn helper_count(&self) -> usize {
        self.helpers.len()
    }
}
pub(crate) fn prepare(
    functions: &[Function],
    context: &Context<'_>,
) -> Result<Prepared, Diagnostic> {
    let mut prepared = Prepared {
        carriers: vec![],
        requests: vec![],
        helpers: vec![],
        original_functions: functions.len(),
    };
    for (function_index, function) in functions.iter().enumerate() {
        for (block_index, block) in function.blocks.iter().enumerate() {
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                if let Some(recipe) = templates::requested_recipe(context, function, instruction)
                    .map_err(|e| failure(e, instruction.span))?
                {
                    prepared
                        .reserve(context, recipe, instruction.span)
                        .map_err(|e| failure(e, instruction.span))?;
                    prepared.requests.push(Request {
                        function: function_index,
                        block: block_index,
                        instruction: instruction_index,
                        original: instruction.clone(),
                    });
                }
            }
        }
    }
    Ok(prepared)
}
/// Publish after C06 has interned Pair/List shapes and their exact metadata/plans.
/// Passing origins separately leaves the plan table immutably borrowed in Context.
pub(crate) fn apply(
    functions: &mut Vec<Function>,
    origins: &mut Vec<FunctionOrigin>,
    context: &Context<'_>,
    prepared: Prepared,
) -> Result<(), Diagnostic> {
    if prepared.requests.is_empty() {
        return Ok(());
    }
    let anchor = prepared.requests[0].original.span;
    if functions.len() != prepared.original_functions || origins.len() != functions.len() {
        return Err(failure(TemplateError::Binding, anchor));
    }
    for request in &prepared.requests {
        if functions
            .get(request.function)
            .and_then(|f| f.blocks.get(request.block))
            .and_then(|b| b.instructions.get(request.instruction))
            != Some(&request.original)
        {
            return Err(failure(TemplateError::Binding, request.original.span));
        }
    }
    let bindings = Bindings {
        helpers: prepared
            .helpers
            .iter()
            .enumerate()
            .map(|(i, h)| (h.recipe.clone(), FunctionId(functions.len() + i)))
            .collect(),
    };
    let mut generated = Vec::with_capacity(prepared.helpers.len());
    for helper in &prepared.helpers {
        let mut function =
            templates::instantiate(context, &bindings, &helper.recipe, helper.anchor)
                .map_err(|e| failure(e, helper.anchor))?;
        function.name = format!("$comparison{}", functions.len() + generated.len());
        generated.push(function);
    }
    let mut rewritten = functions
        .iter()
        .map(|function| {
            templates::rewrite_function(context, &bindings, function)
                .map_err(|e| failure(e, function.span))
        })
        .collect::<Result<Vec<_>, _>>()?;
    rewritten.extend(generated);
    *functions = rewritten;
    origins.extend(
        prepared
            .helpers
            .into_iter()
            .map(|h| FunctionOrigin::Generated {
                recipe: GeneratedRecipe::Comparison(h.recipe),
            }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_core::concepts::{
        ComparisonCapability, ComparisonPlan, LoweringKind, LoweringRecipe, PlanId, PlanKind,
    };
    use rava_core::{
        Block, Comparison, Operation, Parameter, RecordField, RecordId, RecordType, Register,
        RegisterInfo, Terminator, Type,
    };
    use rava_source::{SourceLimit, SourceStore};

    fn fixture() -> (
        Vec<Function>,
        Vec<RecordType>,
        Vec<ComparisonPlan>,
        Vec<FunctionOrigin>,
    ) {
        let source = SourceStore::default()
            .add("staging", &[b' '; 100], SourceLimit::default())
            .unwrap();
        let at = source.span(0..100).unwrap();
        let token = Type::Record(RecordId(0));
        let parameter = |register, ty| Parameter {
            label: format!("p{register}"),
            register: Register(register),
            ty,
            span: at,
        };
        let register = |ty| RegisterInfo {
            ty,
            span: at,
            name: None,
        };
        let key = Function {
            name: "key".into(),
            span: at,
            parameters: vec![parameter(0, token)],
            result_type: Type::Int,
            effects: 0,
            registers: vec![register(token), register(Type::Int)],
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
        let caller = Function {
            name: "caller".into(),
            span: at,
            parameters: vec![parameter(0, token), parameter(1, token)],
            result_type: Type::Bool,
            effects: 0,
            registers: vec![
                register(token),
                register(token),
                register(Type::Bool),
                register(Type::Bool),
            ],
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![
                    Instruction {
                        destination: Register(2),
                        operation: Operation::Compare(Comparison::Equal, Register(0), Register(1)),
                        span: source.span(20..21).unwrap(),
                    },
                    Instruction {
                        destination: Register(3),
                        operation: Operation::Compare(Comparison::Equal, Register(1), Register(0)),
                        span: source.span(40..41).unwrap(),
                    },
                ],
                terminator: Terminator::Return(Register(3)),
            }],
        };
        let records = vec![RecordType {
            name: "Token".into(),
            span: at,
            fields: vec![RecordField {
                name: "key".into(),
                ty: Type::Int,
                span: at,
            }],
        }];
        let plans = vec![
            ComparisonPlan {
                ty: Type::Int,
                capability: ComparisonCapability::Equality,
                kind: PlanKind::Legacy,
            },
            ComparisonPlan {
                ty: token,
                capability: ComparisonCapability::Equality,
                kind: PlanKind::SelectedKey {
                    function: FunctionId(0),
                    result: Type::Int,
                    result_plan: PlanId(0),
                },
            },
        ];
        let functions = vec![key, caller];
        let origins = functions
            .iter()
            .map(|f| FunctionOrigin::Generated {
                recipe: GeneratedRecipe::ExistingLowering(LoweringRecipe {
                    version: 1,
                    kind: LoweringKind::Prelude {
                        operation: f.name.clone(),
                    },
                    types: f
                        .parameters
                        .iter()
                        .map(|p| p.ty)
                        .chain([f.result_type])
                        .collect(),
                    targets: vec![],
                }),
            })
            .collect();
        (functions, records, plans, origins)
    }
    #[test]
    fn first_request_anchors_reserved_helpers_and_calls_keep_their_own_spans() {
        let (mut functions, records, plans, mut origins) = fixture();
        let context = Context {
            records: &records,
            variants: &[],
            metadata: &[],
            plans: &plans,
        };
        let spans: Vec<_> = functions[1].blocks[0]
            .instructions
            .iter()
            .map(|i| i.span)
            .collect();
        let old_origins = origins.clone();
        let prepared = prepare(&functions, &context).unwrap();
        assert_eq!(prepared.helper_count(), 2);
        assert!(prepared.carriers.is_empty());
        apply(&mut functions, &mut origins, &context, prepared).unwrap();
        assert_eq!(&origins[..2], old_origins);
        assert_eq!(functions.len(), 4);
        assert!(functions[2..].iter().all(|f| f.span == spans[0]));
        for (index, instruction) in functions[1].blocks[0].instructions.iter().enumerate() {
            assert_eq!(instruction.span, spans[index]);
            assert!(matches!(
                instruction.operation,
                Operation::Call {
                    function: FunctionId(2),
                    ..
                }
            ));
        }
    }
    #[test]
    fn changed_prepared_instruction_is_rejected_before_publication() {
        let (mut functions, records, plans, mut origins) = fixture();
        let context = Context {
            records: &records,
            variants: &[],
            metadata: &[],
            plans: &plans,
        };
        let prepared = prepare(&functions, &context).unwrap();
        functions[1].blocks[0].instructions[0].operation =
            Operation::Compare(Comparison::Unequal, Register(0), Register(1));
        let unchanged_functions = functions.clone();
        let unchanged_origins = origins.clone();
        let error = apply(&mut functions, &mut origins, &context, prepared).unwrap_err();
        assert_eq!(
            error.labels[0].span,
            unchanged_functions[1].blocks[0].instructions[0].span
        );
        let explanation = error.explanation.unwrap();
        assert_eq!(
            explanation.reason,
            rava_source::diagnostic::Reason::CoreVerification
        );
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(&fact.value,
            rava_source::diagnostic::FactValue::Invariant { check, .. } if check == "comparison_binding")));
        assert_eq!(functions, unchanged_functions);
        assert_eq!(origins, unchanged_origins);
    }
    #[test]
    fn helper_limit_retains_exact_counter_and_original_comparison_span() {
        let (functions, records, plans, _) = fixture();
        let context = Context {
            records: &records,
            variants: &[],
            metadata: &[],
            plans: &plans,
        };
        let mut full = vec![functions[0].clone(); core::MAX_FUNCTIONS - 1];
        full.push(functions[1].clone());
        let error = match prepare(&full, &context) {
            Ok(_) => panic!("expected helper limit"),
            Err(error) => error,
        };
        let at = functions[1].blocks[0].instructions[0].span;
        assert_eq!(error.labels[0].span, at);
        let explanation = error.explanation.unwrap();
        assert_eq!(
            explanation.reason,
            rava_source::diagnostic::Reason::BackendLimit
        );
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(&fact.value,
            rava_source::diagnostic::FactValue::Budget { name, maximum: Some(maximum), observed: Some(observed) }
                if name == "comparison lowering functions" && *maximum == core::MAX_FUNCTIONS as u64 && *observed == core::MAX_FUNCTIONS as u64 + 1)));
    }
}
