use super::*;

pub(super) const CHILD: &str = "domain Child\npublic type Box with any T has\n  private item of T\ntype Secret has\n  ids of List of Int\npublic type Answer is either\n  Yes\n  or No with Int\nrule positive for Int =\n  it > 0\nalias Positive to Validated of Int by positive\ndef helper() ret Int =\n  return 9\npublic def keep(from secret of Secret) ret Secret =\n  return secret\npublic noun secret names Secret\ndef entries(from secret of Secret) ret List of Int =\n  return secret.ids\npublic members values of Secret use entries\n";

pub(crate) fn graph(
    root: &str,
    child: &str,
    own: Option<&str>,
    standard: &[&str],
) -> ConfiguredModuleSet {
    let selected = standard
        .iter()
        .map(|domain| format!("'{domain}'"))
        .collect::<Vec<_>>()
        .join(",");
    let root_manifest = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n{}[dependencies.Library]\npath='../child/rava.toml'\n[standard]\nmodules=[{selected}]\n",
        if own.is_some() {
            "Child='own.rava'\n"
        } else {
            ""
        }
    );
    let mut root_files = vec![("main.rava", root)];
    if let Some(own) = own {
        root_files.push(("own.rava", own));
    }
    let child_manifest = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Child','Empty']\n[modules]\nChild='main.rava'\nEmpty='empty.rava'\n"
    );
    let context = StandardContext::from_root("/absent-linked-row-standard");
    standard_support::capture(
        vec![
            node("app", &root_manifest, &root_files, &[("Library", 1)]),
            node(
                "child",
                &child_manifest,
                &[("main.rava", child), ("empty.rava", "domain Empty\n")],
                &[],
            ),
        ],
        standard_support::inputs(standard),
        &context,
    )
    .unwrap()
}

fn checked<'a>(
    plan: &'a RowPlan<'_, '_>,
) -> crate::elaboration::checked_rows::CheckedRowSummary<'a> {
    let mut module = rava_syntax::Module::default();
    let mut calls = Calls::default();
    let mut owners = Vec::new();
    for original in plan.sources() {
        let source = original.declarations;
        assert!(source.imports.is_empty());
        module.public.extend(source.public.iter().cloned());
        module.constants.extend(source.constants.iter().cloned());
        module.rules.extend(source.rules.iter().cloned());
        module.nouns.extend(source.nouns.iter().cloned());
        module.members.extend(source.members.iter().cloned());
        module.aliases.extend(source.aliases.iter().cloned());
        module.variants.extend(source.variants.iter().cloned());
        module.records.extend(source.records.iter().cloned());
        module
            .comparisons
            .extend(source.comparisons.iter().cloned());
        module.functions.extend(source.functions.iter().cloned());
        module.tokens.extend(source.tokens.iter().cloned());
        let owner = crate::source_ownership::collect(
            Arc::new(original.source.clone()),
            source,
            original.owner.clone(),
        );
        for declaration in &owner.declarations {
            let key = &declaration.key;
            if key.name.len() != 1 {
                continue;
            }
            let category = match key.kind {
                SymbolKind::Function | SymbolKind::Constant => "value",
                SymbolKind::Rule => "rule",
                SymbolKind::Noun => "noun",
                SymbolKind::Members => "members",
                _ => "type",
            };
            let origin = DeclarationOrigin {
                key: key.clone(),
                public: source
                    .public
                    .contains(&format!("{category}:{}", key.name[0])),
            };
            if matches!(
                key.kind,
                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias
            ) {
                calls.declarations.insert(key.name[0].clone(), origin);
            } else {
                calls
                    .symbols
                    .insert((key.kind, key.name[0].clone()), origin);
            }
        }
        owners.push(owner);
    }
    calls.source_ownership = Some(Ok(Arc::new(
        SourceOwnershipTable::new_row_with_metadata_limit(
            owners,
            vec![],
            plan.originals().row(),
            &[],
            MAXIMUM,
        )
        .unwrap()
        .into_table(),
    )));
    check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        1024 * 1024,
    )
    .unwrap_or_else(|errors| panic!("{errors:#?}"))
}

pub(crate) fn with_row<T>(
    modules: &ConfiguredModuleSet,
    operation: impl FnOnce(
        &RowRoutes<'_, '_, '_>,
        &mut PreparedImports<'_, '_>,
        &CheckedRowStore<'_>,
        usize,
    ) -> T,
) -> T {
    with_owned_row(modules, |routes, mut imports, store, extra| {
        operation(routes, &mut imports, store, extra)
    })
}

pub(crate) fn with_owned_row<T>(
    modules: &ConfiguredModuleSet,
    operation: impl FnOnce(
        &RowRoutes<'_, '_, '_>,
        PreparedImports<'_, '_>,
        &CheckedRowStore<'_>,
        usize,
    ) -> T,
) -> T {
    let schedule = RowSchedule::new(modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let context = StandardContext::from_root("/absent-linked-row-standard");
    let standard = ParsedStandard::new(modules, &context, 0).unwrap();
    let standard_plan = StandardPlan::new(&standard, 0).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let standard_id = standard_owner::check_and_store(&mut store, &standard_plan, 4096).unwrap();
    let mut completed: Vec<(&Digest, StoredDependencyId)> = Vec::new();
    for instance in schedule
        .instances()
        .filter(|i| *i != modules.instances().root())
    {
        let mut rows = Vec::new();
        for plan in plans
            .plans()
            .iter()
            .filter(|plan| plan.originals().row().instance() == instance)
        {
            rows.push(
                store
                    .append(checked(plan), plan.originals(), 16384)
                    .unwrap(),
            );
        }
        let id = store
            .complete_dependency(&schedule, instance, &rows, 16384)
            .unwrap();
        completed.push((instance, id));
    }
    completed.sort_by(|a, b| a.0.cmp(b.0));
    let bindings: Vec<_> = completed.iter().map(|(digest, id)| (*digest, id)).collect();
    let extra = schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes()
        + standard.metadata_bytes()
        + standard_plan.metadata_bytes()
        + size_of::<Vec<(&Digest, StoredDependencyId)>>()
        + completed.capacity() * size_of::<(&Digest, StoredDependencyId)>()
        + size_of::<Vec<(&Digest, &StoredDependencyId)>>()
        + bindings.capacity() * size_of::<(&Digest, &StoredDependencyId)>()
        + standard_id.as_ref().map_or(0, |id| id.metadata_bytes())
        + 16384;
    let plan = plans
        .plans()
        .iter()
        .find(|plan| plan.originals().row().instance() == modules.instances().root())
        .unwrap();
    let routes = RowRoutes::new(&schedule, plan, &store, &bindings, extra).unwrap();
    let imports =
        PreparedImports::new(&routes, &store, &bindings, standard_id.as_ref(), extra).unwrap();
    operation(&routes, imports, &store, extra + store.metadata_bytes())
}

pub(super) fn gate(
    routes: &RowRoutes<'_, '_, '_>,
    imports: &mut PreparedImports<'_, '_>,
    linked: &LinkedRow,
    extra: usize,
) {
    receiver_result(routes, imports, linked, extra).unwrap();
}

pub(super) fn receiver_result(
    routes: &RowRoutes<'_, '_, '_>,
    imports: &mut PreparedImports<'_, '_>,
    linked: &LinkedRow,
    extra: usize,
) -> Result<(), Diagnostic> {
    let at = routes.plan().sources()[0].source.span(0..0).unwrap();
    let mut budget = Budget::package(MAXIMUM, at, "linked row fixture receiver bytes");
    budget.reserve(
        routes.modules().metadata_bytes()
            + routes.metadata_bytes()
            + imports.metadata_bytes()
            + extra
            + linked.metadata_bytes()
            + size_of::<Budget>(),
    )?;
    imports.validate_receiver_for_test(
        linked.calls(),
        &RowAuthorities {
            originals: routes.plan().sources(),
            graph: None,
            example_imports: None,
        },
        &mut budget,
    )
}
