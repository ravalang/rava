//! Dynamic tree shape identities and primitive contracts.
use super::*;
use crate::verification::Check as V;
fn role(program: &VerifiedProgram, ty: Type) -> TypeRole {
    program
        .metadata()
        .iter()
        .find(|m| m.ty == ty)
        .map_or(TypeRole::Nominal, |m| m.role)
}
fn field(program: &VerifiedProgram, ty: Type, index: usize) -> Result<Type, VerificationError> {
    let Type::Record(id) = ty else {
        return Err(err(V::TreeFieldNeedsARecord));
    };
    program
        .records()
        .get(id.0)
        .and_then(|r| r.fields.get(index))
        .map(|f| f.ty)
        .ok_or_else(|| err(V::TreeFieldIsMissing))
}
fn payload(program: &VerifiedProgram, ty: Type, index: usize) -> Result<Type, VerificationError> {
    let Type::Variant(id) = ty else {
        return Err(err(V::TreeCaseNeedsAVariant));
    };
    program
        .variants()
        .get(id.0)
        .and_then(|v| v.cases.get(index))
        .and_then(|c| c.payload)
        .ok_or_else(|| err(V::TreePayloadIsMissing))
}
fn list(program: &VerifiedProgram, ty: Type) -> Result<Type, VerificationError> {
    expect(program, ty, TypeRole::List)?;
    field(program, payload(program, ty, 1)?, 0)
}
fn expect(program: &VerifiedProgram, ty: Type, wanted: TypeRole) -> Result<(), VerificationError> {
    if role(program, ty) == wanted {
        Ok(())
    } else {
        Err(err(V::DynamicTreeRoleMismatch))
    }
}
fn equal(a: Type, b: Type) -> Result<(), VerificationError> {
    if a == b {
        Ok(())
    } else {
        Err(err(V::DynamicTreeComponentTypeMismatch))
    }
}
pub(super) fn verify_role(
    program: &VerifiedProgram,
    ty: Type,
    kind: TypeRole,
) -> Result<(), VerificationError> {
    use TypeRole::*;
    match kind {
        DataNode | SelectorStep | SelectorIssue | SelectionIssue | SchemaIssue | JsonIssue => {
            let Type::Variant(id) = ty else {
                return Err(err(V::DynamicNodeRequiresTaggedLayout));
            };
            let cases = &program.variants()[id.0].cases;
            let expected: &[&str] = match kind {
                DataNode => &[
                    "NullNode",
                    "BoolNode",
                    "NumberNode",
                    "StringNode",
                    "ListNode",
                    "ObjectNode",
                ],
                SelectorStep => &["Wildcard", "Field", "Indexed"],
                SelectorIssue => &["Invalid"],
                SelectionIssue => &["Missing", "Ambiguous"],
                SchemaIssue => &["Mismatch"],
                JsonIssue => &[
                    "NonTerminatingNumber",
                    "MalformedSyntax",
                    "DuplicateKey",
                    "UnsupportedValue",
                ],
                _ => unreachable!(),
            };
            if cases.iter().map(|c| c.name.as_str()).collect::<Vec<_>>() != expected {
                return Err(err(V::DynamicTreeCaseNamesMismatch));
            }
            if matches!(kind, DataNode | SelectorStep | SelectionIssue | JsonIssue)
                && cases[0].payload.is_some()
            {
                return Err(err(V::NullaryTreeCaseHasAPayload));
            }
            if kind == JsonIssue && cases.iter().any(|c| c.payload.is_some()) {
                return Err(err(V::JsonIssueCasesMustBeNullary));
            }
            match kind {
                DataNode => {
                    equal(payload(program, ty, 1)?, Type::Bool)?;
                    expect(program, payload(program, ty, 2)?, FiniteDecimal)?;
                    equal(payload(program, ty, 3)?, Type::String)?;
                    equal(list(program, payload(program, ty, 4)?)?, ty)?;
                    let object = payload(program, ty, 5)?;
                    expect(program, object, Dictionary)?;
                    let pair = list(program, field(program, object, 0)?)?;
                    expect(program, pair, Pair)?;
                    equal(field(program, pair, 0)?, Type::String)?;
                    equal(field(program, pair, 1)?, ty)?;
                }
                SelectorStep => {
                    equal(payload(program, ty, 1)?, Type::String)?;
                    let pair = payload(program, ty, 2)?;
                    expect(program, pair, Pair)?;
                    equal(field(program, pair, 0)?, Type::String)?;
                    expect(program, field(program, pair, 1)?, Nat)?;
                }
                SelectorIssue => expect(program, payload(program, ty, 0)?, SelectorError)?,
                SelectionIssue => expect(program, payload(program, ty, 1)?, SelectionAmbiguity)?,
                SchemaIssue => expect(program, payload(program, ty, 0)?, SchemaDiagnostic)?,
                _ => {}
            }
        }
        _ => {
            let Type::Record(id) = ty else {
                return Err(err(V::TreeCarrierRequiresRecordLayout));
            };
            let fields = &program.records()[id.0].fields;
            let names: &[&str] = match kind {
                DataTree | Json => &["root"],
                FiniteDecimal => &["value"],
                Selector => &["steps"],
                SelectorError => &["offset", "explanation"],
                SelectionAmbiguity => &["count", "locations"],
                Codec => &["decode"],
                TreeSchema => &["name", "version", "check"],
                ValidatedTree => &["value", "schema_name", "schema_version"],
                SchemaDiagnostic => &["location", "expected", "actual"],
                _ => return Err(err(V::UnknownTreeCarrierRole)),
            };
            if fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>() != names {
                return Err(err(V::DynamicTreeFieldNamesMismatch));
            }
            match kind {
                DataTree | Json => expect(program, fields[0].ty, DataNode)?,
                FiniteDecimal => equal(fields[0].ty, Type::Number)?,
                Selector => expect(program, list(program, fields[0].ty)?, SelectorStep)?,
                SelectorError => {
                    expect(program, fields[0].ty, Nat)?;
                    expect(program, fields[1].ty, Text)?;
                }
                SelectionAmbiguity => {
                    expect(program, fields[0].ty, Nat)?;
                    equal(list(program, fields[1].ty)?, Type::String)?;
                }
                Codec => expect(program, fields[0].ty, Function)?,
                TreeSchema => {
                    equal(fields[0].ty, Type::String)?;
                    equal(fields[1].ty, Type::String)?;
                    expect(program, fields[2].ty, Function)?;
                }
                ValidatedTree => {
                    expect(program, fields[0].ty, DataTree)?;
                    equal(fields[1].ty, Type::String)?;
                    equal(fields[2].ty, Type::String)?;
                }
                SchemaDiagnostic => {
                    for f in fields {
                        equal(f.ty, Type::String)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
pub(super) fn verify_operation(
    program: &VerifiedProgram,
    op: CollectionOp,
    args: &[Type],
    out: Type,
) -> Result<(), VerificationError> {
    use CollectionOp::*;
    if args.len() != op.arity() {
        return Err(err(V::DynamicTreePrimitiveArityMismatch));
    }
    match op {
        JsonFromNode => {
            expect(program, out, TypeRole::Json)?;
            expect(program, args[0], TypeRole::DataNode)?;
            equal(field(program, out, 0)?, args[0])?;
        }
        JsonRoot => {
            expect(program, args[0], TypeRole::Json)?;
            equal(field(program, args[0], 0)?, out)?;
            expect(program, out, TypeRole::DataNode)?;
        }
        ParseJson => {
            equal(args[0], Type::String)?;
            expect(program, out, TypeRole::Outcome)?;
            expect(program, payload(program, out, 0)?, TypeRole::Json)?;
            expect(program, payload(program, out, 1)?, TypeRole::JsonIssue)?;
        }
        RenderJson | RenderCanonicalJson => {
            expect(program, args[0], TypeRole::Json)?;
            equal(out, Type::String)?;
        }
        FiniteDecimal => {
            equal(args[0], Type::Number)?;
            expect(program, out, TypeRole::Outcome)?;
            expect(program, payload(program, out, 0)?, TypeRole::FiniteDecimal)?;
            expect(program, payload(program, out, 1)?, TypeRole::JsonIssue)?;
        }
        CompileSelector => {
            equal(args[0], Type::String)?;
            expect(program, out, TypeRole::Outcome)?;
            expect(program, payload(program, out, 0)?, TypeRole::Selector)?;
            expect(program, payload(program, out, 1)?, TypeRole::SelectorIssue)?;
        }
        SelectNodes | SelectOne | ReplaceOne => {
            expect(program, args[0], TypeRole::DataTree)?;
            expect(program, args[1], TypeRole::Selector)?;
            let node = field(program, args[0], 0)?;
            if op == SelectNodes {
                equal(list(program, out)?, node)?;
            } else {
                expect(program, out, TypeRole::Outcome)?;
                expect(program, payload(program, out, 1)?, TypeRole::SelectionIssue)?;
                let value = payload(program, out, 0)?;
                if op == SelectOne {
                    expect(program, value, TypeRole::Option)?;
                    equal(payload(program, value, 0)?, node)?;
                } else {
                    equal(args[2], node)?;
                    equal(value, args[0])?;
                }
            }
        }
        _ => return Err(err(V::OperationDoesNotBelongToDynamicTrees)),
    }
    Ok(())
}
