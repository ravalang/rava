use super::*;
use crate::{
    elaboration::checked_rows::{RowAuthorities, check_complete_row},
    standard_intrinsics::{Calls, DeclarationOrigin},
};
use rava_core::source_ownership::{AdmittedSourceModule, SourceOwnershipTable};
use rava_source::identity::SymbolKind;

fn library(domain: &str) -> String {
    format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['{domain}']\n[modules]\n'{domain}'='main.rava'\n"
    )
}
fn complete<'a, 'captured: 'a>(
    store: &mut CheckedRowStore<'a>,
    modules: &ConfiguredModuleSet,
    schedule: &RowSchedule<'captured>,
    plan: &'a RowPlan<'a, 'captured>,
) -> StoredDependencyId {
    assert_eq!(plan.sources().len(), 1);
    let common = &plan.sources()[0];
    let original = &plan.originals().sources()[0];
    let owned = crate::source_ownership::collect(
        Arc::new(common.source.clone()),
        common.declarations,
        common.owner.clone(),
    );
    let mut calls = Calls::default();
    for declaration in &owned.declarations {
        if declaration.key.kind == SymbolKind::Function {
            calls.symbols.insert(
                (SymbolKind::Function, declaration.key.name[0].clone()),
                DeclarationOrigin {
                    key: declaration.key.clone(),
                    public: common
                        .declarations
                        .public
                        .contains(&format!("value:{}", declaration.key.name[0])),
                },
            );
        }
    }
    let selected = configuration(Some("left"));
    let selection = modules
        .content()
        .select(&selected, MAX_METADATA_BYTES)
        .unwrap();
    // Selection admission covers the complete graph; only the child row below
    // is checked and stored as the dependency used by the route assertion.
    let mut owners = vec![owned];
    let mut assertions = vec![AdmittedSourceModule {
        module: common.owner.clone(),
        relative_path: original.content().path().into(),
        length: common.source.text().len(),
        source_digest: original.content().digest().clone(),
    }];
    for content in selection.sources() {
        if std::ptr::eq(content, original.content()) {
            continue;
        }
        let original = schedule.original_for(content).unwrap();
        let source = original.captured().source();
        let rava_source::package_identity::ModuleOwner::Local { instance } =
            &content.module().owner
        else {
            panic!("this dependency fixture contains only local sources")
        };
        let owner = ModuleIdentity::Local {
            instance: instance.as_str().into(),
            domain: content.module().domain.clone(),
        };
        let module = rava_syntax::parse(source).unwrap();
        owners.push(crate::source_ownership::collect(
            Arc::new(source.clone()),
            &module,
            owner.clone(),
        ));
        assertions.push(AdmittedSourceModule {
            module: owner,
            relative_path: content.path().into(),
            length: source.text().len(),
            source_digest: content.digest().clone(),
        });
    }
    assert_eq!(assertions.len(), selection.sources().count());
    calls.source_ownership = Some(Ok(Arc::new(
        SourceOwnershipTable::new_selected_with_metadata_limit(
            owners,
            vec![],
            &selection,
            &assertions,
            MAX_METADATA_BYTES,
        )
        .unwrap(),
    )));
    let summary = check_complete_row(
        common.declarations.clone(),
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        16384,
    )
    .unwrap();
    let row = store.append(summary, plan.originals(), 16384).unwrap();
    store
        .complete_dependency(schedule, plan.originals().row().instance(), &[row], 16384)
        .unwrap()
}
fn package(code: &str, own: bool, standard: bool) -> ConfiguredModuleSet {
    let extra = if own {
        "'Rava.String'='own.rava'\n"
    } else {
        ""
    };
    let trailing = format!(
        "[dependencies.Rava]\npath='../child/rava.toml'\n{}",
        if standard {
            "[standard]\nmodules=['Rava.String']\n"
        } else {
            ""
        }
    );
    let app = layout(extra, &trailing);
    let mut files = vec![("left.rava", SOURCE), ("right.rava", code)];
    if own {
        files.push(("own.rava", "domain Rava.String\n"));
    }
    captured(
        vec![
            node("app", &app, &files, &[("Rava", 1)]),
            node(
                "child",
                &library("String"),
                &[("main.rava", "domain String\n")],
                &[],
            ),
        ],
        Some("left"),
    )
}
#[test]
fn direct_child_handle_binds_an_empty_exported_module_and_exact_original_edge() {
    let modules = package("domain App\nimport Rava.String as Strings\n", false, false);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let child = &plans.plans()[0];
    let app = plans.plans().last().unwrap();
    let mut store = store(&modules);
    let missing = RowRoutes::new(&schedule, app, &store, &[], extra(&parsed, &plans))
        .err()
        .unwrap();
    assert_eq!(missing.code, "E_IMPORT");
    assert!(
        missing
            .notes
            .iter()
            .any(|note| note.contains("Complete every"))
    );
    assert_eq!(missing.labels.len(), 2);
    validate(&missing, &modules);
    let handle = complete(&mut store, &modules, &schedule, child);
    let handles = [(child.originals().row().instance(), &handle)];
    let routes = RowRoutes::new(&schedule, app, &store, &handles, extra(&parsed, &plans)).unwrap();
    let import = routes.alias(0, "Strings").unwrap();
    assert_eq!(
        import.branch(),
        crate::package::local::imports::ImportBranch::Dependency
    );
    let RowTarget::Dependency {
        _dependency: dependency,
        module,
    } = import.target()
    else {
        panic!()
    };
    assert_eq!(module, child.sources()[0].owner);
    assert_eq!(
        store
            .instance(dependency, import.original().domain_span)
            .unwrap(),
        handles[0].0
    );
    assert_eq!(
        import.binding(),
        Some(modules.discovery().edges()[0].origin().span())
    );
    let ModuleIdentity::Local { instance, domain } = module else {
        panic!()
    };
    let measured = size_of::<RowRoutes<'_, '_, '_>>()
        + routes.imports.capacity() * size_of::<RowImport<'_>>()
        + routes._by_alias.capacity() * size_of::<usize>()
        + routes.ranges.capacity() * size_of::<Range<usize>>()
        + routes.order.capacity() * size_of::<usize>()
        + instance.capacity()
        + domain.capacity();
    assert_eq!(routes.metadata_bytes(), measured);
    let baseline = modules.metadata_bytes() + schedule.metadata_bytes() + store.metadata_bytes();
    let exact = MAX_METADATA_BYTES - baseline - routes.peak_metadata_bytes();
    RowRoutes::new(&schedule, app, &store, &handles, exact).unwrap();
    assert_eq!(
        RowRoutes::new(&schedule, app, &store, &handles, exact + 1)
            .err()
            .unwrap()
            .code,
        "E_LIMIT"
    );
    let other_store = super::store(&modules);
    let error = RowRoutes::new(
        &schedule,
        app,
        &other_store,
        &handles,
        extra(&parsed, &plans),
    )
    .err()
    .unwrap();
    validate(&error, &modules);
    assert_eq!(error.code, "E_METADATA");
    let error = RowRoutes::new(
        &schedule,
        app,
        &store,
        &[handles[0], handles[0]],
        extra(&parsed, &plans),
    )
    .err()
    .unwrap();
    validate(&error, &modules);
}
#[test]
fn all_module_branch_collisions_are_detected_before_requesting_a_child_handle() {
    for (own, standard, candidates) in [(true, false, 2), (false, true, 2), (true, true, 3)] {
        let modules = package("domain App\nimport Rava.String as Strings\n", own, standard);
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
        let store = store(&modules);
        let error = RowRoutes::new(
            &schedule,
            plans.plans().last().unwrap(),
            &store,
            &[],
            extra(&parsed, &plans),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_IMPORT");
        assert!(error.message.contains("several"));
        assert_eq!(error.labels.len(), 1 + candidates);
        validate(&error, &modules);
    }
}
#[test]
fn unexported_transitive_and_unadmitted_domains_do_not_create_a_branch() {
    for imported in [
        "Rava.Hidden",
        "Rava.Unknown.String",
        "Leaf.String",
        "Rava.String",
    ] {
        let app = layout("", "[dependencies.Child]\npath='../child/rava.toml'\n");
        let child = format!(
            "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n[standard]\nmodules=['Rava.String']\n",
            library("Child")
        );
        let code = format!("domain App\nimport {imported} as Rejected\n");
        let modules = captured(
            vec![
                node(
                    "app",
                    &app,
                    &[("left.rava", SOURCE), ("right.rava", &code)],
                    &[("Child", 1)],
                ),
                node(
                    "child",
                    &child,
                    &[("main.rava", "domain Child\n")],
                    &[("Leaf", 2)],
                ),
                node(
                    "leaf",
                    &library("String"),
                    &[("main.rava", "domain String\n")],
                    &[],
                ),
            ],
            Some("left"),
        );
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
        let store = store(&modules);
        let error = RowRoutes::new(
            &schedule,
            plans.plans().last().unwrap(),
            &store,
            &[],
            extra(&parsed, &plans),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_IMPORT");
        validate(&error, &modules);
    }
}
#[test]
fn equal_physical_aliases_share_an_instance_while_same_domains_keep_distinct_instances() {
    for different in [false, true] {
        let app = layout(
            "",
            "[dependencies.One]\npath='../one/rava.toml'\n[dependencies.Other]\npath='../other/rava.toml'\n",
        );
        let code = "domain App\nimport One.Library as First\nimport Other.Library as Second\n";
        let second = if different {
            "domain Library\npublic def answer() ret Int =\n  return 43\n"
        } else {
            "domain Library\npublic def answer() ret Int =\n  return 42\n"
        };
        let modules = captured(
            vec![
                node(
                    "app",
                    &app,
                    &[("left.rava", SOURCE), ("right.rava", code)],
                    &[("One", 1), ("Other", 2)],
                ),
                node(
                    "one",
                    &library("Library"),
                    &[(
                        "main.rava",
                        "domain Library\npublic def answer() ret Int =\n  return 42\n",
                    )],
                    &[],
                ),
                node("other", &library("Library"), &[("main.rava", second)], &[]),
            ],
            Some("left"),
        );
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
        let root = modules.instances().root();
        let mut store = store(&modules);
        let mut handles = Vec::new();
        for plan in plans
            .plans()
            .iter()
            .filter(|plan| plan.originals().row().instance() != root)
        {
            handles.push((
                plan.originals().row().instance(),
                complete(&mut store, &modules, &schedule, plan),
            ));
        }
        handles.sort_unstable_by_key(|(instance, _)| *instance);
        assert_eq!(handles.len(), if different { 2 } else { 1 });
        let completed: Vec<_> = handles
            .iter()
            .map(|(instance, handle)| (*instance, handle))
            .collect();
        let app = plans.plans().last().unwrap();
        let routes =
            RowRoutes::new(&schedule, app, &store, &completed, extra(&parsed, &plans)).unwrap();
        let RowTarget::Dependency { module: first, .. } =
            routes.alias(0, "First").unwrap().target()
        else {
            panic!()
        };
        let RowTarget::Dependency { module: second, .. } =
            routes.alias(0, "Second").unwrap().target()
        else {
            panic!()
        };
        assert_eq!(first == second, !different);
        assert_ne!(
            routes.alias(0, "First").unwrap().binding(),
            routes.alias(0, "Second").unwrap().binding()
        );
        if different {
            let substituted = [(completed[0].0, completed[1].1), completed[1]];
            let error =
                RowRoutes::new(&schedule, app, &store, &substituted, extra(&parsed, &plans))
                    .err()
                    .unwrap();
            assert_eq!(error.code, "E_MANIFEST");
            validate(&error, &modules);
        } else {
            assert_eq!(
                modules
                    .normalized()
                    .physical_nodes(completed[0].0)
                    .unwrap()
                    .len(),
                2
            );
        }
    }
}
