//! Whole-source concept contracts through normalization, admission and execution.
use rava_compiler::package::Package;
use rava_core::{
    FunctionId, Operation, VerifiedProgram,
    concepts::{FunctionOrigin, GeneratedRecipe, HelperOperation},
};
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore, diagnostic::FactValue};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const COLLECTIONS: &str = include_str!("fixtures/concepts/collections.rava");
const GENERIC: &str = include_str!("fixtures/concepts/generic-recursion.rava");
const VALIDATED: &str = include_str!("fixtures/concepts/validated-storage.rava");
const ORDER: &str = include_str!("fixtures/concepts/operand-order.rava");
const FAULT: &str = include_str!("fixtures/concepts/key-fault-order.rava");
const SAME: &str = include_str!("fixtures/concepts/same-handle-key.rava");
const TRANSFER: &str = include_str!("fixtures/concepts/immutable-transfer.rava");

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(
            "concept-qualification.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
}
fn compile(text: &str) -> VerifiedProgram {
    rava_compiler::compile(&source(text)).unwrap_or_else(|e| panic!("{text}\n{e:#?}"))
}
fn output(program: &VerifiedProgram) -> String {
    rava_reference::execute(program, Default::default())
        .unwrap()
        .output
}
fn reject(text: &str, code: &str) -> Diagnostic {
    let snapshot = source(text);
    let errors = rava_compiler::compile(&snapshot).unwrap_err();
    let error = errors
        .into_iter()
        .find(|e| e.code == code)
        .unwrap_or_else(|| panic!("Expected {code}: {text}"));
    assert!(error.labels.iter().any(|label| label.primary));
    for label in &error.labels {
        assert_eq!(label.span.file(), snapshot.file());
        assert_eq!(label.span.revision(), snapshot.revision());
        snapshot.slice(label.span).unwrap();
    }
    error
}

#[test]
fn complete_selected_collections_keep_their_declared_meaning() {
    let program = compile(COLLECTIONS);
    assert_eq!(
        output(&program),
        format!("[{}]\n", vec!["true"; 20].join(", "))
    );
    let admitted = program.concepts().unwrap();
    let operations = (0..program.functions().len())
        .filter_map(|index| match admitted.origin(FunctionId(index)).unwrap() {
            FunctionOrigin::Generated {
                recipe: GeneratedRecipe::Comparison(recipe),
            } => match recipe.operation {
                HelperOperation::Collection(op) => Some(op),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    use rava_core::CollectionOp::*;
    for expected in [
        SetFromList,
        SetUnion,
        SetIntersection,
        SetDifference,
        Contains,
        DictionaryFromPairs,
        DictionaryLookup,
        CheckedDictionary,
        OrderedValues,
        OrderedEntries,
        Group,
        Unique,
        SortAscending,
        SortDescending,
    ] {
        assert!(
            operations.contains(&expected),
            "missing selected helper: {expected:?}"
        );
    }
}

#[test]
fn generic_permutations_phantom_parameters_and_structural_recursion_execute() {
    assert_eq!(output(&compile(GENERIC)), "true\n");
}

#[test]
fn owner_factories_reuse_exact_validation_evidence() {
    assert_eq!(output(&compile(VALIDATED)), "true\n");
    reject(
        &VALIDATED.replace("Amount { value: value }", "Amount { value: 42 }"),
        "E_TYPE",
    );
    let other = format!("rule nonnegative for Int =\n  it >= 0\n{VALIDATED}")
        .replace("42 must satisfy positive", "42 must satisfy nonnegative");
    reject(&other, "E_TYPE");
    let different = format!("rule named for String =\n  it is \"42\"\n{VALIDATED}")
        .replace("42 must satisfy positive", "\"42\" must satisfy named");
    reject(&different, "E_TYPE");
}

fn original_name(program: &VerifiedProgram, function: FunctionId) -> Option<String> {
    match program.concepts().unwrap().origin(function).unwrap() {
        FunctionOrigin::Source(source) => Some(source.declaration.name.join(" ")),
        _ => None,
    }
}

#[test]
fn lowered_operands_and_selected_keys_have_exact_written_call_order() {
    let program = compile(ORDER);
    assert_eq!(output(&program), "true\n");
    let main = program
        .functions()
        .iter()
        .enumerate()
        .find(|(i, _)| original_name(&program, FunctionId(*i)).as_deref() == Some("main"))
        .unwrap()
        .1;
    let operands = main
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match &i.operation {
            Operation::Call { function, .. } => original_name(&program, *function),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(operands, ["left operand", "right operand"]);
    let selected = program.functions().iter().find(|f| {
        f.blocks.iter().flat_map(|b| &b.instructions).any(|i| matches!(&i.operation,
            Operation::Call { function, .. } if original_name(&program,*function).as_deref() == Some("token key")))
    }).unwrap();
    let calls = selected
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match &i.operation {
            Operation::Call {
                function,
                arguments,
            } if original_name(&program, *function).as_deref() == Some("token key") => {
                Some(arguments.clone())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        calls,
        [
            vec![selected.parameters[0].register],
            vec![selected.parameters[1].register]
        ]
    );
}

#[test]
fn same_handle_comparison_executes_the_key_and_retains_its_fault_site() {
    let program = compile(SAME);
    let error = rava_reference::execute(
        &program,
        rava_reference::Config {
            instructions: 200,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        matches!(&error.failure, rava_reference::Failure::Limit(limit) if limit.resource == "reference instruction")
    );
    let location = error.location.unwrap();
    assert_eq!(
        original_name(&program, FunctionId(location.function)).as_deref(),
        Some("token key")
    );
    let span = error.diagnostic(&program).labels[0].span;
    let snapshot = program.source(span).unwrap();
    assert!(snapshot.slice(span).unwrap().contains("token key"));
    assert_eq!(snapshot.text(), SAME);
}

#[test]
fn left_key_resource_fault_precedes_right_divergence_at_original_expression() {
    let program = compile(FAULT);
    let mut config = rava_reference::Config {
        instructions: 1000,
        ..Default::default()
    };
    config.runtime.bits = 32;
    let error = rava_reference::execute(&program, config).unwrap_err();
    assert!(
        matches!(&error.failure, rava_reference::Failure::Runtime(_)),
        "{error:?}"
    );
    assert!(error.to_string().contains("integer"), "{error:?}");
    let diagnostic = error.diagnostic(&program);
    let span = diagnostic
        .labels
        .iter()
        .find(|label| label.primary)
        .unwrap()
        .span;
    assert_eq!(
        program.source(span).unwrap().slice(span).unwrap(),
        "65536 times 65536"
    );
}

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Project(PathBuf);
impl Project {
    fn new(model: &str, app: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-concept-qualification-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("rava.toml"), "[project]\nname='concepts'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n").unwrap();
        fs::write(root.join("model.rava"), model).unwrap();
        fs::write(root.join("app.rava"), app).unwrap();
        Self(root)
    }
    fn load(&self) -> Package {
        Package::load(&self.0.join("rava.toml")).unwrap()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const MODEL: &str = "domain Model\npublic closed type Box with any Item has\n  value of Item\npublic alias IntBox to Box of (Int)\npublic type Envelope has\n  box of IntBox\npublic def make() ret Envelope =\n  return Envelope {box: Box {value: 42}}\npublic def read(from value of Envelope) ret Int =\n  return value.box's value\n";

#[test]
fn multi_module_generic_access_uses_owner_factories_and_original_consumer_spans() {
    let app = "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.read(from: call M.make())\n";
    assert_eq!(
        output(&Project::new(MODEL, app).load().compile(None).unwrap()),
        "42\n"
    );
    for (result, expression) in [
        ("M.IntBox", "M.IntBox {value: 7}"),
        ("Int", "value.box.value"),
        ("Int", "value.box's value"),
        (
            "Int",
            "when value.box\n    has fields (value as amount) then\n      yield amount",
        ),
        ("Option of Int", "extract path \"box.value\" from value"),
        (
            "List of Int",
            "from [value] as item\n    then transform each to item.box.value as amount",
        ),
    ] {
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret {result} =\n  let value be call M.make()\n  return {expression}\n"
        );
        let project = Project::new(MODEL, &app);
        let package = project.load();
        let errors = package.compile(None).unwrap_err();
        let error = errors
            .iter()
            .find(|e| e.code == "E_PRIVATE")
            .unwrap_or_else(|| panic!("{app}\n{errors:#?}"));
        let primary = error.labels.iter().find(|l| l.primary).unwrap();
        assert_eq!(
            primary.span.file(),
            package.modules[&rava_source::identity::ModuleIdentity::Project {
                domain: "App".into()
            }]
                .source
                .file()
        );
        package.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "App".into(),
        }]
            .source
            .slice(primary.span)
            .unwrap();
    }
}

#[test]
fn closed_and_private_variant_aliases_keep_their_owner_boundary() {
    for declaration in ["public closed type Choice", "type Choice"] {
        let model = format!(
            "domain Model\n{declaration} is either\n  Hidden with Int\n  or Empty\npublic alias PublicChoice to Choice\npublic def make() ret PublicChoice =\n  return Choice.Hidden with 42\npublic def read(from value of PublicChoice) ret Int =\n  return when value\n    is Choice.Hidden with number then\n      yield number\n    is Choice.Empty then\n      yield 0\n"
        );
        let app = "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.read(from: call M.make())\n";
        assert_eq!(
            output(&Project::new(&model, app).load().compile(None).unwrap()),
            "42\n"
        );
        for (result, expression) in [
            ("M.PublicChoice", "M.PublicChoice.Hidden with 1"),
            (
                "Int",
                "when value\n    is M.PublicChoice.Hidden with number then\n      yield number\n    otherwise\n      yield 0",
            ),
        ] {
            let app = format!(
                "domain App\nimport Model as M\ndef main() ret {result} =\n  let value be call M.make()\n  return {expression}\n"
            );
            let errors = Project::new(&model, &app).load().compile(None).unwrap_err();
            assert!(errors.iter().any(|e| e.code == "E_PRIVATE"), "{errors:#?}");
        }
    }
}

#[test]
fn invalid_generic_keys_and_applied_targets_fail_before_execution() {
    let prefix = "closed type Box with any A, B has\n  value of A\n  supports equality using function box key\n";
    for signature in [
        "with any T(from box of Box of (T, T)) ret Int",
        "with any T(from box of Box of (Int, T)) ret Int",
        "with any T, U(from box of Box of (List of T, U)) ret Int",
        "with any T, U, V(from box of Box of (T, U)) ret Int",
    ] {
        reject(
            &format!(
                "{prefix}def box key {signature} =\n  return 0\ndef main() ret Int =\n  return 42\n"
            ),
            "E_TYPE",
        );
    }
    reject(
        "closed type Box with any T has\n  value of T\nalias IntBox to Box of (Int)\nIntBox supports equality using function key\ndef key(from box of IntBox) ret Int =\n  return box.value\ndef main() ret Int =\n  return 42\n",
        "E_TYPE",
    );
}

#[test]
fn unavailable_concrete_comparison_keeps_ordinary_construction_legal() {
    let source = "closed type Hidden has\n  value of Int\nclosed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret T where T supports equality =\n  return box.value\ndef main() ret Int =\n  let box be Box {value: Hidden {value: 42}}\n  return box.value.value\n";
    assert_eq!(output(&compile(source)), "42\n");
    reject(
        &source
            .replace("def main() ret Int", "def main() ret Bool")
            .replace("return box.value.value", "return box is box"),
        "E_TYPE",
    );
}

#[test]
fn expanding_comparison_obligations_stop_at_the_existing_limit() {
    let source = "type Expanding with any T is either\n  End\n  or More with Expanding of (List of T)\ndef main() ret Int =\n  return 42\n";
    assert_eq!(output(&compile(source)), "42\n");
    let compared = source.replace("def main()", "def same(left of Expanding of (Int), right of Expanding of (Int)) ret Bool =\n  return left is right\ndef main()");
    reject(&compared, "E_LIMIT");
}

#[test]
fn selected_cycles_retain_structured_chains_through_full_compilation() {
    for prefix in [
        "closed type A has\n  value of Int\n  supports equality using function key\ndef key(from a of A) ret A =\n  return a\n",
        "closed type A has\n  value of Int\n  supports equality using function a key\nclosed type B has\n  value of Int\n  supports equality using function b key\ndef a key(from a of A) ret B =\n  return B {value: a.value}\ndef b key(from b of B) ret A =\n  return A {value: b.value}\n",
        "type R has\n  value of A\nclosed type A has\n  value of Int\n  supports equality using function key\ndef key(from a of A) ret R =\n  return R {value: a}\n",
        "closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int where T supports equality =\n  return 0\ntype R has\n  value of Option of Box of (R)\ndef same(left of R, right of R) ret Bool =\n  return left is right\n",
    ] {
        let error = reject(
            &format!("{prefix}def main() ret Int =\n  return 42\n"),
            "E_TYPE",
        );
        assert!(error.explanation.unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Cycle { kind, nodes } if kind == "selected comparison capability" && !nodes.is_empty())));
    }
}

#[test]
fn ignored_immutable_storage_compares_while_hidden_identity_storage_rejects() {
    let source = "closed type Hidden has\n  value of Int\nclosed type Box with any T has\n  ignored of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int =\n  return 0\ndef main() ret Bool =\n  let a be Box {ignored: Hidden {value: 1}}\n  let b be Box {ignored: Hidden {value: 2}}\n  return a is b\n";
    assert_eq!(output(&compile(source)), "true\n");
    for ty in [
        "Cell of Int",
        "Stream of (Int, String)",
        "Function () ret (Int) requires []",
    ] {
        reject(
            &format!(
                "alias Storage to {ty}\ntype Layer has\n  hidden of Storage\nclosed type Box has\n  ignored of Layer\n  supports equality using function key\ndef key(from box of Box) ret Int =\n  return 0\ndef main() ret Int =\n  return 42\n"
            ),
            "E_TYPE",
        );
    }
}

#[test]
fn immutable_concepts_transfer_and_hidden_cell_captures_remain_local() {
    let transferred = rava_reference::execute_with_requests(
        &compile(TRANSFER),
        Default::default(),
        vec![rava_host::Request {
            file_policy: None,
            provider: None,
            name: "workers".into(),
            kind: rava_host::Kind::TaskAuthority,
            root: None,
            maximum: 1,
            persistence: rava_host::Persistence::Accepted,
        }],
    )
    .unwrap();
    assert_eq!(transferred.output, "42\n");
    let text = "closed type Parcel with any Item has\n  payload of Item\nalias LocalParcel to Parcel of (Cell of (Int))\ndef main(using workers of TaskAuthority, state state of State) ret Bool requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  let parcel as LocalParcel be Parcel {payload: call new cell(value: 42, using: state)}\n  let work be function() ret Outcome of Int because String requires [State] =\n    return perfect with call read cell(from: parcel.payload)\n  return when call run tasks(in: [work], maximum: 1, using: workers)\n    is perfect with _ then\n      yield true\n    is imperfect with _ then\n      yield false\n";
    let error = reject(text, "E_RESOURCE");
    assert_eq!(error.rule, Some("R058"));
}

#[test]
fn package_comparison_carriers_retain_original_rava_call_sites() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/concepts/day-planning/rava.toml");
    let package = Package::load(&manifest).unwrap();
    let program = package.compile(None).unwrap();
    assert_eq!(output(&program), "true\n");
    assert_eq!(program.sources().len(), 2);
    let application = &package.modules[&rava_source::identity::ModuleIdentity::Project {
        domain: "Application".into(),
    }]
        .source;
    let mut carriers = 0;
    for (name, span) in program
        .records()
        .iter()
        .map(|r| (&r.name, r.span))
        .chain(program.variants().iter().map(|v| (&v.name, v.span)))
    {
        if name.starts_with("RavaComparisonCarrier") {
            carriers += 1;
            assert_eq!(span.file(), application.file());
            assert_eq!(span.revision(), application.revision());
            let original = application.slice(span).unwrap();
            assert!(original.contains("unique values"), "{original:?}");
        }
    }
    assert!(
        carriers > 0,
        "fixture must generate new comparison carrier layouts"
    );
    assert!(
        program
            .sources()
            .iter()
            .all(|source| source.name().ends_with(".rava"))
    );
}
