use super::*;
use crate::standard_intrinsics::Calls;
use rava_source::{SourceLimit, SourceStore};

fn checked(text: &str, inspect: impl FnOnce(&Checker<'_>, &rava_source::SourceSnapshot)) {
    let source = SourceStore::default()
        .add("shape.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &Calls::default()).unwrap();
    checker
        .check_all()
        .unwrap_or_else(|error| panic!("{error:#?}"));
    inspect(&checker, &source);
}
fn local(
    text: &str,
    inspect: impl FnOnce(checked_rows::CheckedRowView<'_, '_>, &rava_source::SourceSnapshot, usize),
) {
    use crate::package::local::all_rows::{
        link::LinkedRow,
        originals::{ParsedOriginals, RowPlans},
        routes::RowRoutes,
        schedule::RowSchedule,
        standard::test_support as support,
    };
    let context = crate::standard::StandardContext::from_root("/absent-shape-standard");
    let modules = support::capture(support::nodes(&[], text), vec![], &context).unwrap();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let plan = &plans.plans()[0];
    let source = plan.sources()[0].source;
    let at = source.span(0..0).unwrap();
    let store = checked_rows::store::CheckedRowStore::new(0, at).unwrap();
    let extra = parsed.metadata_bytes() + plans.metadata_bytes();
    let routes = RowRoutes::new(&schedule, plan, &store, &[], extra).unwrap();
    let mut imports =
        checked_rows::headers::PreparedImports::new(&routes, &store, &[], None, extra).unwrap();
    let linked = LinkedRow::new(&routes, &mut imports, extra).unwrap();
    let baseline = modules.metadata_bytes()
        + schedule.metadata_bytes()
        + store.metadata_bytes()
        + extra
        + routes.metadata_bytes()
        + imports.metadata_bytes();
    let (module, calls) = linked.into_parts();
    let summary = checked_rows::check_complete_row(
        module,
        calls,
        checked_rows::RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        baseline,
    )
    .unwrap_or_else(|errors| panic!("{errors:#?}"));
    inspect(summary.view(), source, baseline + summary.metadata_bytes());
}
fn materialize(recipe: TypeRecipe<'_>) -> Ty {
    match recipe.node_with_work(&mut |_| Ok(())).unwrap() {
        RecipeNode::Scalar(scalar) => scalar.materialize(),
        RecipeNode::Var(id) => Ty::Var(id),
        RecipeNode::Rigid { id, name } => Ty::rigid(id, name),
        RecipeNode::Argument { value, .. } => value.clone(),
        RecipeNode::Named {
            name,
            mut arguments,
        } => {
            let mut values = vec![];
            while let Some(recipe) = arguments.next_with_work(&mut |_| Ok(())).unwrap() {
                values.push(materialize(recipe));
            }
            Ty::named(name, values)
        }
        RecipeNode::Function {
            mut parameters,
            result,
            effects,
        } => {
            let mut values = vec![];
            while let Some((label, recipe)) = parameters.next_with_work(&mut |_| Ok(())).unwrap() {
                values.push((label.into(), materialize(recipe)));
            }
            Ty::Function(values, Box::new(materialize(result)), effects)
        }
    }
}
fn pattern_ty(text: &'static str, arguments: &[Ty]) -> Ty {
    fn convert(pattern: &rava_core::resources::Pattern, arguments: &[Ty]) -> Ty {
        match pattern.name.as_str() {
            "T" => arguments[0].clone(),
            "U" => arguments[1].clone(),
            "Int" => Ty::Int,
            "Number" => Ty::Number,
            "String" => Ty::String,
            "Bool" => Ty::Bool,
            "Unit" => Ty::Unit,
            "Rava.Arguments.Arguments" => {
                Ty::named(crate::standard_intrinsics::ARGUMENTS_KERNEL, vec![])
            }
            name => Ty::named(
                name,
                pattern
                    .arguments
                    .iter()
                    .map(|child| convert(child, arguments))
                    .collect(),
            ),
        }
    }
    convert(&rava_core::resources::Pattern::parse(text), arguments)
}

// Independent names/order/type trees from the providers before factoring.
type FieldFixture<'a> = (&'a str, usize, &'a [(&'a str, &'a str)]);
const FIELDS: &[FieldFixture<'_>] = &[
    ("Pair", 2, &[("left", "T"), ("right", "U")]),
    ("Index", 0, &[("value", "Nat")]),
    ("Position", 0, &[("value", "Nat")]),
    ("Set", 1, &[("values", "List<T>")]),
    ("Dictionary", 2, &[("entries", "List<Pair<T,U>>")]),
    ("Group", 2, &[("key", "T"), ("items", "List<U>")]),
    (
        "Assessment",
        1,
        &[("value", "T"), ("concerns", "List<Concern>")],
    ),
    (
        "RuleViolation",
        1,
        &[
            ("subject", "T"),
            ("rule_name", "String"),
            ("rule_fingerprint", "String"),
            ("explanation", "Text"),
            ("evidence", "RuleEvidence"),
        ],
    ),
    (
        "Concern",
        0,
        &[
            ("rule_name", "String"),
            ("rule_fingerprint", "String"),
            ("explanation", "Text"),
            ("evidence", "RuleEvidence"),
        ],
    ),
    (
        "RuleEvidence",
        0,
        &[
            ("part", "String"),
            ("checked", "Nat"),
            ("held", "Nat"),
            ("needed", "String"),
            ("positions", "List<Position>"),
        ],
    ),
    ("DuplicateKey", 1, &[("key", "T")]),
    ("DataTree", 0, &[("root", "DataNode")]),
    ("Json", 0, &[("root", "DataNode")]),
    ("FiniteDecimal", 0, &[("value", "Number")]),
    ("Selector", 0, &[("steps", "List<SelectorStep>")]),
    (
        "SelectorError",
        0,
        &[("offset", "Nat"), ("explanation", "Text")],
    ),
    (
        "SelectionAmbiguity",
        0,
        &[("count", "Nat"), ("locations", "List<String>")],
    ),
    (
        "ValidatedTree",
        0,
        &[
            ("value", "DataTree"),
            ("schema_name", "String"),
            ("schema_version", "String"),
        ],
    ),
    (
        "SchemaDiagnostic",
        0,
        &[
            ("location", "String"),
            ("expected", "String"),
            ("actual", "String"),
        ],
    ),
];
type CaseFixture<'a> = (&'a str, usize, &'a [(&'a str, Option<&'a str>)]);
const CASES: &[CaseFixture<'_>] = &[
    ("Option", 1, &[("present", Some("T")), ("absent", None)]),
    (
        "Outcome",
        2,
        &[("perfect", Some("T")), ("imperfect", Some("U"))],
    ),
    (
        "List",
        1,
        &[("empty", None), ("cons", Some("Pair<T,List<T>>"))],
    ),
    ("ArithmeticIssue", 0, &[("DivisionByZero", None)]),
    ("AssessmentIssue", 0, &[("DifferentSubjects", None)]),
    (
        "RangeIssue",
        0,
        &[
            ("Negative", None),
            ("ZeroPosition", None),
            ("OutOfRange", None),
        ],
    ),
    (
        "DataNode",
        0,
        &[
            ("NullNode", None),
            ("BoolNode", Some("Bool")),
            ("NumberNode", Some("FiniteDecimal")),
            ("StringNode", Some("String")),
            ("ListNode", Some("List<DataNode>")),
            ("ObjectNode", Some("Dictionary<String,DataNode>")),
        ],
    ),
    (
        "SelectorStep",
        0,
        &[
            ("Wildcard", None),
            ("Field", Some("String")),
            ("Indexed", Some("Pair<String,Nat>")),
        ],
    ),
    ("SelectorIssue", 0, &[("Invalid", Some("SelectorError"))]),
    (
        "SelectionIssue",
        0,
        &[("Missing", None), ("Ambiguous", Some("SelectionAmbiguity"))],
    ),
    ("SchemaIssue", 0, &[("Mismatch", Some("SchemaDiagnostic"))]),
    (
        "JsonIssue",
        0,
        &[
            ("NonTerminatingNumber", None),
            ("MalformedSyntax", None),
            ("DuplicateKey", None),
            ("UnsupportedValue", None),
        ],
    ),
];

#[test]
fn fixed_provider_recipes_match_independent_ordinary_trees_in_order() {
    checked("domain App\n", |checker, source| {
        let at = source.span(0..0).unwrap();
        let arguments = [Ty::Int, Ty::String];
        for &(name, arity, expected) in FIELDS {
            let ty = Ty::named(name, arguments[..arity].to_vec());
            let shape = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .unwrap();
            assert_eq!(shape.kind(), ShapeKind::Record, "{name}");
            let expected: Vec<_> = expected
                .iter()
                .map(|(name, pattern)| ((*name).to_owned(), pattern_ty(pattern, &arguments), at))
                .collect();
            assert_eq!(
                checker.fields(&ty, at).unwrap(),
                expected,
                "ordinary {name}"
            );
            let mut members = shape.members();
            let mut actual = vec![];
            while let Some(member) = members.next_with_work(&mut |_| Ok(())).unwrap() {
                actual.push((
                    member.name().to_owned(),
                    materialize(member.recipe().unwrap()),
                    member.span(),
                ));
            }
            assert_eq!(actual, expected, "borrowed {name}");
        }
        for &(name, arity, expected) in CASES {
            let ty = Ty::named(name, arguments[..arity].to_vec());
            let shape = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .unwrap();
            assert_eq!(shape.kind(), ShapeKind::Variant, "{name}");
            let expected: Vec<_> = expected
                .iter()
                .map(|(name, pattern)| {
                    (
                        (*name).to_owned(),
                        pattern.map(|pattern| pattern_ty(pattern, &arguments)),
                    )
                })
                .collect();
            assert_eq!(checker.cases(&ty, at).unwrap(), expected, "ordinary {name}");
            let mut members = shape.members();
            let mut actual = vec![];
            while let Some(member) = members.next_with_work(&mut |_| Ok(())).unwrap() {
                actual.push((member.name().to_owned(), member.recipe().map(materialize)));
            }
            assert_eq!(actual, expected, "borrowed {name}");
        }
    });
}

#[test]
fn fixed_function_recipes_preserve_labels_arguments_results_and_effects() {
    checked("domain App\n", |checker, source| {
        let at = source.span(0..0).unwrap();
        for (name, arguments, expected) in [
            (
                "Codec",
                vec![Ty::Int],
                vec![(
                    "decode".into(),
                    Ty::Function(
                        vec![("node".into(), Ty::named("DataNode", vec![]))],
                        Box::new(Ty::outcome(Ty::Int, Ty::named("SchemaIssue", vec![]))),
                        0,
                    ),
                    at,
                )],
            ),
            (
                "TreeSchema",
                vec![],
                vec![
                    ("name".into(), Ty::String, at),
                    ("version".into(), Ty::String, at),
                    (
                        "check".into(),
                        Ty::Function(
                            vec![("tree".into(), Ty::named("DataTree", vec![]))],
                            Box::new(Ty::outcome(Ty::Unit, Ty::named("SchemaIssue", vec![]))),
                            0,
                        ),
                        at,
                    ),
                ],
            ),
        ] {
            let ty = Ty::named(name, arguments);
            assert_eq!(checker.fields(&ty, at).unwrap(), expected);
            let shape = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .unwrap();
            let mut members = shape.members();
            let mut actual = vec![];
            while let Some(member) = members.next_with_work(&mut |_| Ok(())).unwrap() {
                actual.push((
                    member.name().to_owned(),
                    materialize(member.recipe().unwrap()),
                    member.span(),
                ));
            }
            assert_eq!(actual, expected);
        }
        let function = Ty::Function(vec![("value".into(), Ty::Int)], Box::new(Ty::String), 7);
        let shape = semantic_shape_with_work(
            checked_rows::CheckedRowView::new(checker),
            &function,
            at,
            &mut |_| Ok(()),
        )
        .unwrap();
        assert_eq!(shape.kind(), ShapeKind::Function);
        assert!(shape.resource().is_none() && shape.declaration().is_none());
        assert_eq!(materialize(shape.recipe()), function);
    });
}

#[test]
fn nodes_keep_original_borrows_after_cursor_drop_and_empty_inventory_keeps_its_kind() {
    checked("domain App\n", |checker, source| {
        let at = source.span(0..0).unwrap();
        let function = Ty::Function(
            vec![(
                "original label".into(),
                Ty::named("Pair", vec![Ty::Int, Ty::String]),
            )],
            Box::new(Ty::Bool),
            7,
        );
        let (label, parameter, result) = {
            let recipe = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &function,
                at,
                &mut |_| Ok(()),
            )
            .unwrap()
            .recipe();
            let RecipeNode::Function {
                mut parameters,
                result,
                effects,
            } = recipe.node_with_work(&mut |_| Ok(())).unwrap()
            else {
                unreachable!()
            };
            assert_eq!(effects, 7);
            let (label, parameter) = parameters.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
            (label, parameter, result)
        };
        let Ty::Function(original, _, _) = &function else {
            unreachable!()
        };
        assert!(std::ptr::eq(label, original[0].0.as_str()));
        assert_eq!(materialize(result), Ty::Bool);
        let first = {
            let RecipeNode::Named { mut arguments, .. } =
                parameter.node_with_work(&mut |_| Ok(())).unwrap()
            else {
                unreachable!()
            };
            arguments.next_with_work(&mut |_| Ok(())).unwrap().unwrap()
        };
        assert_eq!(materialize(first), Ty::Int);
        let pattern = "Pair<Int,String>".to_owned();
        let first = {
            let RecipeNode::Named { mut arguments, .. } =
                TypeRecipe::pattern(&pattern, &[], &[], at)
                    .node_with_work(&mut |_| Ok(()))
                    .unwrap()
            else {
                unreachable!()
            };
            arguments.next_with_work(&mut |_| Ok(())).unwrap().unwrap()
        };
        assert_eq!(materialize(first), Ty::Int);
        // A zero-member descriptor remains structural. Authored record syntax
        // keeps its existing nonempty-field requirement.
        let scalar = semantic_shape_with_work(
            checked_rows::CheckedRowView::new(checker),
            &function,
            at,
            &mut |_| Ok(()),
        )
        .unwrap();
        for kind in [ShapeKind::Record, ShapeKind::Variant] {
            let descriptor = SemanticShape {
                kind,
                members: Members::Fixed(&[]),
                ..scalar
            };
            let mut cursor = descriptor.members();
            assert_eq!(descriptor.kind(), kind);
            assert!(cursor.next_with_work(&mut |_| Ok(())).unwrap().is_none());
            assert!(cursor.next_with_work(&mut |_| Ok(())).unwrap().is_none());
        }
    });
}

mod authority;
mod borrowed;
mod catalog_scope;
mod closed_empty;
mod resources;
mod work;
