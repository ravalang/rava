//! Checked signatures for the functional prelude operations.
use super::*;
impl Checker<'_> {
    pub(super) fn primitive_signature(
        &mut self,
        name: &str,
        span: Span,
    ) -> Result<Signature, Diagnostic> {
        if let Some(p) = crate::catalog::primitive(name)
            && !p.available
        {
            return Err(crate::failures::unavailable(
                p.name,
                "operation",
                p.milestone,
                p.diagnostic,
                span,
            ));
        }
        if let Some(signature) = self.resource_primitive(name, span)? {
            return Ok(signature);
        }
        let range = Ty::named("RangeIssue", vec![]);
        if let Some(signature) = self.tree_primitive(name, span)? {
            return Ok(signature);
        }
        let nat = Ty::named("Nat", vec![]);
        let index = Ty::named("Index", vec![]);
        let position = Ty::named("Position", vec![]);
        let (parameters, result, effects) = match name {
            "as number" => (vec![("value".into(), Ty::Int)], Ty::Number, 0),
            "concatenate" => (
                vec![("left".into(), Ty::String), ("right".into(), Ty::String)],
                Ty::String,
                0,
            ),
            "as natural" => (vec![("value".into(), Ty::Int)], Ty::outcome(nat, range), 0),
            "as integer" => (vec![("value".into(), nat)], Ty::Int, 0),
            "index" => (vec![("value".into(), nat)], index, 0),
            "position" => (vec![("value".into(), nat)], Ty::outcome(position, range), 0),
            "as index" => (vec![("value".into(), position)], index, 0),
            "as position" => (vec![("value".into(), index)], position, 0),
            "size" => {
                let collection = self.solver.fresh(span)?;
                self.require(collection.clone(), Requirement::Collection, span);
                (vec![("of".into(), collection)], nat, 0)
            }
            "unique values" | "ordered values" => {
                let element = self.solver.fresh(span)?;
                self.require(
                    element.clone(),
                    if name == "unique values" {
                        Requirement::Equality
                    } else {
                        Requirement::Order
                    },
                    span,
                );
                let set = Ty::named("Set", vec![element.clone()]);
                let list = Ty::list(element);
                if name == "unique values" {
                    (vec![("in".into(), list)], set, 0)
                } else {
                    (vec![("in".into(), set)], list, 0)
                }
            }
            "ordered entries" | "checked dictionary" => {
                let key = self.solver.fresh(span)?;
                let value = self.solver.fresh(span)?;
                self.require(
                    key.clone(),
                    if name == "ordered entries" {
                        Requirement::Order
                    } else {
                        Requirement::Equality
                    },
                    span,
                );
                let list = Ty::list(Ty::pair(key.clone(), value.clone()));
                let dict = Ty::named("Dictionary", vec![key.clone(), value]);
                if name == "ordered entries" {
                    (vec![("in".into(), dict)], list, 0)
                } else {
                    (
                        vec![("in".into(), list)],
                        Ty::outcome(dict, Ty::named("DuplicateKey", vec![key])),
                        0,
                    )
                }
            }
            "combined sets" | "shared values" | "excluding values" => {
                let element = self.solver.fresh(span)?;
                self.require(element.clone(), Requirement::Equality, span);
                let set = Ty::named("Set", vec![element]);
                let labels = if name == "excluding values" {
                    ("from", "in")
                } else {
                    ("left", "right")
                };
                (
                    vec![
                        (labels.0.into(), set.clone()),
                        (labels.1.into(), set.clone()),
                    ],
                    set,
                    0,
                )
            }
            "contains" => {
                let element = self.solver.fresh(span)?;
                self.require(element.clone(), Requirement::Equality, span);
                (
                    vec![
                        ("value".into(), element.clone()),
                        ("in".into(), Ty::named("Set", vec![element])),
                    ],
                    Ty::Bool,
                    0,
                )
            }
            "plain text" => (
                vec![("from".into(), Ty::named("Text", vec![]))],
                Ty::String,
                0,
            ),
            "combine assessments" => {
                let element = self.solver.fresh(span)?;
                self.require(element.clone(), Requirement::Equality, span);
                let assessment = Ty::named("Assessment", vec![element]);
                (
                    vec![
                        ("first".into(), assessment.clone()),
                        ("second".into(), assessment.clone()),
                    ],
                    Ty::outcome(assessment, Ty::named("AssessmentIssue", vec![])),
                    0,
                )
            }
            "append" => {
                let element = self.solver.fresh(span)?;
                let list = Ty::list(element.clone());
                (
                    vec![("value".into(), element), ("to".into(), list.clone())],
                    list,
                    0,
                )
            }
            "concatenate lists" => {
                let element = self.solver.fresh(span)?;
                let list = Ty::list(element);
                (
                    vec![
                        ("left".into(), list.clone()),
                        ("right".into(), list.clone()),
                    ],
                    list,
                    0,
                )
            }
            "total" | "average" => {
                let element = self.solver.fresh(span)?;
                self.require(element.clone(), Requirement::Numeric, span);
                let result = if name == "total" {
                    element.clone()
                } else {
                    Ty::option(Ty::Number)
                };
                (vec![("in".into(), Ty::list(element))], result, 0)
            }
            "minimum" | "maximum" => {
                let element = self.solver.fresh(span)?;
                self.require(element.clone(), Requirement::Order, span);
                (
                    vec![("in".into(), Ty::list(element.clone()))],
                    Ty::option(element),
                    0,
                )
            }
            "run tasks" | "run until imperfect" => {
                let value = self.solver.fresh(span)?;
                let reason = self.solver.fresh(span)?;
                let result = Ty::outcome(value.clone(), reason.clone());
                let callback = Ty::Function(vec![], Box::new(result.clone()), 255);
                let output = if name == "run tasks" {
                    Ty::outcome(
                        Ty::list(result),
                        Ty::named("TaskIssue", vec![value, reason]),
                    )
                } else {
                    Ty::named("TaskReport", vec![value, reason])
                };
                (
                    vec![
                        ("in".into(), Ty::list(callback)),
                        ("maximum".into(), nat),
                        ("using".into(), Ty::named("TaskAuthority", vec![])),
                    ],
                    output,
                    255,
                )
            }
            "map outcomes" | "process sequentially" | "process until imperfect" => {
                let input = self.solver.fresh(span)?;
                let value = self.solver.fresh(span)?;
                let reason = self.solver.fresh(span)?;
                let result = Ty::outcome(value.clone(), reason.clone());
                let effects = if name == "map outcomes" { 0 } else { 255 };
                (
                    vec![
                        ("in".into(), Ty::list(input.clone())),
                        (
                            "using".into(),
                            Ty::Function(
                                vec![("item".into(), input.clone())],
                                Box::new(result.clone()),
                                effects,
                            ),
                        ),
                    ],
                    if name == "process until imperfect" {
                        Ty::named("SequentialReport", vec![input, value, reason])
                    } else {
                        Ty::list(result)
                    },
                    effects,
                )
            }
            _ => {
                return Err(crate::failures::lowered(
                    crate::failures::Check::PrimitiveSignature,
                    "E_SCOPE",
                    "R016",
                    format!("unknown primitive {name}"),
                    span,
                ));
            }
        };
        Ok(Signature {
            origins: Default::default(),
            parameters,
            result,
            effects,
            rigids: Vec::new(),
            generic_names: Vec::new(),
            constraints: Vec::new(),
        })
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    fn catalog_type(ty: &Ty, variables: &mut BTreeMap<usize, usize>) -> String {
        match ty {
            Ty::Var(id) => {
                let next = variables.len();
                format!("${}", variables.entry(*id).or_insert(next))
            }
            Ty::Named(name, args) if !args.is_empty() => format!(
                "{}<{}>",
                name,
                args.iter()
                    .map(|t| catalog_type(t, variables))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            Ty::Function(params, result, effects) => format!(
                "Function({})->{} {}",
                params
                    .iter()
                    .map(|(label, t)| format!("{label}:{}", catalog_type(t, variables)))
                    .collect::<Vec<_>>()
                    .join(","),
                catalog_type(result, variables),
                if *effects == 0 {
                    "pure"
                } else {
                    assert_eq!(*effects, 255);
                    "effects<=all"
                }
            ),
            _ => ty.display(),
        }
    }
    fn alpha_normalize(text: &str) -> String {
        let mut variables = BTreeMap::new();
        let mut result = String::new();
        let mut token = String::new();
        for ch in text.chars().chain(['\0']) {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                token.push(ch);
                continue;
            }
            if token.len() == 1 && token.as_bytes()[0].is_ascii_uppercase() {
                let next = variables.len();
                result.push_str(&format!(
                    "${}",
                    variables.entry(token.clone()).or_insert(next)
                ));
            } else {
                result.push_str(&token);
            }
            token.clear();
            if ch != '\0' {
                result.push(ch);
            }
        }
        result
    }
    fn assert_catalog_types(
        checker: &Checker<'_>,
        p: &crate::catalog::Primitive,
        sig: &Signature,
        requirements: usize,
    ) {
        let mut variables = BTreeMap::new();
        let mut parts = sig
            .parameters
            .iter()
            .map(|(_, t)| catalog_type(t, &mut variables))
            .collect::<Vec<_>>();
        parts.push(catalog_type(&sig.result, &mut variables));
        let actual = parts.join(";");
        let expected = match p.name {
            "size" => {
                assert_eq!(p.parameters[0].1, "List<T>|Set<T>|Dictionary<K,V>");
                assert_eq!(p.result, "Nat");
                "T;Nat".to_string()
            }
            "total" | "average" => {
                assert_eq!(p.parameters[0].1, "List<Int>|List<Number>");
                assert_eq!(
                    p.result,
                    if p.name == "total" {
                        "Int|Number"
                    } else {
                        "Option<Number>"
                    }
                );
                if p.name == "total" {
                    "List<T>;T"
                } else {
                    "List<T>;Option<Number>"
                }
                .to_string()
            }
            _ => p
                .parameters
                .iter()
                .map(|(_, t)| *t)
                .chain([p.result])
                .collect::<Vec<_>>()
                .join(";"),
        };
        assert_eq!(actual, alpha_normalize(&expected), "{} types", p.name);
        let requirements = &checker.requirements[requirements..];
        match p.name {
            "size" => assert!(matches!(
                requirements,
                [TypeRequirement {
                    requirement: Requirement::Collection,
                    ..
                }]
            )),
            "total" | "average" => assert!(matches!(
                requirements,
                [TypeRequirement {
                    requirement: Requirement::Numeric,
                    ..
                }]
            )),
            _ => {
                let actual = requirements
                    .iter()
                    .map(
                        |TypeRequirement {
                             ty: t,
                             requirement: r,
                             ..
                         }| {
                            format!(
                                "{} supports {}",
                                catalog_type(t, &mut variables),
                                match r {
                                    Requirement::Equality => "equality",
                                    Requirement::Order => "order",
                                    _ => panic!("unexpected catalog requirement"),
                                }
                            )
                        },
                    )
                    .collect::<Vec<_>>()
                    .join(",");
                // Normalize constraints with the same metavariable order as the signature.
                let expected = alpha_normalize(&format!("{expected};{}", p.constraints));
                assert_eq!(
                    actual,
                    expected.rsplit(';').next().unwrap(),
                    "{} constraints",
                    p.name
                );
            }
        }
    }
    #[test]
    fn catalog_labels_effects_and_availability_match_checked_resolution() {
        let source = rava_source::SourceStore::default()
            .add("catalog", b"", rava_source::SourceLimit::default())
            .unwrap();
        let module = ast::Module::default();
        let mut checker = Checker::new(&module).unwrap();
        let span = source.span(0..0).unwrap();
        let mut names = BTreeSet::new();
        for p in crate::catalog::PRIMITIVES {
            assert!(names.insert(p.name));
            assert!(!p.result.is_empty() && !p.ownership.is_empty());
            if p.available {
                let requirements = checker.requirements.len();
                let signature = checker.primitive_signature(p.name, span).unwrap();
                assert_catalog_types(&checker, p, &signature, requirements);
                assert_eq!(
                    signature
                        .parameters
                        .iter()
                        .map(|(label, _)| label.as_str())
                        .collect::<Vec<_>>(),
                    p.parameters
                        .iter()
                        .map(|(label, _)| *label)
                        .collect::<Vec<_>>(),
                    "{}",
                    p.name
                );
                assert_eq!(effect_strings(signature.effects), p.effects, "{}", p.name);
            } else {
                let diagnostic = checker.primitive_signature(p.name, span).unwrap_err();
                assert_eq!(diagnostic.code, p.diagnostic);
                assert!(diagnostic.message.contains(&format!("M{:02}", p.milestone)));
            }
        }
    }
}
