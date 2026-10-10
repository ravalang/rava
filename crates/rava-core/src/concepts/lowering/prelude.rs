use super::*;
use crate::Comparison;

fn kernel(operation: &str) -> Result<Option<CollectionOp>, VerificationError> {
    let code = match operation {
        "_literal_text" => 69,
        "unique values" => 1,
        "checked dictionary" => 3,
        "combined sets" => 4,
        "shared values" => 5,
        "excluding values" => 6,
        "contains" => 7,
        "size" => 8,
        "finite decimal" => 18,
        "parse json" => 66,
        "render json" => 67,
        "render canonical json" => 68,
        "compile selector" => 19,
        "select nodes" => 20,
        "select one" => 21,
        "replace one" => 22,
        "ordered values" => 10,
        "ordered entries" => 11,
        _ => {
            if let Some(code) = operation.strip_prefix("_collection_") {
                code.parse().map_err(|_| bad())?
            } else if let Some(op) = crate::resources::operation(operation) {
                op.code
            } else {
                return Ok(None);
            }
        }
    };
    CollectionOp::from_code(code).map(Some)
}
pub(super) fn instantiate(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
    operation: &str,
) -> Result<Option<Function>, VerificationError> {
    if let Some(operation) = kernel(operation)? {
        if !recipe.targets.is_empty() || prototype.parameters.len() != operation.arity() {
            return Err(bad());
        }
        // The ordinary Collection verifier retains the operation's exact type,
        // effect and capability contract after this body is instantiated.
        let mut b = Builder::new(prototype);
        let value = b.emit(
            prototype.result_type,
            Operation::Collection {
                operation,
                arguments: b.args.clone(),
            },
        );
        b.ret(value);
        return Ok(Some(b.function));
    }
    if matches!(
        operation,
        "_nat_literal"
            | "as natural"
            | "as integer"
            | "index"
            | "position"
            | "as index"
            | "as position"
    ) {
        return wrappers(context, recipe, prototype, operation).map(Some);
    }
    if matches!(operation, "_nat_add" | "_nat_multiply") {
        return nat_arithmetic(context, recipe, prototype, operation).map(Some);
    }
    if operation == "_json_decimal" {
        return json_decimal(context, recipe, prototype).map(Some);
    }
    if operation == "validate tree" {
        return validate_tree(context, recipe, prototype).map(Some);
    }
    if matches!(operation, "run tasks" | "run until imperfect") {
        if recipe.targets.len() != 1
            || prototype.parameters.len() != 3
            || context.lowering(recipe.targets[0])?.kind != LoweringKind::ClosureDispatch
        {
            return Err(bad());
        }
        let mut b = Builder::new(prototype);
        let value = b.emit(
            prototype.result_type,
            Operation::Tasks {
                function: recipe.targets[0],
                arguments: b.args.clone(),
                until_imperfect: operation == "run until imperfect",
            },
        );
        b.ret(value);
        return Ok(Some(b.function));
    }
    neutral_signature(context, prototype, operation)?;
    Ok(None)
}
/// `+` and `*` on two Nats (Design 117): both are closed over the naturals, so
/// the Int result of the two values is a Nat without a check.
fn nat_arithmetic(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
    operation: &str,
) -> Result<Function, VerificationError> {
    let nat = context.builtin("Nat")?;
    if prototype.parameters.len() != 2
        || prototype.effects != 0
        || !recipe.targets.is_empty()
        || prototype
            .parameters
            .iter()
            .any(|parameter| parameter.ty != nat)
        || prototype.result_type != nat
    {
        return Err(bad());
    }
    let mut b = Builder::new(prototype);
    let (left, right) = (b.args[0], b.args[1]);
    let left = b.project(context, nat, left, 0)?;
    let right = b.project(context, nat, right, 0)?;
    let raw = b.emit(
        Type::Int,
        if operation == "_nat_add" {
            Operation::Add(left, right)
        } else {
            Operation::Multiply(left, right)
        },
    );
    let result = b.record(nat, vec![raw])?;
    b.ret(result);
    Ok(b.function)
}
fn json_decimal(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
) -> Result<Function, VerificationError> {
    if prototype.parameters.len() != 1
        || prototype.parameters[0].ty != Type::Number
        || prototype.result_type != context.builtin("FiniteDecimal")?
        || prototype.effects != 0
        || !recipe.targets.is_empty()
    {
        return Err(bad());
    }
    let issue = context.builtin("JsonIssue")?;
    let outcome = context
        .metadata
        .iter()
        .find(|m| {
            m.role == TypeRole::Outcome
                && context
                    .payload(m.ty, 0)
                    .is_ok_and(|ty| ty == prototype.result_type)
                && context.payload(m.ty, 1).is_ok_and(|ty| ty == issue)
        })
        .map(|m| m.ty)
        .ok_or_else(bad)?;
    let mut b = Builder::new(prototype);
    let checked = b.emit(
        outcome,
        Operation::Collection {
            operation: CollectionOp::FiniteDecimal,
            arguments: b.args.clone(),
        },
    );
    let valid = b.is_case(outcome, checked, 0)?;
    let yes = b.block();
    let no = b.block();
    b.branch(valid, yes, no);
    b.current = yes.0;
    let value = b.payload(context, outcome, checked, 0)?;
    b.ret(value);
    Ok(b.function)
}
fn wrappers(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
    operation: &str,
) -> Result<Function, VerificationError> {
    if prototype.parameters.len() != 1 || prototype.effects != 0 || !recipe.targets.is_empty() {
        return Err(bad());
    }
    let input = prototype.parameters[0].ty;
    let output = prototype.result_type;
    let nat = context.builtin("Nat")?;
    let mut b = Builder::new(prototype);
    let value = b.args[0];
    match operation {
        "_nat_literal" | "as natural" => {
            if input != Type::Int
                || operation == "_nat_literal" && output != nat
                || operation == "as natural"
                    && (!context.role(output, TypeRole::Outcome)
                        || context.payload(output, 0)? != nat)
            {
                return Err(bad());
            }
            let zero = b.integer(0);
            let invalid = b.emit(
                Type::Bool,
                Operation::Compare(Comparison::Less, value, zero),
            );
            let no = b.block();
            let yes = b.block();
            b.branch(invalid, no, yes);
            b.current = no.0;
            if operation == "as natural" {
                let issue = context.payload(output, 1)?;
                if issue != context.builtin("RangeIssue")? {
                    return Err(bad());
                }
                let negative = b.construct(issue, 0, None)?;
                let result = b.construct(output, 1, Some(negative))?;
                b.ret(result);
            }
            b.current = yes.0;
            let natural = b.record(nat, vec![value])?;
            let result = if operation == "as natural" {
                b.construct(output, 0, Some(natural))?
            } else {
                natural
            };
            b.ret(result);
        }
        "as integer" => {
            if input != nat || output != Type::Int {
                return Err(bad());
            }
            let raw = b.project(context, nat, value, 0)?;
            b.ret(raw);
        }
        "index" => {
            if input != nat || output != context.builtin("Index")? {
                return Err(bad());
            }
            let result = b.record(output, vec![value])?;
            b.ret(result);
        }
        "position" => {
            if input != nat
                || !context.role(output, TypeRole::Outcome)
                || context.payload(output, 0)? != context.builtin("Position")?
                || context.payload(output, 1)? != context.builtin("RangeIssue")?
            {
                return Err(bad());
            }
            let raw = b.project(context, nat, value, 0)?;
            let zero = b.integer(0);
            let invalid = b.emit(Type::Bool, Operation::Compare(Comparison::Equal, raw, zero));
            let no = b.block();
            let yes = b.block();
            b.branch(invalid, no, yes);
            b.current = no.0;
            let reason = b.construct(context.payload(output, 1)?, 1, None)?;
            let failed = b.construct(output, 1, Some(reason))?;
            b.ret(failed);
            b.current = yes.0;
            let position = b.record(context.payload(output, 0)?, vec![value])?;
            let success = b.construct(output, 0, Some(position))?;
            b.ret(success);
        }
        "as index" | "as position" => {
            let (from, to) = if operation == "as index" {
                ("Position", "Index")
            } else {
                ("Index", "Position")
            };
            if input != context.builtin(from)? || output != context.builtin(to)? {
                return Err(bad());
            }
            let wrapped = b.project(context, input, value, 0)?;
            let raw = b.project(context, nat, wrapped, 0)?;
            let one = b.integer(1);
            let shifted = b.emit(
                Type::Int,
                if operation == "as index" {
                    Operation::Subtract(raw, one)
                } else {
                    Operation::Add(raw, one)
                },
            );
            let natural = b.record(nat, vec![shifted])?;
            let result = b.record(output, vec![natural])?;
            b.ret(result);
        }
        _ => return Err(bad()),
    }
    Ok(b.function)
}
fn validate_tree(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
) -> Result<Function, VerificationError> {
    if prototype.parameters.len() != 2 || prototype.effects != 0 || recipe.targets.len() != 1 {
        return Err(bad());
    }
    let tree = prototype.parameters[0].ty;
    let schema = prototype.parameters[1].ty;
    let output = prototype.result_type;
    let dispatcher = context.function(recipe.targets[0])?;
    if !context.role(tree, TypeRole::DataTree)
        || !context.role(schema, TypeRole::TreeSchema)
        || !context.role(output, TypeRole::Outcome)
        || !context.role(context.payload(output, 0)?, TypeRole::ValidatedTree)
        || !context.role(context.payload(output, 1)?, TypeRole::SchemaIssue)
        || context.lowering(recipe.targets[0])?.kind != LoweringKind::ClosureDispatch
        || dispatcher
            .parameters
            .iter()
            .map(|p| p.ty)
            .ne([context.field(schema, 2)?, tree])
        || dispatcher.effects != 0
        || !context.role(dispatcher.result_type, TypeRole::Outcome)
        || context.payload(dispatcher.result_type, 0)? != Type::Unit
        || context.payload(dispatcher.result_type, 1)? != context.payload(output, 1)?
    {
        return Err(bad());
    }
    let mut b = Builder::new(prototype);
    let value = b.args[0];
    let schema_value = b.args[1];
    let callback = b.project(context, schema, schema_value, 2)?;
    let result = b.emit(
        dispatcher.result_type,
        Operation::Call {
            function: recipe.targets[0],
            arguments: vec![callback, value],
        },
    );
    let succeeds = b.is_case(dispatcher.result_type, result, 0)?;
    let yes = b.block();
    let no = b.block();
    b.branch(succeeds, yes, no);
    b.current = yes.0;
    let name = b.project(context, schema, schema_value, 0)?;
    let version = b.project(context, schema, schema_value, 1)?;
    let certificate = b.record(context.payload(output, 0)?, vec![value, name, version])?;
    let success = b.construct(output, 0, Some(certificate))?;
    b.ret(success);
    b.current = no.0;
    let issue = b.payload(context, dispatcher.result_type, result, 1)?;
    let failed = b.construct(output, 1, Some(issue))?;
    b.ret(failed);
    Ok(b.function)
}
fn list(context: &Context<'_>, ty: Type) -> Result<Type, VerificationError> {
    if !context.role(ty, TypeRole::List) {
        return Err(bad());
    }
    context.field(context.payload(ty, 1)?, 0)
}
fn neutral_signature(
    context: &Context<'_>,
    prototype: &Function,
    operation: &str,
) -> Result<(), VerificationError> {
    let p: Vec<_> = prototype.parameters.iter().map(|p| p.ty).collect();
    let out = prototype.result_type;
    let valid = match operation {
        "_divide" => {
            p.len() == 2
                && p[0] == p[1]
                && matches!(p[0], Type::Int | Type::Number)
                && context.role(out, TypeRole::Outcome)
                && context.payload(out, 0)? == Type::Number
                && context.payload(out, 1)? == context.builtin("ArithmeticIssue")?
        }
        "total" => {
            p.len() == 1 && list(context, p[0])? == out && matches!(out, Type::Int | Type::Number)
        }
        "average" => {
            p.len() == 1
                && matches!(list(context, p[0])?, Type::Int | Type::Number)
                && context.role(out, TypeRole::Option)
                && context.payload(out, 0)? == Type::Number
        }
        "minimum" | "maximum" | "_extract_first" => {
            p.len() == 1
                && context.role(out, TypeRole::Option)
                && context.payload(out, 0)? == list(context, p[0])?
        }
        "_extract_index" => {
            p.len() == 2
                && (context.role(p[0], TypeRole::Index) || context.role(p[0], TypeRole::Position))
                && context.role(out, TypeRole::Option)
                && context.payload(out, 0)? == list(context, p[1])?
        }
        "_reverse" | "concatenate lists" => {
            p.len() == 2 && p[0] == p[1] && out == p[0] && context.role(out, TypeRole::List)
        }
        "append" => p.len() == 2 && out == p[1] && list(context, out)? == p[0],
        "decode node" => {
            p.len() == 2
                && context.role(p[0], TypeRole::Codec)
                && context.role(p[1], TypeRole::DataNode)
                && context.role(out, TypeRole::Outcome)
                && context.role(context.payload(out, 1)?, TypeRole::SchemaIssue)
                && context.signature(context.field(p[0], 0)?)? == (vec![p[1]], out, 0)
        }
        "combine assessments" => {
            p.len() == 2
                && p[0] == p[1]
                && context.role(p[0], TypeRole::Assessment)
                && context.role(out, TypeRole::Outcome)
                && context.payload(out, 0)? == p[0]
                && context.payload(out, 1)? == context.builtin("AssessmentIssue")?
        }
        "map outcomes"
        | "process sequentially"
        | "process until imperfect"
        | "_coerce_function_list"
        | "_query_map"
        | "_query_filter"
        | "_query_decorate"
        | "_query_join"
        | "_query_left_join" => sequence_signature(context, &p, out, operation)?,
        _ if operation.starts_with("_quant_") => {
            quantifier_signature(context, &p, out, &operation[7..])?
        }
        _ => false,
    };
    let effects = if matches!(
        operation,
        "process sequentially" | "process until imperfect"
    ) {
        255
    } else {
        0
    };
    if !valid || prototype.effects != effects {
        return Err(bad());
    }
    Ok(())
}
fn sequence_signature(
    context: &Context<'_>,
    p: &[Type],
    out: Type,
    operation: &str,
) -> Result<bool, VerificationError> {
    let count = if operation == "_coerce_function_list" {
        1
    } else if operation.ends_with("join") {
        3
    } else {
        2
    };
    if p.len() != count {
        return Ok(false);
    }
    let element = list(context, p[0])?;
    if operation == "_coerce_function_list" {
        let source = context.signature(element)?;
        let target = context.signature(list(context, out)?)?;
        return Ok(source.0 == target.0 && source.1 == target.1 && source.2 & !target.2 == 0);
    }
    let (parameters, result, effects) = context.signature(p[count - 1])?;
    if operation.ends_with("join") {
        let right = list(context, p[1])?;
        let pair = list(context, out)?;
        if parameters != [element, right]
            || result != Type::Bool
            || effects != 0
            || !context.role(pair, TypeRole::Pair)
            || context.field(pair, 0)? != element
        {
            return Ok(false);
        }
        let stored = context.field(pair, 1)?;
        return Ok(if operation == "_query_left_join" {
            context.role(stored, TypeRole::Option) && context.payload(stored, 0)? == right
        } else {
            stored == right
        });
    }
    if parameters != [element] {
        return Ok(false);
    }
    match operation {
        "map outcomes" | "process sequentially" | "process until imperfect" => {
            let expected_effects = if operation == "map outcomes" { 0 } else { 255 };
            if effects != expected_effects || !context.role(result, TypeRole::Outcome) {
                return Ok(false);
            }
            if operation == "process until imperfect" {
                if safety::builtin(context.meta(out)?) != Some("SequentialReport")
                    || list(context, context.field(out, 0)?)? != context.payload(result, 0)?
                    || context.field(out, 2)? != p[0]
                {
                    return Ok(false);
                }
                let failure = context.field(out, 1)?;
                if !context.role(failure, TypeRole::Option) {
                    return Ok(false);
                }
                let indexed = context.payload(failure, 0)?;
                Ok(safety::builtin(context.meta(indexed)?) == Some("Indexed")
                    && context.field(indexed, 1)? == context.payload(result, 1)?)
            } else {
                Ok(list(context, out)? == result)
            }
        }
        "_query_map" => Ok(effects == 0 && list(context, out)? == result),
        "_query_filter" => Ok(effects == 0 && result == Type::Bool && out == p[0]),
        "_query_decorate" => {
            let pair = list(context, out)?;
            Ok(effects == 0
                && context.role(pair, TypeRole::Pair)
                && context.field(pair, 0)? == result
                && context.field(pair, 1)? == element)
        }
        _ => Ok(false),
    }
}
fn quantifier_signature(
    context: &Context<'_>,
    p: &[Type],
    out: Type,
    mode: &str,
) -> Result<bool, VerificationError> {
    let ordinary = matches!(
        mode,
        "all_short" | "all_full" | "any_short" | "any_full" | "none_short" | "none_full"
    );
    let counted = mode
        .strip_prefix("count_")
        .filter(|s| matches!(*s, "eq" | "ge" | "le" | "gt" | "lt"))
        .is_some();
    let percentage = mode
        .strip_prefix("percent_")
        .filter(|s| matches!(*s, "eq" | "ge" | "le" | "gt" | "lt"))
        .is_some();
    let offset = usize::from(!ordinary);
    if !(ordinary || counted || percentage) || p.len() != 2 + offset || out != Type::Bool {
        return Ok(false);
    }
    if counted && !context.role(p[0], TypeRole::Nat) || percentage && p[0] != Type::Number {
        return Ok(false);
    }
    let element = list(context, p[offset])?;
    Ok(context.signature(p[offset + 1])? == (vec![element], Type::Bool, 0))
}
