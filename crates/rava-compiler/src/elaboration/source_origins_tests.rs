use super::*;
use crate::standard_intrinsics::{Calls, DeclarationOrigin};
use rava_source::{SourceLimit, SourceStore, identity::ModuleIdentity};
use std::sync::Arc;

fn prepare(text: &str) -> (Prepared, Arc<rava_source::SourceSnapshot>, Calls) {
    let source = SourceStore::default()
        .add("provenance.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let collected = crate::source_ownership::collect(
        source.clone(),
        &module,
        ModuleIdentity::Standalone {
            domain: module.domain.clone(),
        },
    );
    let symbols = collected
        .declarations
        .iter()
        .filter(|entry| entry.key.name.len() == 1)
        .map(|entry| {
            (
                (entry.kind, entry.key.name[0].clone()),
                DeclarationOrigin {
                    key: entry.key.clone(),
                    public: module.public.contains(&format!(
                        "{}:{}",
                        match entry.kind {
                            SymbolKind::Record => "type",
                            SymbolKind::Variant => "type",
                            SymbolKind::Alias => "type",
                            SymbolKind::Function => "value",
                            SymbolKind::Rule => "rule",
                            SymbolKind::Constant => "value",
                            _ => panic!("unexpected top-level declaration"),
                        },
                        entry.key.name[0]
                    )),
                },
            )
        })
        .collect();
    let declarations = collected
        .declarations
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias
            )
        })
        .map(|entry| {
            let category = match entry.kind {
                SymbolKind::Record => "type",
                SymbolKind::Variant => "type",
                SymbolKind::Alias => "type",
                _ => unreachable!(),
            };
            (
                entry.key.name[0].clone(),
                DeclarationOrigin {
                    key: entry.key.clone(),
                    public: module
                        .public
                        .contains(&format!("{category}:{}", entry.key.name[0])),
                },
            )
        })
        .collect();
    let calls = Calls {
        symbols,
        declarations,
        source_ownership: Some(crate::source_ownership::check(vec![collected])),
        ..Default::default()
    };
    let prepared = prepare_with_standard(module, &calls)
        .unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    assert_eq!(
        prepared.function_origins.len(),
        prepared.module.functions.len()
    );
    let table = calls.source_ownership().unwrap().unwrap();
    for function in &prepared.module.functions {
        if let NormalizedOrigin::Source { origin, .. } = &prepared.function_origins[&function.name]
        {
            let declaration = table.declaration(&origin.declaration).unwrap();
            assert_eq!(origin.source, declaration.snapshot_ref());
            assert_eq!(origin.declaration_span, declaration.declaration_span());
            assert!(declaration.snapshot().slice(function.span).is_ok());
            let range = function.span.range();
            let full = declaration.declaration_span().range();
            assert!(
                range.start >= full.start && range.end <= full.end,
                "{} {:?}: function={:?}, declaration={:?}",
                function.name,
                origin.derivation,
                range,
                full
            );
        }
    }
    (prepared, source, calls)
}

fn sources(prepared: &Prepared) -> Vec<(&CheckedOrigin, &[ast::Type])> {
    prepared
        .function_origins
        .values()
        .filter_map(|origin| match origin {
            NormalizedOrigin::Source { origin, arguments } => Some((origin, arguments.as_slice())),
            NormalizedOrigin::Generated(_) => None,
        })
        .collect()
}

#[test]
fn ordinary_functions_keep_exact_original_unicode_crlf_declarations() {
    let (prepared, source, _) =
        prepare("# café\r\ndomain Original\r\ndef main() ret Int =\r\n  return 42\r\n");
    let (origin, arguments) = sources(&prepared)[0];
    assert_eq!(origin.declaration.name, ["main"]);
    assert_eq!(
        origin.declaration.module,
        ModuleIdentity::Standalone {
            domain: Some("Original".into())
        }
    );
    assert_eq!(origin.derivation, SourceDerivation::Body);
    assert!(arguments.is_empty());
    assert_eq!(
        source.slice(origin.declaration_span).unwrap(),
        "main() ret Int =\r\n  return 42\r\n"
    );
}

#[test]
fn constant_initializer_lambda_and_entry_wrapper_have_distinct_origins() {
    let (prepared, _, _) = prepare(
        "let offset be 2\nlet add be function(value of Int) ret Int =\n  return value plus offset\ndef main() ret Int =\n  return call add(value: 40)\n",
    );
    let origins = sources(&prepared);
    for constant in ["offset", "add"] {
        assert!(origins.iter().any(|(origin, arguments)| {
            origin.declaration.kind == SymbolKind::Constant
                && origin.declaration.name == [constant]
                && origin.derivation == SourceDerivation::SourceLowering { ordinal: 0 }
                && arguments.is_empty()
        }));
    }
    assert!(
        origins
            .iter()
            .any(|(origin, _)| origin.declaration.name == ["add"]
                && matches!(origin.derivation, SourceDerivation::Lambda { .. }))
    );
    assert!(
        origins
            .iter()
            .any(|(origin, _)| origin.declaration.name == ["main"]
                && origin.derivation == SourceDerivation::Body)
    );
    assert!(
        origins
            .iter()
            .any(|(origin, _)| origin.declaration.name == ["main"]
                && origin.derivation == SourceDerivation::SourceLowering { ordinal: 0 })
    );
}

#[test]
fn generic_lambda_arguments_follow_original_declaration_order() {
    let text = "def keep with any Z, A(value of A, with ignored of Z) ret Function() ret (A) requires [] =\n  let saved be function() ret A =\n    return value\n  return saved\ndef main() ret Pair of Int and String =\n  let first be call keep(value: 42, with: \"label\")\n  let second be call keep(value: \"answer\", with: true)\n  return (call first(), call second())\n";
    let (prepared, _, _) = prepare(text);
    let lambdas: Vec<_> = sources(&prepared)
        .into_iter()
        .filter(|(origin, _)| {
            origin.declaration.name == ["keep"]
                && matches!(origin.derivation, SourceDerivation::Lambda { .. })
        })
        .collect();
    assert_eq!(lambdas.len(), 2);
    assert_eq!(lambdas[0].0.derivation, lambdas[1].0.derivation);
    assert!(
        lambdas
            .iter()
            .any(|(_, arguments)| matches!(arguments, [ast::Type::String, ast::Type::Int]))
    );
    assert!(
        lambdas
            .iter()
            .any(|(_, arguments)| matches!(arguments, [ast::Type::Bool, ast::Type::String]))
    );
}

#[test]
fn rule_predicates_and_query_callbacks_keep_their_authored_declarations() {
    let (prepared, _, _) = prepare(
        "rule positive for Int =\n  it > 0\ndef main() ret List of Int =\n  let checked be when 42 must satisfy positive\n    is perfect with result then\n      yield result.value\n    is imperfect with issue then\n      yield 0\n  return from [checked] as value\n    then transform each to value plus 1 as revised\n",
    );
    let origins = sources(&prepared);
    assert!(origins.iter().any(|(origin, arguments)| {
        origin.declaration.kind == SymbolKind::Rule
            && origin.declaration.name == ["positive"]
            && origin.derivation == SourceDerivation::Body
            && arguments.is_empty()
    }));
    assert!(origins.iter().any(|(origin, _)| origin.declaration.kind == SymbolKind::Function
        && origin.declaration.name == ["main"]
        && matches!(origin.derivation, SourceDerivation::SourceLowering { ordinal } if ordinal > 0)));
}

#[test]
fn shared_prelude_and_dispatch_helpers_retain_neutral_recipes() {
    let (prepared, _, _) = prepare(
        "def choose(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  let selected be function choose\n  let divided be when 8 / 2\n    is perfect with number then\n      yield number\n    is imperfect with issue then\n      yield 0.0\n  return call selected(value: 42)\n",
    );
    let generated: Vec<_> = prepared
        .function_origins
        .values()
        .filter_map(|origin| match origin {
            NormalizedOrigin::Generated(recipe) => Some(recipe),
            _ => None,
        })
        .collect();
    assert!(
        generated
            .iter()
            .any(|recipe| matches!(recipe.kind, LoweringKind::ClosureDispatch))
    );
    assert!(generated.iter().any(|recipe| matches!(&recipe.kind, LoweringKind::Prelude { operation } if operation == "_divide")));
    assert!(generated.iter().all(|recipe| !recipe.types.is_empty()));
    let dispatcher = generated
        .iter()
        .find(|recipe| matches!(recipe.kind, LoweringKind::ClosureDispatch))
        .unwrap();
    assert_eq!(dispatcher.targets.len(), 1);
    assert!(
        prepared
            .function_origins
            .contains_key(&dispatcher.targets[0])
    );
}

#[test]
fn missing_callable_attestation_is_rejected_instead_of_using_the_span_owner() {
    let (_, source, mut calls) = prepare("def main() ret Int =\n  return 42\n");
    calls.symbols.clear();
    let module = ast::parse(&source).unwrap();
    let errors = prepare_with_standard(module, &calls).err().unwrap();
    assert!(errors.iter().any(|error| {
        error.code == "E_CORE"
            && error
                .notes
                .iter()
                .any(|note| note.contains("source function declaration is absent"))
    }));
}

#[test]
fn remapped_callable_attestation_is_rejected() {
    let (_, source, mut calls) =
        prepare("def other() ret Int =\n  return 0\ndef main() ret Int =\n  return 42\n");
    let other = calls.symbols[&(SymbolKind::Function, "other".into())].clone();
    calls
        .symbols
        .insert((SymbolKind::Function, "main".into()), other);
    let errors = prepare_with_standard(ast::parse(&source).unwrap(), &calls)
        .err()
        .unwrap();
    assert!(errors.iter().any(|error| error.code == "E_CORE"));
}

#[test]
fn nested_lambdas_and_callbacks_keep_distinct_original_ordinals() {
    let (prepared, _, _) = prepare(
        "def main() ret List of Int =\n  let outer be function(value of Int) ret Function() ret (Int) requires [] =\n    return function() ret Int =\n      return value\n  let saved be call outer(value: 41)\n  return from [call saved()] as value\n    then transform each to value plus 1 as revised\n",
    );
    let derived: Vec<_> = sources(&prepared)
        .into_iter()
        .filter(|(origin, _)| origin.derivation != SourceDerivation::Body)
        .collect();
    assert_eq!(derived.len(), 3);
    let mut ordinals = std::collections::BTreeSet::new();
    for (origin, arguments) in derived {
        assert_eq!(origin.declaration.name, ["main"]);
        assert!(arguments.is_empty());
        let ordinal = match origin.derivation {
            SourceDerivation::Lambda { ordinal } | SourceDerivation::SourceLowering { ordinal } => {
                ordinal
            }
            SourceDerivation::Body => unreachable!(),
        };
        assert!(ordinals.insert(ordinal));
    }
}

#[test]
fn linked_specializations_and_shared_helpers_keep_project_and_standard_owners() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "rava-linked-provenance-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    for domain in ["Left", "Right"] {
        std::fs::write(fixture.0.join(format!("{domain}.rava")), format!("domain {domain}\npublic def keep with any T(value of T) ret Function() ret (T) requires [] =\n  return function() ret T =\n    return value\n")).unwrap();
    }
    std::fs::write(fixture.0.join("Application.rava"), "domain Application\nimport Left as L\nimport Right as R\nimport Rava.String as Strings\ndef main() ret Int =\n  let left be call L.keep(value: 40)\n  let right be call R.keep(value: 2)\n  let text be call L.keep(value: \"café\")\n  let count be call Strings.utf8 byte count(of: call text())\n  return call left() plus call right()\n").unwrap();
    std::fs::write(fixture.0.join("rava.toml"), "[project]\nname='provenance'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=['Rava.String']\n[modules]\nApplication='Application.rava'\nLeft='Left.rava'\nRight='Right.rava'\n").unwrap();
    let bundle = fixture.0.join("stdlib");
    rava_stdlib::write_payload(&bundle).unwrap();
    let context = crate::standard::StandardContext::from_root(bundle);
    let package =
        crate::package::Package::load_with_context(&fixture.0.join("rava.toml"), &context).unwrap();
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let prepared =
        prepare_with_standard(module, &calls).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let origins = sources(&prepared);
    for domain in ["Left", "Right"] {
        assert!(origins.iter().any(|(origin, _)| origin.declaration.module
            == ModuleIdentity::Project {
                domain: domain.into()
            }
            && origin.declaration.name == ["keep"]
            && matches!(origin.derivation, SourceDerivation::Lambda { .. })));
    }
    assert!(origins.iter().any(|(origin, arguments)| matches!(&origin.declaration.module, ModuleIdentity::Project { domain } if domain == "Left") && matches!(arguments, [ast::Type::String])));
    assert!(origins.iter().any(|(origin, _)| matches!(&origin.declaration.module, ModuleIdentity::Standard { domain, bundle_digest } if domain == "Rava.String" && bundle_digest == rava_stdlib::BUNDLE_DIGEST)
        && origin.declaration.name == ["utf8 byte count"]));
    let shared_dispatch = prepared
        .function_origins
        .values()
        .find_map(|origin| match origin {
            NormalizedOrigin::Generated(recipe)
                if matches!(recipe.kind, LoweringKind::ClosureDispatch)
                    && recipe.targets.len() == 2 =>
            {
                Some(recipe)
            }
            _ => None,
        })
        .expect("the Int dispatcher shares both project closure sites");
    let owners: std::collections::BTreeSet<_> = shared_dispatch
        .targets
        .iter()
        .map(|target| {
            let NormalizedOrigin::Source { origin, .. } = &prepared.function_origins[target] else {
                panic!("a source closure site keeps its own origin")
            };
            origin.declaration.module.clone()
        })
        .collect();
    assert_eq!(
        owners,
        [
            ModuleIdentity::Project {
                domain: "Left".into()
            },
            ModuleIdentity::Project {
                domain: "Right".into()
            }
        ]
        .into_iter()
        .collect()
    );
}

#[test]
fn selected_generic_result_and_bounds_keep_original_owner_ordinals() {
    use rava_core::concepts::{ComparisonCapability, SourceComparison, SourceRequirement};
    use rava_source::identity::InlineType;
    let (prepared, _, _) = prepare(
        "public closed type Box with any A, B has\n  value of A\n  supports equality using function box key\ndef box key with any Y, X(from box of Box of (X, Y)) ret X where X supports equality =\n  return box.value\ndef main() ret Int =\n  let box as Box of (Int, String) be Box {value: 42}\n  return box.value\n",
    );
    let fact = prepared
        .source_concepts
        .iter()
        .find(|f| f.declaration.name == ["Box"])
        .unwrap();
    let SourceComparison::EqualityKey {
        result,
        substitution,
        requirements,
        ..
    } = &fact.comparison
    else {
        panic!("selected equality contract")
    };
    assert_eq!(substitution, &[1, 0]);
    assert_eq!(
        requirements,
        &[SourceRequirement {
            argument: 0,
            capability: ComparisonCapability::Equality
        }]
    );
    assert_eq!(
        result,
        &InlineType::Parameter {
            owner: fact.declaration.clone(),
            ordinal: 0
        }
    );
    let (_, arguments) = sources(&prepared)
        .into_iter()
        .find(|(origin, _)| origin.declaration.name == ["box key"])
        .unwrap();
    assert!(matches!(arguments, [ast::Type::String, ast::Type::Int]));
}

#[test]
fn unavailable_generic_key_keeps_storage_without_specializing_its_body() {
    use super::super::normalize::concepts::NormalizedComparison;
    let (prepared, _, _) = prepare(
        "closed type Hidden has\n  value of Int\nclosed type Box with any T has\n  value of T\n  supports equality using function box key\ndef box key with any T(from box of Box of (T)) ret Int where T supports equality =\n  return when box.value is box.value\n    is true then\n      yield 1\n    is false then\n      yield 0\ndef main() ret Int =\n  let box be Box {value: Hidden {value: 42}}\n  return box.value.value\n",
    );
    assert!(
        !sources(&prepared)
            .iter()
            .any(|(origin, _)| origin.declaration.name == ["box key"])
    );
    assert!(prepared.concepts.values().any(|c| matches!(
        c.comparison,
        NormalizedComparison::Selected {
            function: None,
            result: ast::Type::Int,
            ..
        }
    )));
}

#[test]
fn original_member_access_and_variant_case_spans_survive_normalization() {
    use rava_core::concepts::{MemberAccess, SourceRepresentation};
    let (prepared, source, _) = prepare(
        "public type Account has\n  name of String\n  and private secret of Int\nclosed type Status is either\n  Active with Account\n  or Idle\ndef main() ret String =\n  let account be Account {name: \"Ana\", secret: 7}\n  let status be Status.Active with account\n  return when status\n    is Status.Active with value then\n      yield value.name\n    is Status.Idle then\n      yield \"idle\"\n",
    );
    let account = prepared
        .source_concepts
        .iter()
        .find(|f| f.declaration.name == ["Account"])
        .unwrap();
    assert!(account.public);
    assert_eq!(account.representation, SourceRepresentation::Ordinary);
    assert_eq!(
        account.members.iter().map(|m| m.access).collect::<Vec<_>>(),
        [MemberAccess::Public, MemberAccess::Owner]
    );
    let status = prepared
        .module
        .variants
        .iter()
        .find(|v| v.name == "Status")
        .unwrap();
    assert_ne!(status.cases[0].span, status.cases[1].span);
    assert!(
        source
            .slice(status.cases[0].span)
            .unwrap()
            .contains("Active")
    );
    assert!(source.slice(status.cases[1].span).unwrap().contains("Idle"));
}

fn projected(
    prepared: &Prepared,
    source: Arc<rava_source::SourceSnapshot>,
    calls: &Calls,
) -> (
    crate::records::Types,
    Vec<rava_core::TypeMetadata>,
    rava_core::concepts::ConceptInput,
) {
    let types =
        crate::records::Types::collect(&prepared.module, std::slice::from_ref(&source)).unwrap();
    let names = prepared
        .module
        .functions
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.clone(), rava_core::FunctionId(i)))
        .collect();
    let span = source.span(0..0).unwrap();
    let metadata =
        super::super::concept_projection::metadata(prepared, &types, &names, span).unwrap();
    let input =
        super::super::concept_projection::input(prepared, &types, &names, &metadata, calls, span)
            .unwrap();
    (types, metadata, input)
}

#[test]
fn complete_projection_is_admitted_by_independent_core_contracts() {
    let (prepared, source, calls) = prepare(
        "closed type Day has\n  ordinal of Int\n  supports order using function day key\ndef day key(from day of Day) ret Int =\n  return day.ordinal\ndef main() ret Int =\n  let day be Day {ordinal: 42}\n  return day.ordinal\n",
    );
    let (types, metadata, input) = projected(&prepared, source.clone(), &calls);
    let names = prepared
        .module
        .functions
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.clone(), rava_core::FunctionId(i)))
        .collect();
    let signatures: Vec<_> = prepared
        .module
        .functions
        .iter()
        .map(|f| crate::Signature {
            parameters: f
                .parameters
                .iter()
                .enumerate()
                .map(|(i, p)| rava_core::Parameter {
                    label: p.label.clone(),
                    register: rava_core::Register(i),
                    ty: types.resolve(&p.ty).unwrap(),
                    span: p.span,
                })
                .collect(),
            result: types.resolve(&f.result).unwrap(),
            effects: 0,
        })
        .collect();
    let functions = prepared
        .module
        .functions
        .iter()
        .enumerate()
        .map(|(i, f)| {
            crate::lower_function(f, &signatures[i], &signatures, &names, &types, (&[], i)).unwrap()
        })
        .collect();
    let program = rava_core::concepts::verify_with_concepts(
        functions,
        types.records,
        types.variants,
        metadata,
        &[source],
        input,
    )
    .unwrap();
    assert!(program.concepts().is_some());
}

#[test]
fn concrete_projection_keeps_unavailable_key_and_parent_plans_unavailable() {
    use rava_core::concepts::{ComparisonSemantics, PlanKind};
    let (prepared, source, calls) = prepare(
        "closed type Hidden has\n  value of Int\nclosed type Box with any T has\n  value of T\n  supports equality using function box key\ndef box key with any T(from box of Box of (T)) ret Int where T supports equality =\n  return 1\ndef main() ret Int =\n  let values be [Box {value: Hidden {value: 42}}]\n  return 0\n",
    );
    let (_, metadata, input) = projected(&prepared, source, &calls);
    let boxed = metadata
        .iter()
        .find(|m| {
            m.nominal
                .as_ref()
                .is_some_and(|n| n.declaration.name == ["Box"])
        })
        .unwrap();
    assert!(matches!(
        boxed.semantics.as_ref().unwrap().comparison,
        ComparisonSemantics::EqualityKey { function: None, .. }
    ));
    for meta in metadata
        .iter()
        .filter(|m| m.ty == boxed.ty || m.role == rava_core::TypeRole::List)
    {
        assert!(
            input
                .comparison_plans
                .iter()
                .filter(|p| p.ty == meta.ty)
                .all(|p| p.kind == PlanKind::None)
        );
    }
}

#[test]
fn managed_carriers_reuse_layouts_and_preserve_existing_plan_ids() {
    use rava_core::Type;
    use rava_core::concepts::templates::{CarrierShape, Context};
    let (prepared, source, calls) = prepare("def main() ret List of Int =\n  return [1, 2, 3]\n");
    let (mut types, mut metadata, mut input) = projected(&prepared, source.clone(), &calls);
    let original = input.comparison_plans.clone();
    let existing_list = metadata
        .iter()
        .find(|m| m.role == rava_core::TypeRole::List)
        .unwrap()
        .ty;
    let shape = CarrierShape::pair(
        CarrierShape::Existing(Type::Bool),
        CarrierShape::list(CarrierShape::Existing(Type::Int)),
    );
    super::super::concept_projection::extend_carriers(
        &mut types,
        &mut metadata,
        &mut input,
        std::slice::from_ref(&shape),
        source.span(0..0).unwrap(),
    )
    .unwrap();
    assert_eq!(
        &input.comparison_plans[..original.len()],
        original.as_slice()
    );
    let context = Context {
        records: &types.records,
        variants: &types.variants,
        metadata: &metadata,
        plans: &input.comparison_plans,
    };
    let ty = context.carrier(&shape).unwrap();
    assert_eq!(context.pair(ty).unwrap(), (Type::Bool, existing_list));
    let counts = (
        types.records.len(),
        types.variants.len(),
        metadata.len(),
        input.comparison_plans.len(),
    );
    super::super::concept_projection::extend_carriers(
        &mut types,
        &mut metadata,
        &mut input,
        &[shape],
        source.span(0..0).unwrap(),
    )
    .unwrap();
    assert_eq!(
        counts,
        (
            types.records.len(),
            types.variants.len(),
            metadata.len(),
            input.comparison_plans.len()
        )
    );
}

#[test]
fn closure_construction_is_bound_to_its_dispatch_case_and_ordered_captures() {
    let (prepared, _, _) = prepare(
        "def main() ret Int =\n  let amount be 40\n  let adjustment be 2\n  let sum be function() ret Int =\n    return amount plus adjustment\n  return call sum()\n",
    );
    let (constructor, recipe) = prepared
        .function_origins
        .iter()
        .find_map(|(name, origin)| {
            if let NormalizedOrigin::Generated(recipe) = origin
                && matches!(recipe.kind, LoweringKind::ClosureConstruct { .. })
            {
                Some((name, recipe))
            } else {
                None
            }
        })
        .unwrap();
    let LoweringKind::ClosureConstruct { case } = recipe.kind else {
        unreachable!()
    };
    assert_eq!(recipe.types.len(), 3);
    assert!(matches!(
        &recipe.types[..2],
        [ast::Type::Int, ast::Type::Int]
    ));
    let NormalizedOrigin::Generated(dispatch) = &prepared.function_origins[&recipe.targets[0]]
    else {
        panic!()
    };
    assert!(matches!(dispatch.kind, LoweringKind::ClosureDispatch));
    let NormalizedOrigin::Source { origin, .. } =
        &prepared.function_origins[&dispatch.targets[case - 1]]
    else {
        panic!()
    };
    assert!(matches!(origin.derivation, SourceDerivation::Lambda { .. }));
    let body = &prepared
        .module
        .functions
        .iter()
        .find(|f| f.name == *constructor)
        .unwrap()
        .statements;
    assert_eq!(body.len(), 1);
    assert!(
        prepared
            .roles
            .iter()
            .any(|(_, role, name)| *role == 0 && name == "closure environment")
    );
}

#[test]
fn different_rules_with_the_same_signature_keep_distinct_targets_and_captures() {
    let (prepared, source, _) = prepare(
        "let lower be 1\nlet upper be 100\nrule above lower for Int =\n  it > lower\nrule below upper for Int =\n  it < upper\ndef main() ret Int =\n  let first be when 42 must satisfy above lower\n    is perfect with result then\n      yield result.value\n    is imperfect with issue then\n      yield 0\n  return when first must satisfy below upper\n    is perfect with result then\n      yield result.value\n    is imperfect with issue then\n      yield 0\n",
    );
    let mut rules = Vec::new();
    for origin in prepared.function_origins.values() {
        let NormalizedOrigin::Generated(recipe) = origin else {
            continue;
        };
        let LoweringKind::RuleCheck {
            rule,
            fingerprint,
            case,
            must,
            ..
        } = &recipe.kind
        else {
            continue;
        };
        assert!(*must);
        assert_eq!(fingerprint.len(), 64);
        // The rule, its generated explanation and evidence, and the dispatch.
        assert_eq!(recipe.targets.len(), 4);
        let NormalizedOrigin::Source { origin, .. } =
            &prepared.function_origins[&recipe.targets[0]]
        else {
            panic!()
        };
        assert_eq!(&origin.declaration, rule);
        let NormalizedOrigin::Generated(dispatch) = &prepared.function_origins[&recipe.targets[3]]
        else {
            panic!()
        };
        assert_eq!(dispatch.targets[*case - 1], recipe.targets[0]);
        let target = prepared
            .module
            .functions
            .iter()
            .find(|f| f.name == recipe.targets[0])
            .unwrap();
        assert_eq!(target.parameters.len(), 2);
        rules.push((rule.clone(), *case));
    }
    assert_eq!(rules.len(), 2);
    assert_ne!(rules[0].0, rules[1].0);
    assert_ne!(rules[0].1, rules[1].1);
    let program = crate::compile(&source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "42\n"
    );
}

#[test]
fn optional_private_paths_stay_in_the_source_owner_and_yield_locally() {
    let (prepared, source, _) = prepare(
        "closed type Secret has\n  amount of Int\ntype Container has\n  inner of Option of Secret\ndef read(value of Option of Container) ret Int =\n  let found be extract path \"inner.amount\" from value\n  return when found\n    is present with amount then\n      yield amount plus 1\n    is absent then\n      yield 1\ndef main() ret Int =\n  let populated be present with Container {inner: present with Secret {amount: 41}}\n  return (call read(value: populated)) plus (call read(value: absent))\n",
    );
    assert!(
        !prepared
            .function_origins
            .values()
            .any(|origin| matches!(origin,
        NormalizedOrigin::Generated(recipe) if matches!(&recipe.kind,
            LoweringKind::Prelude { operation } if operation.starts_with("_extract_path:"))))
    );
    let program = crate::compile(&source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "43\n"
    );
}
