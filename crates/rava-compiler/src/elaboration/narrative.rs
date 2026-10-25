//! Declared rules and typed, pure callbacks for narrative data processing.
use super::*;
use RecipeDefinition::{Argument, Named, Scalar};
use checked_rows::headers::{CheckedMembersHeader, CheckedMembersSelector, CheckedNoun};
use rava_source::diagnostic::Reason;
use resolution_diagnostics::Candidate;
use types::{FixedMember, FixedShape, RecipeDefinition, ShapeKind, ShapeScalar};

pub(super) const SEMANTIC_SHAPES: &[FixedShape] = &[
    FixedShape {
        name: "Set",
        arity: 1,
        kind: ShapeKind::Record,
        private: true,
        members: &[FixedMember {
            name: "values",
            payload: Some(Named("List", &[Argument(0)])),
        }],
    },
    FixedShape {
        name: "Dictionary",
        arity: 2,
        kind: ShapeKind::Record,
        private: true,
        members: &[FixedMember {
            name: "entries",
            payload: Some(Named("List", &[Named("Pair", &[Argument(0), Argument(1)])])),
        }],
    },
    FixedShape {
        name: "Group",
        arity: 2,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "key",
                payload: Some(Argument(0)),
            },
            FixedMember {
                name: "items",
                payload: Some(Named("List", &[Argument(1)])),
            },
        ],
    },
    FixedShape {
        name: "Assessment",
        arity: 1,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "value",
                payload: Some(Argument(0)),
            },
            FixedMember {
                name: "concerns",
                payload: Some(Named("List", &[Named("Concern", &[])])),
            },
        ],
    },
    FixedShape {
        name: "RuleViolation",
        arity: 1,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "subject",
                payload: Some(Argument(0)),
            },
            FixedMember {
                name: "rule_name",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "rule_fingerprint",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "explanation",
                payload: Some(Named("Text", &[])),
            },
            FixedMember {
                name: "evidence",
                payload: Some(Named("RuleEvidence", &[])),
            },
        ],
    },
    FixedShape {
        name: "RuleEvidence",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "part",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "checked",
                payload: Some(Named("Nat", &[])),
            },
            FixedMember {
                name: "held",
                payload: Some(Named("Nat", &[])),
            },
            FixedMember {
                name: "needed",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "positions",
                payload: Some(Named("List", &[Named("Position", &[])])),
            },
        ],
    },
    FixedShape {
        name: "Concern",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "rule_name",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "rule_fingerprint",
                payload: Some(Scalar(ShapeScalar::String)),
            },
            FixedMember {
                name: "explanation",
                payload: Some(Named("Text", &[])),
            },
            FixedMember {
                name: "evidence",
                payload: Some(Named("RuleEvidence", &[])),
            },
        ],
    },
    FixedShape {
        name: "DuplicateKey",
        arity: 1,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "key",
            payload: Some(Argument(0)),
        }],
    },
];
pub(super) const VALIDATED_SHAPE: FixedShape = FixedShape {
    name: "$Validated:",
    arity: 1,
    kind: ShapeKind::Record,
    private: false,
    members: &[FixedMember {
        name: "value",
        payload: Some(Argument(0)),
    }],
};

#[derive(Clone, Debug)]
pub(super) struct RuleInfo {
    pub function: usize,
    /// The pure function that says what failed, called only when `must` or `should` fails.
    pub explanation: Option<usize>,
    /// The pure function that gives the same answer as a `RuleEvidence` value.
    pub evidence: Option<usize>,
    pub subject: Ty,
    pub declaration: ast::RuleDeclaration,
    pub predicate: ast::Expr,
    pub selector: Option<String>,
    pub members_phrase: Option<String>,
    pub policy: Option<String>,
    pub threshold: Option<String>,
    pub fingerprint: String,
    pub dependencies: Vec<String>,
}
struct RuleUse {
    function: usize,
    subject: Ty,
    name_span: Span,
    span: Span,
}
impl Checker<'_> {
    pub(super) fn rule_subject(&self, name: &str) -> Option<(&Ty, Span)> {
        self.rules
            .get(name)
            .map(|rule| (&rule.subject, rule.declaration.name_span))
            .or_else(|| {
                self.imported_headers
                    .rule(name)
                    .map(|rule| (&rule.subject, rule.original.name_span))
            })
    }
    fn rule_use(&self, name: &str) -> Option<RuleUse> {
        if let Some(rule) = self.rules.get(name) {
            return Some(RuleUse {
                function: rule.function,
                subject: rule.subject.clone(),
                name_span: rule.declaration.name_span,
                span: rule.declaration.span,
            });
        }
        let rule = self.imported_headers.rule(name)?;
        Some(RuleUse {
            function: rule.function?,
            subject: rule.subject.clone(),
            name_span: rule.original.name_span,
            span: rule.original.declaration_span,
        })
    }
}
pub(super) fn constructible_record(name: &str) -> bool {
    matches!(
        name,
        "Group"
            | "Assessment"
            | "Concern"
            | "RuleViolation"
            | "DuplicateKey"
            | "DataTree"
            | "Codec"
            | "TreeSchema"
            | "SchemaDiagnostic"
            | "SelectorError"
            | "SelectionAmbiguity"
    )
}
pub(super) fn private_carrier(ty: &Ty) -> bool {
    matches!(ty,Ty::Named(name,_) if matches!(name.as_str(),"Set"|"Dictionary"|"Selector"|"Json"))
}
pub(super) fn builtin_fields(name: &str, args: &[Ty]) -> Option<Vec<(&'static str, Ty)>> {
    if name.starts_with("$Validated:") {
        return Some(VALIDATED_SHAPE.fields(args));
    }
    SEMANTIC_SHAPES
        .iter()
        .find(|shape| shape.name == name)
        .map(|shape| shape.fields(args))
        .or_else(|| tree::fields(name, args))
}

fn bound_name(bound: ast::CountBound) -> &'static str {
    match bound {
        ast::CountBound::AtLeast => "ge",
        ast::CountBound::AtMost => "le",
        ast::CountBound::Exactly => "eq",
        ast::CountBound::MoreThan => "gt",
        ast::CountBound::FewerThan => "lt",
    }
}
fn literal(kind: ast::ExprKind, ty: Ty, span: Span) -> Expr {
    Expr {
        kind: Kind::Literal(kind),
        ty,
        span,
        exits: local(),
    }
}

impl Checker<'_> {
    pub(super) fn internal_call(
        &self,
        name: &str,
        arguments: Vec<(String, Expr)>,
        result: Ty,
        effects: u16,
    ) -> Expr {
        let span = arguments
            .first()
            .expect("internal operation has an argument")
            .1
            .span;
        let exits = arguments
            .iter()
            .fold(local(), |flow, (_, e)| sequence(&flow, &e.exits));
        let signature = Signature {
            origins: Default::default(),
            parameters: arguments
                .iter()
                .map(|(n, e)| (n.clone(), e.ty.clone()))
                .collect(),
            result: result.clone(),
            effects,
            rigids: vec![],
            generic_names: vec![],
            constraints: vec![],
        };
        Expr {
            kind: Kind::Call {
                target: Target::Primitive(name.into(), signature),
                arguments,
            },
            ty: result,
            span,
            exits,
        }
    }
    pub(super) fn authored_rule_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.standard_intrinsics
            .linked_symbols
            .as_ref()
            .and_then(|symbols| symbols.key(name))
            .or_else(|| {
                self.standard_intrinsics
                    .declarations
                    .get(name)
                    .map(|origin| &origin.key)
            })
            .filter(|key| key.kind == rava_source::identity::SymbolKind::Rule)
            .and_then(|key| key.name.first())
            .map_or_else(|| name.rsplit('.').next().unwrap_or(name), String::as_str)
    }
    fn rule_key(&self, name: &str) -> String {
        self.module
            .domain
            .as_ref()
            .and_then(|domain| name.strip_prefix(&(domain.clone() + ".")))
            .unwrap_or(name)
            .into()
    }
    pub(super) fn register_rules(&mut self) -> Result<(), Diagnostic> {
        let module = self.module.checking()?;
        let mut nouns = BTreeMap::<(rava_source::FileId, String), CheckedNoun>::new();
        for noun in &module.nouns {
            let result = self.transaction(|c| {
                if let Some(previous) = nouns.get(&(noun.span.file(), noun.name.clone())) {
                    return Err(type_diagnostics::duplicate(
                        c.presentation_context(),
                        &noun.name,
                        "noun",
                        noun.name_span,
                        Some(previous.name_span),
                        "E_VOCABULARY",
                        "R033",
                    ));
                }
                let ty = c.resolve_type(&noun.ty, &BTreeMap::new())?;
                if !matches!(&ty,Ty::Named(name,_) if c.declarations.contains_key(name) || c.imported_headers.nominal(name).is_some()) {
                    return Err(narrative_diagnostics::nominal(
                        c.presentation_context(),
                        &noun.name,
                        "noun",
                        &ty,
                        noun.name_span,
                    ));
                }
                c.name_origin(
                    &noun.name,
                    "noun",
                    noun.name_span,
                    Some(noun.name_span),
                    true,
                )?;
                nouns.insert(
                    (noun.span.file(), noun.name.clone()),
                    CheckedNoun {
                        subject: ty,
                        name_span: noun.name_span,
                        declaration_span: noun.span,
                    },
                );
                Ok(())
            });
            if let Err(error) = result {
                self.report(error.clone())?;
                self.invalid_vocabulary
                    .insert((noun.span.file(), "noun".into(), noun.name.clone()), error);
            }
        }
        let mut members = BTreeMap::<(rava_source::FileId, String), CheckedMembersHeader>::new();
        for declaration in &module.members {
            let result = self.transaction(|c| {
            if let Some(previous) =
                members.get(&(declaration.span.file(), declaration.name.clone()))
            {
                return Err(type_diagnostics::duplicate(c.presentation_context(),
                    &declaration.name,
                    "members phrase",
                    declaration.name_span,
                    Some(previous.name_span),
                    "E_VOCABULARY",
                    "R033",
                ));
            }
            let ty = c.resolve_type(&declaration.ty, &BTreeMap::new())?;
            let selector = match &declaration.selector {
                ast::MembersSelector::Field(name) => {
                    let ordinary_record = match &ty {
                        Ty::Named(owner, _) => match c.declarations.get(owner) {
                            Some(Declaration::Record(record)) => record.closed_span.is_none(),
                            Some(Declaration::Variant(_)) => false,
                            None => c.imported_headers.nominal(owner).is_some_and(|imported|
                                imported.concept.representation == concepts::Representation::Ordinary &&
                                matches!(imported.concept.members, concepts::CheckedMembers::Record(_))),
                        },
                        _ => false,
                    };
                    if !ordinary_record {
                        return Err(narrative_diagnostics::field_selector(c.presentation_context(), name,
                            &ty, "an ordinary record", declaration.selector_span));
                    }
                    c.source_field_access(&ty, name, declaration.selector_span)?;
                    let fields = c.source_fields(&ty, declaration.selector_span)?;
                    let (_, collection, origin) = fields.iter().find(|(field, _, _)| field == name)
                        .ok_or_else(|| c.field_problem(Reason::UnknownField, &ty, name,
                            declaration.selector_span, &fields, &[]))?;
                    let collection = c.solver.resolve_checked(collection, declaration.selector_span)?;
                    if !matches!(&collection, Ty::Named(name, _) if name == "List" || name == "Set") {
                        return Err(narrative_diagnostics::field_selector(c.presentation_context(), name,
                            &collection, "a List or Set field", declaration.selector_span));
                    }
                    c.solver.determined(&collection, declaration.selector_span)?;
                    c.name_origin(name, "field", declaration.selector_span, Some(*origin), false)?;
                    CheckedMembersSelector::Field { name: name.clone(), collection }
                }
                ast::MembersSelector::Function(function) => {
                    if !matches!(&ty, Ty::Named(name, _) if c.declarations.contains_key(name) || c.imported_headers.nominal(name).is_some()) {
                        return Err(narrative_diagnostics::nominal(c.presentation_context(),
                            &declaration.name, "members phrase", &ty, declaration.name_span));
                    }
            let index = c
                .names
                .get(function)
                .copied()
                .ok_or_else(|| {
                    c.name_problem(Reason::UnknownSelector, "E_VOCABULARY", function, declaration.selector_span,
                        c.names.iter().filter_map(|(name, index)| {
                            let signature = c.checked_signature(*index).ok()?;
                            (signature.effects == 0 && signature.parameters.len() == 1 && signature.parameters[0].1 == ty && matches!(&signature.result, Ty::Named(name, _) if name == "List" || name == "Set")).then(|| Candidate::signature(name, signature, c.callable_location(*index)))
                        }))
                })?;
            let (sig, _) = c.instantiate_signature(index, declaration.span)?;
            if sig.effects != 0 || sig.parameters.len() != 1 {
                return Err(narrative_diagnostics::selector(c.presentation_context(),
                    function,
                    &sig,
                    declaration.selector_span,
                    c.callable_location(index).unwrap_or(declaration.span),
                    false,
                ));
            }
            c.solver
                .unify(&ty, &sig.parameters[0].1, declaration.span)?;
            let result = c.solver.resolve_checked(&sig.result, declaration.span)?;
            if !matches!(&result,Ty::Named(name,_) if matches!(name.as_str(),"List"|"Set")) {
                return Err(narrative_diagnostics::selector(c.presentation_context(),
                    function,
                    &Signature {
                        result: result.clone(),
                        ..sig.clone()
                    },
                    declaration.selector_span,
                    sig.origins.result.unwrap_or(declaration.span),
                    true,
                ));
            }
            c.solver.determined(&result, declaration.span)?;
            c.name_origin(function, "function", declaration.selector_span,
                Some(c.callable_location(index).unwrap_or(declaration.span)), false)?;
            CheckedMembersSelector::Function { function: index, signature: Signature { result, ..sig } }
                }
            };
            c.name_origin(&declaration.name, "members", declaration.name_span,
                Some(declaration.name_span), true)?;
            members.insert(
                (declaration.span.file(), declaration.name.clone()),
                CheckedMembersHeader {
                    subject: ty,
                    selector,
                    name_span: declaration.name_span,
                    declaration_span: declaration.span,
                },
            );
                Ok(())
            });
            if let Err(error) = result {
                self.report(error.clone())?;
                self.invalid_vocabulary.insert(
                    (
                        declaration.span.file(),
                        "members phrase".into(),
                        declaration.name.clone(),
                    ),
                    error,
                );
            }
        }
        for declaration in &module.rules {
            let result = self.transaction(|c| {
                if let Some(previous) = c.rules.get(&declaration.name) {
                    return Err(type_diagnostics::duplicate(
                        c.presentation_context(),
                        &declaration.name,
                        "rule",
                        declaration.name_span,
                        Some(previous.declaration.name_span),
                        "E_VOCABULARY",
                        "R031",
                    ));
                }
                let mut selector = None;
                let mut members_phrase = None;
                let mut policy = None;
                let mut threshold = None;
                let (subject, predicate) = match &declaration.body {
                    ast::RuleBody::Predicate {
                        subject,
                        expression,
                    } => (
                        c.resolve_type(subject, &BTreeMap::new())?,
                        expression.clone(),
                    ),
                    ast::RuleBody::Sentence {
                        mode,
                        members: written,
                        members_span,
                    } => {
                        let authored = c.authored_rule_name(&declaration.name).to_owned();
                        let words: Vec<_> = authored.split_whitespace().collect();
                        if words.len() < 2 {
                            return Err(narrative_diagnostics::sentence_name(
                                &authored,
                                declaration.name_span,
                            ));
                        }
                        let CheckedNoun {
                            subject,
                            name_span: noun_span,
                            ..
                        } = nouns
                            .get(&(declaration.span.file(), words[words.len() - 1].to_string()))
                            .cloned()
                            .ok_or_else(|| {
                                let name = words[words.len() - 1];
                                let at = c
                                .module
                                .tokens
                                .iter()
                                .rev()
                                .find(|t| {
                                    t.span.file() == declaration.name_span.file()
                                        && t.span.revision() == declaration.name_span.revision()
                                        && t.span.range().start
                                            >= declaration.name_span.range().start
                                        && t.span.range().end <= declaration.name_span.range().end
                                        && matches!(&t.kind, ast::Kind::Word(word) if word == name)
                                })
                                .map(|t| t.span)
                                .unwrap_or(declaration.name_span);
                                c.name_problem(
                                    Reason::UnknownNoun,
                                    "E_VOCABULARY",
                                    name,
                                    at,
                                    nouns
                                        .iter()
                                        .filter(|((file, _), _)| *file == declaration.span.file())
                                        .map(|((_, name), noun)| {
                                            Candidate::value(
                                                name,
                                                Some(&noun.subject),
                                                Some(noun.name_span),
                                            )
                                        }),
                                )
                            })?;
                        c.name_origin(
                            words[words.len() - 1],
                            "noun",
                            declaration.span,
                            Some(noun_span),
                            false,
                        )?;
                        // The object is a members phrase, or a rule's name followed by one,
                        // and the longest members phrase that ends it is the phrase.
                        let file = declaration.span.file();
                        let rule_names: BTreeMap<String, String> = module
                            .rules
                            .iter()
                            .filter(|rule| rule.span.file() == file)
                            .map(|rule| (c.authored_rule_name(&rule.name).to_owned(), rule.name.clone()))
                            .collect();
                        let pieces: Vec<&str> = written.split_whitespace().collect();
                        let split = (1..pieces.len()).find_map(|cut| {
                            let rest = pieces[cut..].join(" ");
                            let qualifier = pieces[..cut].join(" ");
                            if members.contains_key(&(file, rest.clone())) {
                                rule_names.get(&qualifier).map(|name| (name.clone(), rest))
                            } else {
                                None
                            }
                        });
                        let whole = members.contains_key(&(file, written.clone()));
                        if whole && let Some((qualifier, rest)) = &split {
                            let qualifier = c.authored_rule_name(qualifier);
                            return Err(crate::issue(
                                "E_VOCABULARY",
                                "R035",
                                format!("`{written}` can be read two ways: as the members phrase `{written}`, or as `{rest}` qualified by the rule `{qualifier}`."),
                                *members_span,
                            ));
                        }
                        let (qualifier, phrase) = match split.filter(|_| !whole) {
                            Some((qualifier, rest)) => (Some(qualifier), rest),
                            None => (None, written.clone()),
                        };
                        members_phrase = Some(phrase.clone());
                        let phrase = &phrase;
                        let CheckedMembersHeader {
                            subject: member_subject,
                            selector: member_selector,
                            name_span: member_span,
                            ..
                        } = members
                            .get(&(declaration.span.file(), phrase.clone()))
                            .ok_or_else(|| {
                                c.name_problem(
                                    Reason::UnknownMembers,
                                    "E_VOCABULARY",
                                    phrase,
                                    *members_span,
                                    members
                                        .iter()
                                        .filter(|((file, _), member)| {
                                            *file == declaration.span.file()
                                                && member.subject == subject
                                        })
                                        .map(|((_, name), member)| {
                                            Candidate::value(
                                                name,
                                                Some(&member.subject),
                                                Some(member.name_span),
                                            )
                                        }),
                                )
                            })?;
                        c.name_origin(
                            phrase,
                            "members",
                            declaration.span,
                            Some(*member_span),
                            false,
                        )?;
                        c.solver.unify(&subject, member_subject, declaration.span)?;
                        let needs_qualifier = |form: &str| {
                            crate::issue(
                                "E_VOCABULARY",
                                "R034",
                                format!("`{form}` needs a rule before the members phrase, as in `{form} verified {phrase}`."),
                                *members_span,
                            )
                        };
                        let (quantity, shown) = match mode {
                            ast::QuantifierMode::Count(bound, count) => {
                                let ast::ExprKind::Integer(raw) = &count.kind else {
                                    return Err(narrative_diagnostics::sentence_threshold(count.span));
                                };
                                (ast::QuantifierMode::Count(*bound, count.clone()), raw.clone())
                            }
                            ast::QuantifierMode::Percent(bound, raw, span) => {
                                if qualifier.is_none() {
                                    return Err(needs_qualifier(&format!("{raw}%")));
                                }
                                (
                                    ast::QuantifierMode::Percent(*bound, raw.clone(), *span),
                                    format!("{raw}%"),
                                )
                            }
                            ast::QuantifierMode::All => {
                                if qualifier.is_none() {
                                    return Err(needs_qualifier("only"));
                                }
                                (ast::QuantifierMode::All, "only".into())
                            }
                            ast::QuantifierMode::None if qualifier.is_some() => {
                                (ast::QuantifierMode::None, "no".into())
                            }
                            ast::QuantifierMode::None => (
                                ast::QuantifierMode::Count(
                                    ast::CountBound::Exactly,
                                    ast::Expr::new(ast::ExprKind::Integer("0".into()), *members_span),
                                ),
                                "no".into(),
                            ),
                            _ => return Err(narrative_diagnostics::sentence_threshold(*members_span)),
                        };
                        let subject_value = ast::Expr::new(ast::ExprKind::Name("it".into()), declaration.span);
                        let input = match member_selector {
                            CheckedMembersSelector::Function { function: index, signature: sig } => {
                                let function_name = c.callable_name(*index).ok_or_else(||
                                    interface_concepts::reference_failure("members selector",
                                        "A checked members selector needs its receiving callable name.", declaration.span))?.to_owned();
                                selector = Some(function_name.clone());
                                ast::Expr::new(ast::ExprKind::Call {
                                    name: function_name, name_span: Box::new(declaration.span),
                                    arguments: vec![ast::Argument { label: sig.parameters[0].0.clone(),
                                        span: declaration.span, value: subject_value }],
                                }, declaration.span)
                            }
                            CheckedMembersSelector::Field { name, .. } => {
                                selector = Some(format!("field {name}"));
                                ast::Expr::new(ast::ExprKind::Projection(Box::new(ast::ProjectionExpr {
                                    value: subject_value, field: name.clone(), field_span: declaration.span,
                                })), declaration.span)
                            }
                        };
                        let counting = if c.solver.outer_name(member_selector.collection()) == Some("Set") {
                            "distinct values"
                        } else {
                            "occurrences"
                        };
                        policy = Some(match &qualifier {
                            Some(rule) => format!("{counting} qualified by {}", c.authored_rule_name(rule)),
                            None => counting.into(),
                        });
                        threshold = Some(shown);
                        let predicate = match &qualifier {
                            Some(rule) => ast::Expr::new(
                                ast::ExprKind::Narrative(Box::new(ast::NarrativeExpr::Check {
                                    value: ast::Expr::new(
                                        ast::ExprKind::Name("_member".into()),
                                        *members_span,
                                    ),
                                    rule: rule.clone(),
                                    rule_span: *members_span,
                                    mode: ast::RuleMode::Test,
                                })),
                                *members_span,
                            ),
                            None => ast::Expr::new(ast::ExprKind::Bool(true), declaration.span),
                        };
                        let quantified = ast::NarrativeExpr::Quantifier(ast::QuantifierExpr {
                            mode: quantity,
                            input,
                            binding: ("_member".into(), declaration.span),
                            predicate,
                        });
                        (
                            subject,
                            ast::Expr::new(
                                ast::ExprKind::Narrative(Box::new(quantified)),
                                declaration.span,
                            ),
                        )
                    }
                };
                if c.functions.len() >= MAX_SPECIALIZATIONS {
                    return Err(type_diagnostics::limit(
                        "function and callback declarations",
                        MAX_SPECIALIZATIONS,
                        c.functions.len() + 1,
                        "R031",
                        declaration.span,
                    ));
                }
                let index = c.functions.len();
                c.functions.push(None);
                c.signatures.push(Ok(Signature {
                    origins: Default::default(),
                    parameters: vec![("value".into(), subject.clone())],
                    result: Ty::Bool,
                    effects: 0,
                    rigids: vec![],
                    generic_names: vec![],
                    constraints: vec![],
                }));
                let explanation = c.functions.len();
                c.functions.push(None);
                c.signatures.push(Ok(Signature {
                    origins: Default::default(),
                    parameters: vec![("value".into(), subject.clone())],
                    result: Ty::String,
                    effects: 0,
                    rigids: vec![],
                    generic_names: vec![],
                    constraints: vec![],
                }));
                let evidence = c.functions.len();
                c.functions.push(None);
                c.signatures.push(Ok(Signature {
                    origins: Default::default(),
                    parameters: vec![("value".into(), subject.clone())],
                    result: Ty::named("RuleEvidence", vec![]),
                    effects: 0,
                    rigids: vec![],
                    generic_names: vec![],
                    constraints: vec![],
                }));
                c.rules.insert(
                    declaration.name.clone(),
                    RuleInfo {
                        function: index,
                        explanation: Some(explanation),
                        evidence: Some(evidence),
                        subject,
                        declaration: declaration.clone(),
                        predicate,
                        selector,
                        members_phrase,
                        policy,
                        threshold,
                        fingerprint: String::new(),
                        dependencies: vec![],
                    },
                );
                Ok(())
            });
            if let Err(error) = result {
                self.report(error.clone())?;
                self.invalid_vocabulary.insert(
                    (
                        declaration.span.file(),
                        "rule".into(),
                        declaration.name.clone(),
                    ),
                    error,
                );
            }
        }
        self.checked_headers.nouns = nouns;
        self.checked_headers.members = members;
        Ok(())
    }
    pub(super) fn check_rules(&mut self) -> Result<(), Diagnostic> {
        for (name, rule) in self.rules.clone() {
            if self.invalid_vocabulary.contains_key(&(
                rule.declaration.span.file(),
                "rule".into(),
                name.clone(),
            )) {
                continue;
            }
            let result = self.transaction(|c| {
                c.valid_type_dependency(&rule.subject)?;
                let sig = c.checked_signature(rule.function)?.clone();
                let binding =
                    c.binding("_rule_subject", rule.subject.clone(), rule.declaration.span);
                let mut ctx = Context {
                    source_origin: c.callable_origin(
                        &name,
                        rava_source::identity::SymbolKind::Rule,
                        &[],
                        rule.declaration.span,
                    )?,
                    depth: 1,
                    binding_depths: BTreeMap::new(),
                    producing: None,
                    return_expectation: None,
                    bindings: c
                        .globals
                        .clone()
                        .into_iter()
                        .chain([("it".into(), binding.clone())])
                        .collect(),
                    locals: BTreeSet::new(),
                    used: BTreeSet::new(),
                    generic_names: BTreeMap::new(),
                    rigids: vec![],
                    result: Ty::Bool,
                    effects: 0,
                    in_guard: true,
                    effects_origin: Some(rule.declaration.name_span),
                    pure_context: Some({
                        let p = c.presentation(rule.declaration.name_span, &[], &[&name])?;
                        p.text(format_args!("rule `{}`", p.name(&name)?))?
                    }),
                    yield_target: None,
                    control_origins: BTreeMap::new(),
                    repeats: vec![],
                    fors: vec![],
                };
                let purpose = diagnostics::ExpectationReason::RulePredicate {
                    name: name.clone(),
                    subject: rule.subject.clone(),
                };
                let purpose_fact = purpose
                    .presented_fact(c.presentation_context(), rule.declaration.name_span)?
                    .expect("rule context");
                let requirement_start = c.requirements.len();
                let body = c
                    .expr_expected(
                        &rule.predicate,
                        &mut ctx,
                        diagnostics::Expectation {
                            ty: Ty::Bool,
                            reason: purpose.clone(),
                            origin: Some(rule.declaration.name_span),
                        },
                    )
                    .map_err(|mut d| {
                        narrative_diagnostics::context(
                            c.presentation_context(),
                            &mut d,
                            purpose_fact.clone(),
                            rule.declaration.name_span,
                        )
                        .unwrap_or_else(|error| {
                            d = error;
                        });
                        d
                    })?;
                for requirement in &mut c.requirements[requirement_start..] {
                    requirement
                        .context
                        .get_or_insert((purpose_fact.clone(), rule.declaration.name_span));
                }
                let source_origin = ctx.source_origin.clone();
                c.functions[rule.function] = Some(Function {
                    source_origin: ctx.source_origin,
                    name: format!("rule {name}"),
                    span: rule.declaration.span,
                    signature: sig,
                    parameters: vec![Parameter {
                        label: "value".into(),
                        binding,
                    }],
                    captures: vec![],
                    body: vec![Statement::Return(body)],
                    lambda: true,
                });
                if let Some(index) = rule.explanation {
                    // The explanation reads the same subject through its own parameter.
                    let subject =
                        c.binding("_rule_subject", rule.subject.clone(), rule.declaration.span);
                    ctx.bindings.insert("it".into(), subject.clone());
                    // A derivation of the rule's own declaration, distinct from its body.
                    ctx.source_origin =
                        c.derived_origin(&source_origin.clone(), false, rule.declaration.span)?;
                    ctx.result = Ty::String;
                    let explained = c.rule_explanation(&name, &rule, &mut ctx)?;
                    let sig = c.checked_signature(index)?.clone();
                    c.functions[index] = Some(Function {
                        source_origin: ctx.source_origin,
                        name: format!("rule {name} explanation"),
                        span: rule.declaration.span,
                        signature: sig,
                        parameters: vec![Parameter {
                            label: "value".into(),
                            binding: subject,
                        }],
                        captures: vec![],
                        body: vec![Statement::Return(explained)],
                        lambda: true,
                    });
                }
                if let Some(index) = rule.evidence {
                    let subject =
                        c.binding("_rule_subject", rule.subject.clone(), rule.declaration.span);
                    ctx.bindings.insert("it".into(), subject.clone());
                    ctx.source_origin =
                        c.derived_origin(&source_origin, false, rule.declaration.span)?;
                    ctx.result = Ty::named("RuleEvidence", vec![]);
                    let evidence = c.rule_evidence(&rule, &mut ctx)?;
                    let sig = c.checked_signature(index)?.clone();
                    c.functions[index] = Some(Function {
                        source_origin: ctx.source_origin,
                        name: format!("rule {name} evidence"),
                        span: rule.declaration.span,
                        signature: sig,
                        parameters: vec![Parameter {
                            label: "value".into(),
                            binding: subject,
                        }],
                        captures: vec![],
                        body: vec![Statement::Return(evidence)],
                        lambda: true,
                    });
                }
                Ok(())
            });
            if let Err(error) = result {
                self.report(error.clone())?;
                self.invalid_vocabulary.insert(
                    (rule.declaration.span.file(), "rule".into(), name.clone()),
                    error,
                );
            }
        }
        Ok(())
    }
    fn callback(
        &mut self,
        expression: &ast::Expr,
        parameters: Vec<(String, (String, Span), Ty)>,
        ctx: &mut Context,
        expected: Option<Ty>,
        purpose: diagnostics::ExpectationReason,
        origin: Span,
    ) -> Result<Expr, Diagnostic> {
        if self.functions.len() >= MAX_SPECIALIZATIONS {
            return Err(type_diagnostics::limit(
                "function and callback declarations",
                MAX_SPECIALIZATIONS,
                self.functions.len() + 1,
                "R043",
                expression.span,
            ));
        }
        let result = expected
            .clone()
            .unwrap_or(self.solver.fresh(expression.span)?);
        let sig = Signature {
            origins: Default::default(),
            parameters: parameters
                .iter()
                .map(|(l, _, t)| (l.clone(), t.clone()))
                .collect(),
            result: result.clone(),
            effects: 0,
            rigids: ctx.rigids.clone(),
            generic_names: ctx
                .rigids
                .iter()
                .filter_map(|id| {
                    ctx.generic_names.iter().find_map(|(name, ty)| {
                        if ty == &self.rigid(*id) {
                            Some(name.clone())
                        } else {
                            None
                        }
                    })
                })
                .collect(),
            constraints: vec![],
        };
        let index = self.functions.len();
        self.functions.push(None);
        self.signatures.push(Ok(sig.clone()));
        let mut inner = ctx.clone();
        inner.source_origin = self.derived_origin(&ctx.source_origin, false, expression.span)?;
        inner.depth += 1;
        inner.bindings.remove("it");
        inner.locals.clear();
        inner.used.clear();
        inner.result = result.clone();
        inner.return_expectation = Some(diagnostics::Expectation {
            ty: result,
            reason: purpose.clone(),
            origin: Some(origin),
        });
        inner.effects = 0;
        inner.effects_origin = Some(origin);
        inner.pure_context = Some(purpose.presented_name(self.presentation_context(), origin)?);
        inner.in_guard = true;
        inner.yield_target = None;
        inner.control_origins.clear();
        inner.repeats.clear();
        inner.fors.clear();
        let outer: Vec<_> = inner.bindings.values().cloned().collect();
        let mut params = Vec::new();
        for (label, (name, span), ty) in parameters {
            if !inner.locals.insert(name.clone()) {
                return Err(type_diagnostics::duplicate(
                    self.presentation_context(),
                    &name,
                    "callback row",
                    span,
                    inner.bindings.get(&name).map(|b| b.span),
                    "E_SCOPE",
                    "R039",
                ));
            }
            let binding = self.binding(&name, ty, span);
            inner.insert_binding(name, binding.clone());
            if params.is_empty() {
                inner.insert_binding("it".into(), binding.clone());
            }
            params.push(Parameter { label, binding });
        }
        let purpose_fact = purpose.presented_fact(self.presentation_context(), origin)?;
        let requirement_start = self.requirements.len();
        let body = if let Some(ty) = expected {
            self.expr_expected(
                expression,
                &mut inner,
                diagnostics::Expectation {
                    ty,
                    reason: purpose.clone(),
                    origin: Some(origin),
                },
            )
        } else {
            self.expr(expression, &mut inner, None)
        }
        .map_err(|mut d| {
            if let Some(fact) = purpose_fact.clone()
                && let Err(error) = narrative_diagnostics::context(
                    self.presentation_context(),
                    &mut d,
                    fact,
                    origin,
                )
            {
                d = error;
            }
            d
        })?;
        if let Some(fact) = purpose_fact {
            for requirement in &mut self.requirements[requirement_start..] {
                requirement.context.get_or_insert((fact.clone(), origin));
            }
        }
        self.solver.unify(&sig.result, &body.ty, expression.span)?;
        let mut seen = BTreeSet::new();
        let captures: Vec<_> = outer
            .into_iter()
            .filter(|b| inner.used.contains(&b.id) && seen.insert(b.id))
            .collect();
        for binding in &captures {
            ctx.used.insert(binding.id);
        }
        self.functions[index] = Some(Function {
            source_origin: inner.source_origin,
            name: "collection callback".into(),
            span: expression.span,
            signature: sig.clone(),
            parameters: params,
            captures: captures.clone(),
            body: vec![Statement::Return(body)],
            lambda: true,
        });
        Ok(Expr {
            ty: Ty::Function(sig.parameters, Box::new(sig.result), 0),
            kind: Kind::Function {
                target: Target::Named(index, ctx.rigids.iter().map(|i| self.rigid(*i)).collect()),
                captures,
            },
            span: expression.span,
            exits: local(),
        })
    }
    fn list_input(
        &mut self,
        value: &Expr,
        allow_set: bool,
        span: Span,
    ) -> Result<(Ty, bool), Diagnostic> {
        let ty = self.solver.resolve_checked(&value.ty, span)?;
        match ty {
            Ty::Named(name, args) if name == "List" => Ok((args[0].clone(), false)),
            Ty::Named(name, args) if allow_set && name == "Set" => Ok((args[0].clone(), true)),
            Ty::Var(_) => {
                let element = self.solver.fresh(span)?;
                self.solver
                    .unify(&value.ty, &Ty::list(element.clone()), span)?;
                Ok((element, false))
            }
            _ => Err(narrative_diagnostics::input(
                self.presentation_context(),
                &ty,
                allow_set,
                span,
            )),
        }
    }
    fn collection_kernel(&self, code: u32, arguments: Vec<(String, Expr)>, result: Ty) -> Expr {
        self.internal_call(&format!("_collection_{code}"), arguments, result, 0)
    }
    pub(super) fn narrative_expr(
        &mut self,
        value: &ast::NarrativeExpr,
        ctx: &mut Context,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        use ast::NarrativeExpr::*;
        let mut result = match value {
            Text(text) => self.internal_call(
                "_literal_text",
                vec![(
                    "content".into(),
                    literal(ast::ExprKind::String(text.clone()), Ty::String, span),
                )],
                Ty::named("Text", vec![]),
                0,
            ),
            Set { element, values } => {
                let element = self.resolve_type(element, &ctx.generic_names)?;
                self.require(element.clone(), Requirement::Equality, span);
                let values = self.expr(values, ctx, Some(Ty::list(element.clone())))?;
                self.collection_kernel(
                    1,
                    vec![("in".into(), values)],
                    Ty::named("Set", vec![element]),
                )
            }
            Dictionary {
                key,
                value,
                entries,
            } => {
                let key = self.resolve_type(key, &ctx.generic_names)?;
                let value = self.resolve_type(value, &ctx.generic_names)?;
                self.require(key.clone(), Requirement::Equality, span);
                let pair = Ty::pair(key.clone(), value.clone());
                let mut items = Vec::new();
                let mut flow = local();
                for (k, v) in entries {
                    let k = self.expr(k, ctx, Some(key.clone()))?;
                    let v = self.expr(v, ctx, Some(value.clone()))?;
                    let exits = sequence(&k.exits, &v.exits);
                    flow = sequence(&flow, &exits);
                    items.push(Expr {
                        kind: Kind::Pair(Box::new(k), Box::new(v)),
                        ty: pair.clone(),
                        span,
                        exits,
                    });
                }
                let list = Expr {
                    kind: Kind::List(items),
                    ty: Ty::list(pair),
                    span,
                    exits: flow,
                };
                self.collection_kernel(
                    2,
                    vec![("in".into(), list)],
                    Ty::named("Dictionary", vec![key, value]),
                )
            }
            Check {
                value,
                rule,
                rule_span,
                mode,
            } => {
                let key = self.rule_key(rule);
                if let Some(error) =
                    self.invalid_vocabulary
                        .get(&(span.file(), "rule".into(), key.clone()))
                {
                    return Err(error.clone());
                }
                let info = self.rule_use(&key).ok_or_else(|| {
                    self.name_problem(
                        Reason::UnknownRule,
                        "E_VOCABULARY",
                        rule,
                        *rule_span,
                        self.rules.iter().map(|(name, info)| {
                            Candidate::value(
                                name,
                                Some(&info.subject),
                                Some(info.declaration.name_span),
                            )
                        }),
                    )
                })?;
                self.name_origin(rule, "rule", *rule_span, Some(info.span), false)?;
                let value = self.expr_expected(
                    value,
                    ctx,
                    diagnostics::Expectation {
                        ty: info.subject.clone(),
                        reason: diagnostics::ExpectationReason::RuleSubject {
                            name: rule.clone(),
                            subject: info.subject.clone(),
                        },
                        origin: Some(info.name_span),
                    },
                )?;
                if *mode == ast::RuleMode::Test {
                    Expr {
                        exits: value.exits.clone(),
                        kind: Kind::Call {
                            target: Target::Named(info.function, vec![]),
                            arguments: vec![("value".into(), value)],
                        },
                        ty: Ty::Bool,
                        span,
                    }
                } else {
                    let predicate = Expr {
                        ty: Ty::Function(
                            vec![("value".into(), info.subject.clone())],
                            Box::new(Ty::Bool),
                            0,
                        ),
                        kind: Kind::Function {
                            target: Target::Named(info.function, vec![]),
                            captures: vec![],
                        },
                        span,
                        exits: local(),
                    };
                    let result = if *mode == ast::RuleMode::Must {
                        Ty::outcome(
                            Ty::named(&format!("$Validated:{key}"), vec![info.subject.clone()]),
                            Ty::named("RuleViolation", vec![info.subject]),
                        )
                    } else {
                        Ty::named("Assessment", vec![info.subject])
                    };
                    self.internal_call(
                        &format!(
                            "_rule_{}:{key}",
                            if *mode == ast::RuleMode::Must {
                                "must"
                            } else {
                                "should"
                            }
                        ),
                        vec![("value".into(), value), ("predicate".into(), predicate)],
                        result,
                        0,
                    )
                }
            }
            Quantifier(q) => {
                let mut args = Vec::new();
                let mut counted = false;
                let mode = match &q.mode {
                    ast::QuantifierMode::Count(bound, count) => {
                        let count = self.expr_expected(
                            count,
                            ctx,
                            diagnostics::Expectation {
                                ty: Ty::named("Nat", vec![]),
                                reason: diagnostics::ExpectationReason::QuantifierCount(
                                    bound_phrase(*bound).into(),
                                ),
                                origin: Some(count.span),
                            },
                        )?;
                        args.push(("threshold".into(), count));
                        counted = true;
                        format!("count_{}", bound_name(*bound))
                    }
                    ast::QuantifierMode::Percent(bound, raw, threshold_span) => {
                        let raw = if raw.contains('.') {
                            raw.clone()
                        } else {
                            format!("{raw}.0")
                        };
                        let (n, d) = crate::decimal_parts(&raw, span)?;
                        let n = num_bigint::BigInt::parse_bytes(n.as_bytes(), 10)
                            .expect("numeric token");
                        let d = num_bigint::BigInt::parse_bytes(d.as_bytes(), 10)
                            .expect("numeric token");
                        if n > 100 * d {
                            return Err(narrative_diagnostics::percentage(&raw, *threshold_span));
                        }
                        args.push((
                            "threshold".into(),
                            literal(ast::ExprKind::Number(raw), Ty::Number, span),
                        ));
                        counted = true;
                        format!("percent_{}", bound_name(*bound))
                    }
                    ast::QuantifierMode::Most => {
                        args.push((
                            "threshold".into(),
                            literal(ast::ExprKind::Number("50.0".into()), Ty::Number, span),
                        ));
                        counted = true;
                        "percent_gt".into()
                    }
                    ast::QuantifierMode::All => "all".into(),
                    ast::QuantifierMode::Any => "any".into(),
                    ast::QuantifierMode::None => "none".into(),
                };
                let input = self.expr(&q.input, ctx, None)?;
                let (element, set) = self.list_input(&input, true, q.input.span)?;
                let carrier = self.solver.resolve_checked(&input.ty, input.span)?;
                let input = if set {
                    self.collection_kernel(9, vec![("in".into(), input)], Ty::list(element.clone()))
                } else {
                    input
                };
                let predicate = self.callback(
                    &q.predicate,
                    vec![("item".into(), q.binding.clone(), element.clone())],
                    ctx,
                    Some(Ty::Bool),
                    diagnostics::ExpectationReason::QuantifierPredicate { carrier, element },
                    q.input.span,
                )?;
                args.push(("in".into(), input));
                args.push(("predicate".into(), predicate));
                let mode = if counted {
                    mode
                } else {
                    format!("{mode}_{}", if set { "full" } else { "short" })
                };
                self.internal_call(&format!("_quant_{mode}"), args, Ty::Bool, 0)
            }
            Query(query) => self.query(query, ctx, span)?,
            ExtractValue { key, input } => {
                let key = self.expr(key, ctx, None)?;
                let element = self.solver.fresh(span)?;
                let dictionary = Ty::named("Dictionary", vec![key.ty.clone(), element.clone()]);
                let input = self.expr(input, ctx, Some(dictionary))?;
                self.collection_kernel(
                    12,
                    vec![("key".into(), key), ("in".into(), input)],
                    Ty::option(element),
                )
            }
            ExtractPath {
                path,
                path_span,
                input,
            } => {
                let input = self.expr(input, ctx, None)?;
                let mut ty = input.ty.clone();
                if path.is_empty() {
                    return Err(narrative_diagnostics::path(
                        self,
                        narrative_diagnostics::PathProblem::Empty,
                        path,
                        0,
                        &ty,
                        &[],
                        *path_span,
                    ));
                }
                for (segment, field) in path.split('.').enumerate() {
                    if !valid_field(field) {
                        return Err(narrative_diagnostics::path(
                            self,
                            narrative_diagnostics::PathProblem::Spelling,
                            path,
                            segment,
                            &ty,
                            &[],
                            *path_span,
                        ));
                    }
                    ty = self.unoptional(ty, *path_span)?;
                    if private_carrier(&ty) {
                        return Err(narrative_diagnostics::path(
                            self,
                            narrative_diagnostics::PathProblem::Opaque,
                            path,
                            segment,
                            &ty,
                            &[],
                            *path_span,
                        ));
                    }
                    self.source_field_access(&ty, field, *path_span)?;
                    let fields = self.source_fields(&ty, *path_span).map_err(|mut d| {
                        narrative_diagnostics::context(
                            self.presentation_context(),
                            &mut d,
                            rava_source::diagnostic::FactValue::Selection {
                                path: path.clone(),
                                segment,
                                owner: presentation::rendered!(self.display_type(&ty, *path_span)),
                                traversed: path
                                    .split('.')
                                    .take(segment)
                                    .map(str::to_owned)
                                    .collect(),
                            },
                            *path_span,
                        )
                        .unwrap_or_else(|error| {
                            d = error;
                        });
                        d
                    })?;
                    ty = fields
                        .iter()
                        .find(|(name, _, _)| name == field)
                        .map(|(_, ty, _)| ty.clone())
                        .ok_or_else(|| {
                            narrative_diagnostics::path(
                                self,
                                narrative_diagnostics::PathProblem::UnknownField,
                                path,
                                segment,
                                &ty,
                                &fields,
                                *path_span,
                            )
                        })?;
                }
                let leaf = self.unoptional(ty, *path_span)?;
                self.internal_call(
                    &format!("_extract_path:{path}"),
                    vec![("from".into(), input)],
                    Ty::option(leaf),
                    0,
                )
            }
        };
        result.span = span;
        self.solver.check_size(&result.ty, span)?;
        if let Some(expected) = expected {
            result = self.coerce(result, &expected)?;
        }
        Ok(result)
    }
    fn unoptional(&self, mut ty: Ty, span: Span) -> Result<Ty, Diagnostic> {
        for _ in 0..MAX_TYPE_DEPTH {
            ty = self.solver.resolve_checked(&ty, span)?;
            if let Ty::Named(name, args) = &ty
                && name == "Option"
            {
                ty = args[0].clone();
                continue;
            }
            return Ok(ty);
        }
        Err(type_diagnostics::limit(
            "optional path levels",
            MAX_TYPE_DEPTH - 1,
            MAX_TYPE_DEPTH,
            "R045",
            span,
        ))
    }
    fn query(
        &mut self,
        query: &ast::QueryExpr,
        ctx: &mut Context,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let mut result = self.expr(&query.input, ctx, None)?;
        let (mut element, _) = self.list_input(&result, false, query.input.span)?;
        let mut row = query.binding.clone();
        let mut outer = ctx.clone();
        outer.bindings.remove(&row.0);
        outer.bindings.remove("it");
        for (index, stage) in query.stages.iter().enumerate() {
            let prior_type = self.solver.resolve_checked(&result.ty, result.span)?;
            let prior_row = row.0.clone();
            let prior_row_type = self.solver.resolve_checked(&element, stage.span())?;
            use ast::QueryStage::*;
            let purpose = diagnostics::ExpectationReason::QueryStage {
                operation: stage_name(stage).into(),
                input: prior_type.clone(),
                row: (prior_row.clone(), prior_row_type.clone()),
            };
            let requirement_start = self.requirements.len();
            let callback = |this: &mut Self, e: &ast::Expr, outer: &mut Context, expected| {
                this.callback(
                    e,
                    vec![("item".into(), row.clone(), element.clone())],
                    outer,
                    expected,
                    purpose.clone(),
                    stage.span(),
                )
            };
            result = match stage {
                Filter(e) => {
                    let predicate = callback(self, e, &mut outer, Some(Ty::Bool))?;
                    self.internal_call(
                        "_query_filter",
                        vec![("in".into(), result), ("using".into(), predicate)],
                        Ty::list(element.clone()),
                        0,
                    )
                }
                Map(e, next) => {
                    let mapper = callback(self, e, &mut outer, None)?;
                    let Ty::Function(_, output, _) = &mapper.ty else {
                        unreachable!()
                    };
                    let output = (**output).clone();
                    let mapped = self.internal_call(
                        "_query_map",
                        vec![("in".into(), result), ("using".into(), mapper)],
                        Ty::list(output.clone()),
                        0,
                    );
                    outer.bindings.remove(&row.0);
                    outer.bindings.remove(&next.0);
                    row = next.clone();
                    element = output;
                    mapped
                }
                Group(e, _) | Sort(e, _) | Unique(e) => {
                    let mapper = callback(self, e, &mut outer, None)?;
                    let Ty::Function(_, key, _) = &mapper.ty else {
                        unreachable!()
                    };
                    let key = (**key).clone();
                    self.require_for(
                        key.clone(),
                        if matches!(stage, Sort(..)) {
                            Requirement::Order
                        } else {
                            Requirement::Equality
                        },
                        e.span,
                        stage_name(stage),
                        Some(e.span),
                    );
                    let decorated = self.internal_call(
                        "_query_decorate",
                        vec![("in".into(), result), ("using".into(), mapper)],
                        Ty::list(Ty::pair(key.clone(), element.clone())),
                        0,
                    );
                    let (code, output) = match stage {
                        Group(_, next) => {
                            let group = Ty::named("Group", vec![key, element.clone()]);
                            outer.bindings.remove(&row.0);
                            outer.bindings.remove(&next.0);
                            row = next.clone();
                            element = group;
                            (15, Ty::list(element.clone()))
                        }
                        Sort(_, desc) => (if *desc { 14 } else { 13 }, Ty::list(element.clone())),
                        _ => (16, Ty::list(element.clone())),
                    };
                    self.collection_kernel(code, vec![("in".into(), decorated)], output)
                }
                Take(count) => {
                    let count = self.expr_expected(
                        count,
                        &mut outer,
                        diagnostics::Expectation {
                            ty: Ty::named("Nat", vec![]),
                            reason: purpose.clone(),
                            origin: Some(stage.span()),
                        },
                    )?;
                    self.collection_kernel(
                        17,
                        vec![("in".into(), result), ("count".into(), count)],
                        Ty::list(element.clone()),
                    )
                }
                Join {
                    right,
                    binding,
                    condition,
                    output,
                    left,
                } => {
                    let right = self.expr(right, &mut outer, None)?;
                    let (right_element, _) = self.list_input(&right, false, right.span)?;
                    let predicate = self.callback(
                        condition,
                        vec![
                            ("left".into(), row.clone(), element.clone()),
                            ("right".into(), binding.clone(), right_element.clone()),
                        ],
                        &mut outer,
                        Some(Ty::Bool),
                        purpose.clone(),
                        condition.span,
                    )?;
                    let pair = Ty::pair(
                        element.clone(),
                        if *left {
                            Ty::option(right_element)
                        } else {
                            right_element
                        },
                    );
                    let joined = self.internal_call(
                        if *left {
                            "_query_left_join"
                        } else {
                            "_query_join"
                        },
                        vec![
                            ("left".into(), result),
                            ("right".into(), right),
                            ("using".into(), predicate),
                        ],
                        Ty::list(pair.clone()),
                        0,
                    );
                    outer.bindings.remove(&row.0);
                    outer.bindings.remove(&binding.0);
                    outer.bindings.remove(&output.0);
                    row = output.clone();
                    element = pair;
                    joined
                }
                Aggregate(operation, e, op_span) => {
                    if index + 1 != query.stages.len() {
                        let output = if *operation == ast::Aggregate::Count {
                            Some(Ty::named("Nat", vec![]))
                        } else {
                            None
                        };
                        return Err(narrative_diagnostics::terminal(
                            self.presentation_context(),
                            aggregate_name(*operation),
                            &result.ty,
                            output.as_ref(),
                            *op_span,
                            query.stages[index + 1].span(),
                        ));
                    }
                    if *operation == ast::Aggregate::Count {
                        self.collection_kernel(
                            8,
                            vec![("of".into(), result)],
                            Ty::named("Nat", vec![]),
                        )
                    } else {
                        let mapper = callback(
                            self,
                            e.as_ref().expect("aggregate expression"),
                            &mut outer,
                            None,
                        )?;
                        let Ty::Function(_, value, _) = &mapper.ty else {
                            unreachable!()
                        };
                        let value = (**value).clone();
                        self.require_for(
                            value.clone(),
                            if matches!(operation, ast::Aggregate::Sum | ast::Aggregate::Average) {
                                Requirement::Numeric
                            } else {
                                Requirement::Order
                            },
                            e.as_ref().expect("aggregate selector").span,
                            aggregate_name(*operation),
                            Some(*op_span),
                        );
                        let mapped = self.internal_call(
                            "_query_map",
                            vec![("in".into(), result), ("using".into(), mapper)],
                            Ty::list(value.clone()),
                            0,
                        );
                        let (name, output) = match operation {
                            ast::Aggregate::Sum => ("total", value),
                            ast::Aggregate::Average => ("average", Ty::option(Ty::Number)),
                            ast::Aggregate::Minimum => ("minimum", Ty::option(value)),
                            ast::Aggregate::Maximum => ("maximum", Ty::option(value)),
                            _ => unreachable!(),
                        };
                        self.internal_call(name, vec![("in".into(), mapped)], output, 0)
                    }
                }
            };
            if let Some(fact) = purpose.presented_fact(self.presentation_context(), stage.span())? {
                for requirement in &mut self.requirements[requirement_start..] {
                    requirement
                        .context
                        .get_or_insert((fact.clone(), stage.span()));
                }
            }
            let operation = match stage {
                Filter(_) => "filter",
                Map(..) => "map",
                Group(..) => "group",
                Sort(_, false) => "stable ascending sort",
                Sort(_, true) => "stable descending sort",
                Take(_) => "take first",
                Unique(_) => "first per key",
                Join { left: false, .. } => "inner join",
                Join { left: true, .. } => "left join",
                Aggregate(..) => "aggregate",
            };
            self.query_origins.push((
                operation.into(),
                stage.span(),
                prior_row,
                prior_row_type,
                prior_type,
                result.ty.clone(),
                query.parallel,
            ));
        }
        ctx.used.extend(outer.used);
        result.span = span;
        Ok(result)
    }
}
fn valid_field(value: &str) -> bool {
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn aggregate_name(operation: ast::Aggregate) -> &'static str {
    match operation {
        ast::Aggregate::Count => "calculate count",
        ast::Aggregate::Sum => "calculate sum",
        ast::Aggregate::Average => "calculate average",
        ast::Aggregate::Minimum => "calculate minimum",
        ast::Aggregate::Maximum => "calculate maximum",
    }
}
fn stage_name(stage: &ast::QueryStage) -> &'static str {
    use ast::QueryStage::*;
    match stage {
        Filter(_) => "keep those where",
        Map(..) => "then transform each to",
        Group(..) => "then group by",
        Sort(_, false) => "then sort by ascending",
        Sort(_, true) => "then sort by descending",
        Take(_) => "then take first",
        Unique(_) => "then unique by",
        Join { left: true, .. } => "then left join",
        Join { .. } => "then join",
        Aggregate(operation, ..) => aggregate_name(*operation),
    }
}
fn bound_phrase(bound: ast::CountBound) -> &'static str {
    match bound {
        ast::CountBound::AtLeast => "at least",
        ast::CountBound::AtMost => "at most",
        ast::CountBound::Exactly => "exactly",
        ast::CountBound::MoreThan => "more than",
        ast::CountBound::FewerThan => "fewer than",
    }
}
