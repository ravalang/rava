//! Public dynamic-tree types, typed codecs and selector signatures.
use super::*;
use RecipeDefinition::{Argument, Named, Scalar};
use types::{FixedMember, FixedShape, RecipeDefinition, ShapeKind, ShapeScalar};

pub(super) const SEMANTIC_SHAPES: &[FixedShape] = &[
    FixedShape {
        name: "DataTree",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "root",
            payload: Some(Named("DataNode", &[])),
        }],
    },
    FixedShape {
        name: "Json",
        arity: 0,
        kind: ShapeKind::Record,
        private: true,
        members: &[FixedMember {
            name: "root",
            payload: Some(Named("DataNode", &[])),
        }],
    },
    FixedShape {
        name: "FiniteDecimal",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "value",
            payload: Some(Scalar(ShapeScalar::Number)),
        }],
    },
    FixedShape {
        name: "Selector",
        arity: 0,
        kind: ShapeKind::Record,
        private: true,
        members: &[FixedMember {
            name: "steps",
            payload: Some(Named("List", &[Named("SelectorStep", &[])])),
        }],
    },
    FixedShape {
        name: "SelectorError",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "offset",
                payload: Some(Named("Nat", &[])),
            },
            FixedMember {
                name: "explanation",
                payload: Some(Named("Text", &[])),
            },
        ],
    },
    FixedShape {
        name: "SelectionAmbiguity",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "count",
                payload: Some(Named("Nat", &[])),
            },
            FixedMember {
                name: "locations",
                payload: Some(Named("List", &[Scalar(ShapeScalar::String)])),
            },
        ],
    },
    FixedShape {
        name: "Codec",
        arity: 1,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "decode",
            payload: Some(RecipeDefinition::Function(
                &[("node", Named("DataNode", &[]))],
                &Named("Outcome", &[Argument(0), Named("SchemaIssue", &[])]),
                0,
            )),
        }],
    },
    FixedShape {
        name: "TreeSchema",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "name",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "version",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "check",
                payload: Some(RecipeDefinition::Function(
                    &[("tree", Named("DataTree", &[]))],
                    &Named(
                        "Outcome",
                        &[Scalar(ShapeScalar::Unit), Named("SchemaIssue", &[])],
                    ),
                    0,
                )),
            },
        ],
    },
    FixedShape {
        name: "ValidatedTree",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "value",
                payload: Some(Named("DataTree", &[])),
            },
            FixedMember {
                name: "schema_name",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "schema_version",
                payload: Some(Scalar(ShapeScalar::String)),
            },
        ],
    },
    FixedShape {
        name: "SchemaDiagnostic",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "location",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "expected",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "actual",
                payload: Some(Scalar(ShapeScalar::String)),
            },
        ],
    },
    FixedShape {
        name: "DataNode",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "NullNode",
                payload: None,
            },
            FixedMember {
                name: "BoolNode",
                payload: Some(Scalar(ShapeScalar::Bool)),
            },
            FixedMember {
                name: "NumberNode",
                payload: Some(Named("FiniteDecimal", &[])),
            },
            FixedMember {
                name: "StringNode",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "ListNode",
                payload: Some(Named("List", &[Named("DataNode", &[])])),
            },
            FixedMember {
                name: "ObjectNode",
                payload: Some(Named(
                    "Dictionary",
                    &[Scalar(ShapeScalar::String), Named("DataNode", &[])],
                )),
            },
        ],
    },
    FixedShape {
        name: "SelectorStep",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "Wildcard",
                payload: None,
            },
            FixedMember {
                name: "Field",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "Indexed",
                payload: Some(Named(
                    "Pair",
                    &[Scalar(ShapeScalar::String), Named("Nat", &[])],
                )),
            },
        ],
    },
    FixedShape {
        name: "SelectorIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[FixedMember {
            name: "Invalid",
            payload: Some(Named("SelectorError", &[])),
        }],
    },
    FixedShape {
        name: "SelectionIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "Missing",
                payload: None,
            },
            FixedMember {
                name: "Ambiguous",
                payload: Some(Named("SelectionAmbiguity", &[])),
            },
        ],
    },
    FixedShape {
        name: "SchemaIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[FixedMember {
            name: "Mismatch",
            payload: Some(Named("SchemaDiagnostic", &[])),
        }],
    },
    FixedShape {
        name: "JsonIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "NonTerminatingNumber",
                payload: None,
            },
            FixedMember {
                name: "MalformedSyntax",
                payload: None,
            },
            FixedMember {
                name: "DuplicateKey",
                payload: None,
            },
            FixedMember {
                name: "UnsupportedValue",
                payload: None,
            },
        ],
    },
];
pub(super) fn role(name: &str) -> Option<u8> {
    Some(match name {
        "DataNode" => 18,
        "DataTree" => 19,
        "Json" => 36,
        "FiniteDecimal" => 20,
        "Selector" => 21,
        "SelectorStep" => 22,
        "SelectorError" => 23,
        "SelectionAmbiguity" => 24,
        "Codec" => 25,
        "TreeSchema" => 26,
        "ValidatedTree" => 27,
        "SchemaDiagnostic" => 28,
        "SelectorIssue" => 29,
        "SelectionIssue" => 30,
        "SchemaIssue" => 31,
        "JsonIssue" => 32,
        _ => return None,
    })
}
pub(super) fn fields(name: &str, args: &[Ty]) -> Option<Vec<(&'static str, Ty)>> {
    SEMANTIC_SHAPES
        .iter()
        .find(|shape| shape.name == name && shape.kind == ShapeKind::Record)
        .map(|shape| shape.fields(args))
}
pub(super) fn cases(name: &str) -> Option<Vec<(String, Option<Ty>)>> {
    SEMANTIC_SHAPES
        .iter()
        .find(|shape| shape.name == name && shape.kind == ShapeKind::Variant)
        .map(|shape| shape.cases(&[], None))
}

impl Checker<'_> {
    pub(super) fn tree_primitive(
        &mut self,
        name: &str,
        span: Span,
    ) -> Result<Option<Signature>, Diagnostic> {
        let n = |name| Ty::named(name, vec![]);
        let (parameters, result) = match name {
            "parse json" => (
                vec![("from".into(), Ty::String)],
                Ty::outcome(n("Json"), n("JsonIssue")),
            ),
            "render json" | "render canonical json" => {
                (vec![("value".into(), n("Json"))], Ty::String)
            }
            "finite decimal" => (
                vec![("value".into(), Ty::Number)],
                Ty::outcome(n("FiniteDecimal"), n("JsonIssue")),
            ),
            "compile selector" => (
                vec![("source".into(), Ty::String)],
                Ty::outcome(n("Selector"), n("SelectorIssue")),
            ),
            "select nodes" | "select one" => {
                let result = if name == "select nodes" {
                    Ty::list(n("DataNode"))
                } else {
                    Ty::outcome(Ty::option(n("DataNode")), n("SelectionIssue"))
                };
                (
                    vec![
                        ("in".into(), n("DataTree")),
                        ("using".into(), n("Selector")),
                    ],
                    result,
                )
            }
            "replace one" => (
                vec![
                    ("in".into(), n("DataTree")),
                    ("using".into(), n("Selector")),
                    ("with".into(), n("DataNode")),
                ],
                Ty::outcome(n("DataTree"), n("SelectionIssue")),
            ),
            "decode node" => {
                let value = self.solver.fresh(span)?;
                (
                    vec![
                        ("as".into(), Ty::named("Codec", vec![value.clone()])),
                        ("from".into(), n("DataNode")),
                    ],
                    Ty::outcome(value, n("SchemaIssue")),
                )
            }
            "validate tree" => (
                vec![
                    ("value".into(), n("DataTree")),
                    ("against".into(), n("TreeSchema")),
                ],
                Ty::outcome(n("ValidatedTree"), n("SchemaIssue")),
            ),
            _ => return Ok(None),
        };
        Ok(Some(Signature {
            origins: Default::default(),
            parameters,
            result,
            effects: 0,
            rigids: vec![],
            generic_names: vec![],
            constraints: vec![],
        }))
    }
}

pub(crate) fn parse_literal(
    literal: &ast::DeferredLiteral,
) -> Result<rava_format::Value, Diagnostic> {
    if literal.origin.text() != literal.value {
        return Err(document_diagnostics::internal(
            "JSON",
            "R059",
            "JSON body differs from retained source",
            literal.origin.span(),
        ));
    }
    rava_format::parse(&literal.value, true).map_err(|e| document_diagnostics::json(literal, e))
}
impl Checker<'_> {
    pub(super) fn json_literal(
        &mut self,
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let parsed = parse_literal(d)?;
        let bindings: BTreeMap<&str, &str> = d
            .bindings
            .iter()
            .map(|(name, resolved, _)| (name.as_str(), resolved.as_str()))
            .collect();
        let root = self.json_node(&parsed, d, ctx, &bindings)?;
        let mut result = self.internal_call(
            "_collection_64",
            vec![("root".into(), root)],
            Ty::named("Json", vec![]),
            0,
        );
        result.span = span;
        if let Some(expected) = expected {
            self.solver.unify(&result.ty, &expected, span)?;
        }
        Ok(result)
    }
    fn json_node(
        &mut self,
        v: &rava_format::Value,
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
        bindings: &BTreeMap<&str, &str>,
    ) -> Result<Expr, Diagnostic> {
        use rava_format::Value;
        let span = d.origin.span();
        let n = || Ty::named("DataNode", vec![]);
        let expr = |kind, ty| Expr {
            kind,
            ty,
            span,
            exits: local(),
        };
        let literal = |kind, ty| expr(Kind::Literal(kind), ty);
        let (case, payload) = match v {
            Value::Null => (0, None),
            Value::Bool(b) => (1, Some(literal(ast::ExprKind::Bool(*b), Ty::Bool))),
            Value::String(s) => (
                3,
                Some(literal(ast::ExprKind::String(s.clone()), Ty::String)),
            ),
            Value::Number(value) => {
                let text =
                    rava_format::number(value).map_err(|e| document_diagnostics::json(d, e))?;
                // The existing exact Number literal backend accepts decimal spelling.
                let negative = text.starts_with('-');
                let text = text.trim_start_matches('-').to_owned();
                let text = if text.contains('.') {
                    text
                } else if let Some((m, e)) = text.split_once('e') {
                    format!("{m}.0e{e}")
                } else {
                    format!("{text}.0")
                };
                let mut value = literal(ast::ExprKind::Number(text), Ty::Number);
                if negative {
                    value = expr(Kind::Unary(ast::Unary::Negate, Box::new(value)), Ty::Number);
                }
                (
                    2,
                    Some(self.internal_call(
                        "_json_decimal",
                        vec![("value".into(), value)],
                        Ty::named("FiniteDecimal", vec![]),
                        0,
                    )),
                )
            }
            Value::Array(values) => {
                let mut nodes = Vec::new();
                for v in values {
                    nodes.push(self.json_node(v, d, ctx, bindings)?);
                }
                (4, Some(expr(Kind::List(nodes), Ty::list(n()))))
            }
            Value::Object(entries) => {
                let mut pairs = Vec::new();
                for (key, v) in entries {
                    let key = literal(ast::ExprKind::String(key.clone()), Ty::String);
                    let value = self.json_node(v, d, ctx, bindings)?;
                    pairs.push(expr(
                        Kind::Pair(Box::new(key), Box::new(value)),
                        Ty::pair(Ty::String, n()),
                    ));
                }
                let list = expr(Kind::List(pairs), Ty::list(Ty::pair(Ty::String, n())));
                let dict = self.internal_call(
                    "_collection_2",
                    vec![("entries".into(), list)],
                    Ty::named("Dictionary", vec![Ty::String, n()]),
                    0,
                );
                (5, Some(dict))
            }
            Value::Hole(name, range) => {
                let span = d
                    .origin
                    .subspan(range.start + 2..range.end - 1)
                    .map_err(|_| {
                        document_diagnostics::internal(
                            "JSON",
                            "R060",
                            "invalid JSON hole origin",
                            span,
                        )
                    })?;
                let resolved = bindings
                    .get(name.as_str())
                    .copied()
                    .unwrap_or(name.as_str());
                let source = ast::Expr::new(ast::ExprKind::Name(resolved.into()), span);
                let mut value = self.expr(&source, ctx, None)?;
                let ty = self.solver.resolve_checked(&value.ty, span)?;
                match ty {
                    Ty::String => (3, Some(value)),
                    Ty::Bool => (1, Some(value)),
                    Ty::Int => {
                        value = self.internal_call(
                            "as number",
                            vec![("value".into(), value)],
                            Ty::Number,
                            0,
                        );
                        (
                            2,
                            Some(self.internal_call(
                                "_json_decimal",
                                vec![("value".into(), value)],
                                Ty::named("FiniteDecimal", vec![]),
                                0,
                            )),
                        )
                    }
                    Ty::Named(ref name, _) if name == "FiniteDecimal" => (2, Some(value)),
                    Ty::Named(ref name, _) if name == "Json" => {
                        return Ok(self.internal_call(
                            "_collection_65",
                            vec![("value".into(), value)],
                            n(),
                            0,
                        ));
                    }
                    _ => {
                        return Err(document_diagnostics::insertion(
                            self.presentation_context(),
                            "JSON",
                            "value",
                            &ty,
                            &["Json", "String", "Int", "Bool", "FiniteDecimal"],
                            span,
                        ));
                    }
                }
            }
        };
        Ok(expr(
            Kind::Construct {
                case,
                payload: payload.map(Box::new),
            },
            n(),
        ))
    }
}
