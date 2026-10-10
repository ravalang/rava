//! Completed families retain their original helpers, constants and captures.
use super::*;
use crate::{
    elaboration::checked_rows::{RowAuthorities, check_row_with_imports},
    package::local::{
        all_rows::{
            link::{
                LinkedRow,
                tests::{graph, with_owned_row},
            },
            standard::test_support as standard_support,
        },
        configured_modules::ConfiguredModuleSet,
        snapshots::SnapshotNodeInput,
    },
    standard::StandardContext,
};
const PROJECT: &str = "[project]\nname='task-rows'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
const CHILD_TYPES: &str = "alias JobResult to Outcome of Int because String\nalias Job to Function () ret (JobResult) requires [State]\n";

fn root(body: &str, prefix: &str) -> String {
    format!(
        "domain App\nimport Library.Child as Lib\n{TYPES}{prefix}\ndef main(from noise of Cell of (Int), using workers of TaskAuthority, state state of State) ret Bool requires [{EFFECTS}] =\n{}\n",
        body.lines()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}
fn validate(error: &Diagnostic, modules: &ConfiguredModuleSet) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    for label in &error.labels {
        assert!(modules.discovery().nodes().iter().any(|node| {
            std::iter::once(node.manifest_source())
                .chain(node.files().iter().map(|file| file.source()))
                .any(|source| source.slice(label.span).is_ok())
        }));
    }
}
fn retained_transfer<'roots, 'a, 'm, 'originals>(
    roots: &'roots [TaskFunction<'a, 'm>],
    store: &'a CheckedRowStore<'originals>,
    baseline: usize,
    at: Span,
) -> Transfer<'roots, 'a, 'm, 'originals> {
    let fixed = fixed_workspace();
    let worklist = TaskWorklist::new(baseline + fixed, at).unwrap();
    let arena = TransferScratch::new(baseline + fixed + worklist.metadata_bytes(), at).unwrap();
    Transfer {
        roots,
        store: Some(store),
        worklist,
        arena,
        baseline,
        fixed,
        dynamic: 0,
        observations: Vec::new(),
        memo: Vec::new(),
        empty_types: Vec::new(),
        literal_runs: Vec::new(),
        repeats: Vec::new(),
        aggregate_orders: Vec::new(),
        ordinary_repeats: false,
        key: None,
        function: None,
        generic: None,
        replay: false,
    }
}
fn succeeds(modules: &ConfiguredModuleSet, expected_original_initializers: usize) {
    with_owned_row(modules, |routes, mut imports, store, extra| {
        let prior = store.metadata_bytes();
        let owners: Vec<_> = store
            .views()
            .map(|view| view.checker() as *const _)
            .collect();
        let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
        let baseline = extra + routes.modules().metadata_bytes() + routes.metadata_bytes();
        let (module, calls) = linked.into_parts();
        let summary = check_row_with_imports(
            module,
            calls,
            RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            imports,
            baseline,
        )
        .unwrap_or_else(|errors| panic!("{errors:#?}"));
        let checker = summary.view().checker();
        let roots = local_roots(checker);
        let at = roots.last().unwrap().body().span;
        let retained = baseline + summary.metadata_bytes();
        let report = check(&roots, Some(store), retained, at).unwrap();
        assert!(report.concrete().unwrap().validates(&roots, Some(store)));
        assert!(report.declarations().obligations().is_empty());
        assert!(report.work() > 0 && report.work() <= MAX_WORK);
        if expected_original_initializers > 0 {
            let mut pass = retained_transfer(&roots, store, retained, at);
            pass.seed(at).unwrap();
            pass.settle(at).unwrap();
            assert!(pass.worklist.settled());
            let mut initialized = 0;
            let mut index = 0;
            while let Some(key) = pass.worklist.discovery_key(index) {
                let entry = pass.worklist.view(key).unwrap();
                let function = entry.function();
                if !std::ptr::eq(function.view.checker(), checker)
                    && function.view.checker().names.iter().any(|(name, ordinal)| {
                        name.starts_with("$init:")
                            && function
                                .view
                                .checker()
                                .functions
                                .get(*ordinal)
                                .and_then(Option::as_ref)
                                .is_some_and(|body| std::ptr::eq(body, function.body()))
                    })
                {
                    assert!(entry.result().is_some());
                    initialized += 1;
                }
                index += 1;
            }
            assert!(initialized >= expected_original_initializers);
        }
        assert_eq!(store.metadata_bytes(), prior);
        assert_eq!(
            store
                .views()
                .map(|view| view.checker() as *const _)
                .collect::<Vec<_>>(),
            owners
        );
    });
}

#[test]
fn imported_scalar_capture_keeps_original_binding_despite_equal_parent_id() {
    let child = "domain Child\nlet threshold be 42\npublic def work() ret Outcome of Int because String =\n  return perfect with threshold\n";
    let modules = graph(&root(&submit("[function Lib.work]"), ""), child, None, &[]);
    with_owned_row(&modules, |routes, mut imports, store, extra| {
        let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
        let (module, calls) = linked.into_parts();
        let summary = check_row_with_imports(
            module,
            calls,
            RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            imports,
            extra + routes.modules().metadata_bytes() + routes.metadata_bytes(),
        )
        .unwrap_or_else(|errors| panic!("{errors:#?}"));
        let checker = summary.view().checker();
        let parent = checker
            .functions
            .iter()
            .flatten()
            .find(|f| f.signature.effects & 128 != 0)
            .unwrap();
        let noise = &parent.parameters[0].binding;
        let original = store
            .views()
            .flat_map(|view| view.checker().globals.values())
            .find(|binding| binding.name == "threshold")
            .unwrap();
        assert_eq!(noise.id, original.id);
        assert_ne!(noise.span.file(), original.span.file());
        assert!(matches!(&noise.ty,Ty::Named(name,_) if name=="Cell"));
        let roots = local_roots(checker);
        let report = check(
            &roots,
            Some(store),
            extra + summary.metadata_bytes(),
            parent.span,
        )
        .unwrap();
        assert!(report.concrete().unwrap().validates(&roots, Some(store)));
    });
    succeeds(&modules, 1);
}

#[test]
fn imported_function_constant_and_transitive_scalar_initializer_settle_as_original_closures() {
    let child = "domain Child\nlet threshold be 42\nlet selected be function() ret Outcome of Int because String =\n  return perfect with threshold\npublic def choose() ret Function () ret (Outcome of Int because String) requires [] =\n  return selected\n";
    let body = "let chosen be call Lib.choose()\n".to_owned() + &submit("[chosen]");
    let modules = graph(&root(&body, ""), child, None, &[]);
    succeeds(&modules, 2);
}

#[test]
fn imported_generic_forwarding_keeps_actual_closure_facts_and_original_refusal_spans() {
    let child = "domain Child\npublic def keep with any T(value of T) ret T =\n  return value\n";
    for (name, reject) in [("safe", false), ("local", true)] {
        let body = format!(
            "{SETUP}let selected be call Lib.keep(value:{name})\n{}",
            submit("[selected]")
        );
        let modules = graph(&root(&body, ""), child, None, &[]);
        if reject {
            with_owned_row(&modules, |routes, mut imports, store, extra| {
                let prior = store.metadata_bytes();
                let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
                let (module, calls) = linked.into_parts();
                let error = check_row_with_imports(
                    module,
                    calls,
                    RowAuthorities {
                        originals: routes.plan().sources(),
                        graph: None,
                        example_imports: None,
                    },
                    imports,
                    extra + routes.modules().metadata_bytes() + routes.metadata_bytes(),
                )
                .err()
                .unwrap()
                .remove(0);
                assert_eq!(
                    error.explanation.as_ref().unwrap().reason,
                    Reason::TaskCapture
                );
                validate(&error, &modules);
                assert_eq!(store.metadata_bytes(), prior);
            });
        } else {
            succeeds(&modules, 0);
        }
    }
}

fn node(
    name: &str,
    manifest: &str,
    files: &[(&str, &str)],
    edges: &[(&str, u32)],
) -> SnapshotNodeInput {
    SnapshotNodeInput {
        manifest: SourceStore::default()
            .add(
                format!("/retained/{name}/rava.toml"),
                manifest.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap()
            .as_ref()
            .clone(),
        files: files
            .iter()
            .map(|(path, text)| {
                (
                    (*path).to_owned(),
                    SourceStore::default()
                        .add(
                            format!("/retained/{name}/{path}"),
                            text.as_bytes(),
                            SourceLimit::default(),
                        )
                        .unwrap()
                        .as_ref()
                        .clone(),
                )
            })
            .collect(),
        local_edges: edges
            .iter()
            .map(|(name, index)| ((*name).to_owned(), *index))
            .collect(),
    }
}
fn family(root: &str, first: &str, second: &str) -> ConfiguredModuleSet {
    let other = if crate::package::local::all_rows::test_support::semantic_target()
        == "aarch64-apple-darwin"
    {
        "aarch64-unknown-linux-gnu"
    } else {
        "aarch64-apple-darwin"
    };
    let parent = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Library]\npath='../child/rava.toml'\n"
    );
    let child = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Child']\n[modules]\nChild='main.rava'\n[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='selected'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='foreign'\ntarget='{other}'\nfeatures=[]\nprofile='development'\n[build.modules.Child]\nalternatives=[{{configuration='selected',path='main.rava'}},{{configuration='foreign',path='other.rava'}}]\n",
        crate::package::local::all_rows::test_support::semantic_target()
    );
    standard_support::capture(
        vec![
            node("app", &parent, &[("main.rava", root)], &[("Library", 1)]),
            node(
                "child",
                &child,
                &[("main.rava", first), ("other.rava", second)],
                &[],
            ),
        ],
        vec![],
        &StandardContext::from_root("/absent-task-family-standard"),
    )
    .unwrap()
}
fn factory(local: bool) -> String {
    let body = if local {
        "let payload be call new cell(value:42,using:state)\n  return function() ret JobResult requires [State] =\n    return perfect with call read cell(from:payload)"
    } else {
        "return function() ret JobResult requires [State] =\n    return perfect with 42"
    };
    format!(
        "domain Child\n{CHILD_TYPES}def helper(using state of State) ret Job requires [State] =\n  {body}\npublic def make(using state of State) ret Job requires [State] =\n  return call helper(using:state)\n"
    )
}

#[test]
fn every_imported_family_member_keeps_its_same_spelled_private_helper_and_inactive_capture() {
    let body = "let selected be call Lib.make(using:state)\n".to_owned() + &submit("[selected]");
    let app = root(&body, "def helper() ret Int =\n  return 99\n");
    let safe = factory(false);
    let unsafe_child = factory(true).replace('\n', "\r\n");
    succeeds(&family(&app, &safe, &safe), 0);
    let modules = family(&app, &safe, &unsafe_child);
    with_owned_row(&modules, |routes, mut imports, store, extra| {
        let prior = store.metadata_bytes();
        let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
        let (module, calls) = linked.into_parts();
        let errors = check_row_with_imports(
            module,
            calls,
            RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            imports,
            extra + routes.modules().metadata_bytes() + routes.metadata_bytes(),
        )
        .err()
        .unwrap();
        let error = &errors[0];
        assert_eq!(
            error.explanation.as_ref().unwrap().reason,
            Reason::TaskCapture
        );
        validate(error, &modules);
        let originals = modules
            .discovery()
            .nodes()
            .iter()
            .flat_map(|node| node.files())
            .find(|file| file.source().text() == unsafe_child)
            .unwrap()
            .source();
        assert!(
            error
                .labels
                .iter()
                .any(|label| !label.primary && originals.slice(label.span).is_ok())
        );
        assert_eq!(store.metadata_bytes(), prior);
    });
}

#[test]
fn captured_standard_worker_composes_with_the_same_completed_store() {
    let source = format!(
        "domain App\nimport Rava.String as Strings\ndef main(using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =\n  let work be function() ret Outcome of Nat because String =\n    return perfect with call Strings.scalar count(of:\"é\")\n  {}\n",
        submit("[work]").replace('\n', "\n  ")
    );
    let modules = graph(&source, "domain Child\n", None, &["Rava.String"]);
    succeeds(&modules, 0);
}
