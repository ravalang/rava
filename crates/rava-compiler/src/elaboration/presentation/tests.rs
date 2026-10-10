use super::*;
use crate::{
    package::{Package, local},
    standard::StandardContext,
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn complete_rows_present_original_local_and_imported_alias_names() {
    use crate::package::local::all_rows::link::tests::{graph, with_row};
    let root = "domain App\r\n# café\r\nimport Library.Child as First\r\nimport Library.Child as Second\r\npublic def keep(value of Second.Box) ret First.Box =\r\n  return value\r\n";
    let child = "domain Child\npublic type Box has\n  item of Int\n";
    let modules = graph(root, child, None, &[]);
    with_row(&modules, |routes, imports, _, extra| {
        let linked =
            crate::package::local::all_rows::link::LinkedRow::new(routes, imports, extra).unwrap();
        let names = linked.calls().presentation.as_ref().unwrap();
        let source = routes.plan().sources()[0].source;
        let key = names
            .symbols
            .entries()
            .find(|(_, key)| key.kind == SymbolKind::Record && key.name == ["Box"])
            .unwrap()
            .1;
        for alias in ["First", "Second"] {
            let written = format!("{alias}.Box");
            let start = source.text().find(&written).unwrap();
            let span = source.span(start..start + written.len()).unwrap();
            assert_eq!(names.prefix(key, span).unwrap(), alias);
            let spelling = names.symbols.spelling(key).unwrap();
            let p = Presentation::prepare(context(names), span, &[], &[spelling]).unwrap();
            assert_eq!(p.name(spelling).unwrap(), written);
            assert_eq!(source.slice(span).unwrap(), written);
        }
        let (spelling, local) = names
            .symbols
            .entries()
            .find(|(_, key)| key.kind == SymbolKind::Function && key.name == ["keep"])
            .unwrap();
        let start = source.text().find("keep").unwrap();
        let span = source.span(start..start + 4).unwrap();
        assert_eq!(names.prefix(local, span).unwrap(), "");
        let p = Presentation::prepare(context(names), span, &[], &[spelling]).unwrap();
        assert_eq!(p.name(spelling).unwrap(), "keep");
    });
}

fn resolved_backing(ty: &Ty) -> usize {
    match ty {
        Ty::Named(name, args) => {
            name.capacity()
                + args.capacity() * size_of::<Ty>()
                + args.iter().map(resolved_backing).sum::<usize>()
        }
        Ty::Function(args, result, _) => {
            args.capacity() * size_of::<(String, Ty)>()
                + args
                    .iter()
                    .map(|(name, ty)| name.capacity() + resolved_backing(ty))
                    .sum::<usize>()
                + size_of::<Ty>()
                + resolved_backing(result)
        }
        _ => 0,
    }
}

#[test]
fn admitted_resolution_counts_actual_five_and_seventy_argument_capacities() {
    use crate::package::interface::admission::Budget;
    let source = rava_source::SourceStore::default()
        .add(
            "resolve-λ.rava",
            "# λ\r\nvalue\n".as_bytes(),
            Default::default(),
        )
        .unwrap();
    let at = source.span(6..11).unwrap();
    for count in [5, 9, 70] {
        let rigid = Ty::rigid(0, "captured rigid");
        let named = Ty::named("Original", vec![rigid.clone(); count]);
        let ty = Ty::Function(
            (0..count)
                .map(|index| (format!("label {index}"), named.clone()))
                .collect(),
            Box::new(named),
            0xff,
        );
        let solver = Solver::default();
        let oracle = solver.resolve_checked(&ty, at).unwrap();
        let run = |baseline, maximum_work| -> Result<(Ty, usize, usize, usize), Diagnostic> {
            let budget = RefCell::new(Budget::package(
                MAX_BYTES,
                at,
                "resolved type fixture bytes",
            ));
            budget.borrow_mut().reserve(baseline)?;
            let cursor = Cell::new(0);
            let context = Context {
                work: Some(&cursor),
                maximum_work: Some(maximum_work),
                ..Context::default()
            };
            let resolved = {
                let p = Presentation::prepare_admitted(context, at, &[], &[], &budget)?;
                p.resolved_type(&solver, &ty)?
            };
            let budget = budget.borrow();
            Ok((resolved, cursor.get(), budget.peak(), budget.used()))
        };
        let baseline = 4096;
        let (resolved, work, peak, retained) = run(baseline, 100_000).unwrap();
        assert_eq!(resolved, oracle);
        assert_eq!(retained, baseline + resolved_backing(&resolved));
        assert!(peak > retained && work > 0);
        let Ty::Function(parameters, result, _) = &resolved else {
            unreachable!()
        };
        assert_eq!((parameters.len(), parameters.capacity()), (count, count));
        let Ty::Named(_, arguments) = result.as_ref() else {
            unreachable!()
        };
        assert_eq!((arguments.len(), arguments.capacity()), (count, count));
        assert!(Arc::ptr_eq(
            match &arguments[0] {
                Ty::Rigid { name, .. } => name,
                _ => unreachable!(),
            },
            match &rigid {
                Ty::Rigid { name, .. } => name,
                _ => unreachable!(),
            },
        ));
        for short in [0, 1] {
            let result = run(MAX_BYTES - (peak - baseline) + short, 100_000);
            if short == 0 {
                assert_eq!(result.unwrap().2, MAX_BYTES);
            } else {
                let error = result.err().unwrap();
                assert_eq!((error.code, error.labels[0].span), ("E_LIMIT", at));
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
            let result = run(baseline, work - short);
            if short == 0 {
                assert_eq!(result.unwrap().0, oracle);
            } else {
                let error = result.err().unwrap();
                assert_eq!((error.code, error.labels[0].span), ("E_LIMIT", at));
            }
        }
    }
}

fn admitted_render(
    names: Option<&NamePresentation>,
    ty: &Ty,
    at: Span,
    baseline: usize,
    maximum_work: usize,
) -> Result<(String, usize, usize, usize), Diagnostic> {
    use crate::package::interface::admission::Budget;
    let budget = RefCell::new(Budget::package(
        MAX_BYTES,
        at,
        "admitted presentation fixture bytes",
    ));
    budget.borrow_mut().reserve(baseline)?;
    let work = Cell::new(0);
    let context = Context {
        names,
        work: Some(&work),
        checking_work: 0,
        maximum_work: Some(maximum_work),
    };
    let output = {
        let p = Presentation::prepare_admitted(context, at, &[], &[], &budget)?;
        let resolved = p.resolved_type(&Solver::default(), ty)?;
        let p = Presentation::prepare_admitted(context, at, &[&resolved], &[], &budget)?;
        p.ty(&resolved)?
    };
    let receipt = budget.borrow();
    Ok((output, work.get(), receipt.peak(), receipt.used()))
}

#[test]
fn admitted_render_without_names_preserves_text_and_exact_work_and_memory_boundaries() {
    let source = rava_source::SourceStore::default()
        .add(
            "presentation-λ.rava",
            "# λ\r\nvalue\n".as_bytes(),
            Default::default(),
        )
        .unwrap();
    let at = source.span(6..11).unwrap();
    let ty = Ty::Function(
        vec![("λ label".into(), Ty::list(Ty::Int))],
        Box::new(Ty::named("Outcome", vec![Ty::Int, Ty::String])),
        0xff,
    );
    let baseline = 4096;
    let ordinary = Presentation::prepare(Context::default(), at, &[&ty], &[])
        .unwrap()
        .ty(&ty)
        .unwrap();
    let (full, work, peak, retained) = admitted_render(None, &ty, at, baseline, 100_000).unwrap();
    assert_eq!(full, ordinary);
    assert!(work > 0 && peak >= retained && retained >= baseline + full.capacity());
    for short in [0, 1] {
        let result = admitted_render(None, &ty, at, baseline, work - short);
        if short == 0 {
            assert_eq!(result.unwrap().0, ordinary);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
        }
    }
    let cost = peak - baseline;
    for short in [0, 1] {
        let result = admitted_render(None, &ty, at, MAX_BYTES - cost + short, 100_000);
        if short == 0 {
            let result = result.unwrap();
            assert_eq!(result.0, ordinary);
            assert_eq!(result.2, MAX_BYTES);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
        }
    }
}

#[test]
fn admitted_nominal_rows_disambiguate_with_shared_text_and_release_temporary_receipts() {
    let (_fixture, package) = Fixture::new(false);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let left = Ty::named(token(names, "left", "Token"), vec![]);
    let right = Ty::named(token(names, "right", "Token"), vec![]);
    let ty = Ty::named("Pair", vec![left, right]);
    let ordinary = Presentation::prepare(context(names), at, &[&ty], &[])
        .unwrap()
        .ty(&ty)
        .unwrap();
    let baseline = 4096 + names.metadata_bytes();
    let (value, work, peak, retained) =
        admitted_render(Some(names), &ty, at, baseline, 100_000).unwrap();
    assert_eq!(value, ordinary);
    assert!(value.contains("library 1.0.0"));
    assert!(peak > retained && retained >= baseline + value.capacity());
    for short in [0, 1] {
        let result = admitted_render(Some(names), &ty, at, baseline, work - short);
        if short == 0 {
            assert_eq!(result.unwrap().0, ordinary);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
        }
    }
    let cost = peak - baseline;
    for short in [0, 1] {
        let result = admitted_render(Some(names), &ty, at, MAX_BYTES - cost + short, 100_000);
        if short == 0 {
            let result = result.unwrap();
            assert_eq!(result.0, ordinary);
            assert_eq!(result.2, MAX_BYTES);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
        }
    }
}

#[test]
fn admitted_long_authored_route_preserves_actual_capacity_and_original_source() {
    let (fixture, _) = Fixture::new(true);
    let route = "LongRoute".repeat(28);
    fs::write(fixture.0.join("app/main.rava"), format!("domain App\nimport Left.Library as {route}\nimport Right.Library as R\ndef main() ret Int =\n  return 0\n")).unwrap();
    let package = fixture.load();
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let name = token(names, "left", "Token");
    assert!(route.len() <= 256 && route.len() > name.len());
    let ty = Ty::named(name, vec![]);
    let ordinary = Presentation::prepare(context(names), at, &[&ty], &[])
        .unwrap()
        .ty(&ty)
        .unwrap();
    let baseline = 4096 + names.metadata_bytes();
    let (value, work, peak, retained) =
        admitted_render(Some(names), &ty, at, baseline, 100_000).unwrap();
    assert_eq!(value, ordinary);
    assert!(value.starts_with(&route));
    assert!(work > 0 && peak > retained && retained >= value.capacity());
    let cost = peak - baseline;
    for short in [0, 1] {
        let result = admitted_render(Some(names), &ty, at, MAX_BYTES - cost + short, 100_000);
        if short == 0 {
            let result = result.unwrap();
            assert_eq!((result.0, result.2), (ordinary.clone(), MAX_BYTES));
        } else {
            let error = result.err().unwrap();
            assert_eq!((error.code, error.labels[0].span), ("E_LIMIT", at));
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
    }
}

const PROJECT: &str = "[project]\nname='presentation'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
struct Fixture(PathBuf);
impl Fixture {
    fn new(imports: bool) -> (Self, Package) {
        let path = std::env::temp_dir().join(format!(
            "rava-presentation-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        for (directory, value) in [("left", 1), ("right", 2)] {
            fs::create_dir(path.join(directory)).unwrap();
            fs::write(path.join(directory).join("rava.toml"), format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n")).unwrap();
            fs::write(path.join(directory).join("main.rava"), format!("domain Library\npublic type Token has\n  value of Int\ntype Hidden has\n  value of Int\npublic def make() ret Token =\n  return Token {{value: {value}}}\n")).unwrap();
        }
        fs::create_dir(path.join("app")).unwrap();
        fs::write(path.join("app/rava.toml"), format!("{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n")).unwrap();
        fs::write(
            path.join("app/main.rava"),
            format!(
                "# café\ndomain App\n{}def main() ret Int =\n  return 0\n",
                if imports {
                    "import Left.Library as L\nimport Right.Library as R\n"
                } else {
                    ""
                }
            ),
        )
        .unwrap();
        let fixture = Self(path);
        let package = fixture.load();
        (fixture, package)
    }
    fn load(&self) -> Package {
        let discovery = Arc::new(local::capture(&self.0.join("app/rava.toml")).unwrap());
        let identities = local::identify_local(
            &discovery,
            &local::LocalIdentityContext::new(
                rava_stdlib::LANGUAGE_PROFILE,
                rava_source::package_identity::Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        Package::from_local_capture(
            discovery,
            identities,
            &StandardContext::from_root("/absent-presentation-standard"),
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn source<'a>(
    names: &'a NamePresentation,
    directory: &str,
) -> &'a crate::package::local::PhysicalModuleSource {
    names
        .graph
        .as_ref()
        .unwrap()
        .sources()
        .iter()
        .find(|s| {
            s.snapshot()
                .name()
                .ends_with(&format!("/{directory}/main.rava"))
        })
        .unwrap()
}
fn context(names: &NamePresentation) -> Context<'_> {
    Context {
        names: Some(names),
        ..Default::default()
    }
}
fn token<'a>(names: &'a NamePresentation, directory: &str, name: &str) -> &'a str {
    names
        .symbols
        .spelling_for(source(names, directory).module(), SymbolKind::Record, name)
        .unwrap()
}
#[test]
fn source_spelling_uses_checked_visibility_and_original_routes() {
    let (_fixture, package) = Fixture::new(true);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let p = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    assert_eq!(
        p.source_spelling(token(names, "left", "Token"))
            .unwrap()
            .as_deref(),
        Some("L.Token")
    );
    assert_eq!(
        p.source_spelling(token(names, "right", "Token"))
            .unwrap()
            .as_deref(),
        Some("R.Token")
    );
    assert!(
        p.source_spelling(token(names, "left", "Hidden"))
            .unwrap()
            .is_none()
    );
    let own = source(names, "left").snapshot().span(0..0).unwrap();
    let p = Presentation::prepare(context(names), own, &[], &[]).unwrap();
    assert_eq!(
        p.source_spelling(token(names, "left", "Hidden"))
            .unwrap()
            .as_deref(),
        Some("Hidden")
    );
}
#[test]
fn equal_display_names_are_distinct_and_never_become_source_edits() {
    let (_fixture, package) = Fixture::new(false);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let left = Ty::named(token(names, "left", "Token"), vec![]);
    let right = Ty::named(token(names, "right", "Token"), vec![]);
    let p = Presentation::prepare(context(names), at, &[&left, &right], &[]).unwrap();
    let a = p.ty(&left).unwrap();
    let b = p.ty(&right).unwrap();
    assert_ne!(a, b);
    assert!(a.contains("Library.Token") && b.contains("Library.Token"));
    assert!(a.contains("library 1.0.0") && b.contains("library 1.0.0"));
    assert!(
        p.source_spelling(token(names, "left", "Token"))
            .unwrap()
            .is_none()
    );
    assert!(
        p.source_spelling(token(names, "right", "Token"))
            .unwrap()
            .is_none()
    );
}
#[test]
fn foreign_revision_and_exact_budget_boundaries_reject_before_retention() {
    let (_fixture, package) = Fixture::new(true);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let mut store = rava_source::SourceStore::default();
    let old = store
        .add("/app/main.rava", b"0", Default::default())
        .unwrap();
    let revised = store.revise(old.file(), b"1", Default::default()).unwrap();
    assert!(Presentation::prepare(context(names), revised.span(0..0).unwrap(), &[], &[]).is_err());
    assert!(
        names
            .graph
            .as_ref()
            .unwrap()
            .project_definition(
                revised.span(0..0).unwrap(),
                source(names, "left").snapshot().span(0..0).unwrap()
            )
            .is_none()
    );
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let p = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    names.bytes.lock().unwrap().total = MAX_BYTES - 3;
    assert_eq!(p.text(format_args!("abc")).unwrap(), "abc");
    assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES);
    assert_eq!(p.text(format_args!("d")).unwrap_err().code, "E_LIMIT");
    assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES);
}
#[test]
fn type_and_function_rendering_preserves_legacy_text_and_user_fragments() {
    let source = rava_source::SourceStore::default()
        .add("legacy.rava", b"", Default::default())
        .unwrap();
    let at = source.span(0..0).unwrap();
    let ty = Ty::Function(
        vec![("from".into(), Ty::list(Ty::String))],
        Box::new(Ty::option(Ty::Int)),
        3,
    );
    let p = Presentation::prepare(Context::default(), at, &[&ty], &[]).unwrap();
    assert_eq!(p.ty(&ty).unwrap(), ty.display());
    if let Ty::Function(parameters, result, effects) = &ty {
        assert_eq!(
            p.function_type(parameters, result, *effects).unwrap(),
            ty.display()
        );
    }
    assert_eq!(
        p.text(format_args!("literal $rava_link$0000 remains unchanged"))
            .unwrap(),
        "literal $rava_link$0000 remains unchanged"
    );
}

#[test]
fn prepared_batches_share_retained_bytes_and_admit_inferred_type_copies() {
    let (_fixture, package) = Fixture::new(true);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let first = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    let second = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    names.bytes.lock().unwrap().total = MAX_BYTES - 6;
    assert_eq!(first.text(format_args!("abc")).unwrap(), "abc");
    assert_eq!(second.text(format_args!("def")).unwrap(), "def");
    assert_eq!(first.text(format_args!("g")).unwrap_err().code, "E_LIMIT");
    assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES);

    let mut solver = Solver::default();
    let variable = solver.fresh(at).unwrap();
    let ty = Ty::Function(vec![("from".into(), Ty::Int)], Box::new(Ty::String), 0);
    solver.unify(&variable, &ty, at).unwrap();
    let bytes = solver.resolution_cost(&variable, MAX_BYTES / 8).unwrap() * 8;
    names.bytes.lock().unwrap().total = MAX_BYTES - bytes;
    assert_eq!(first.resolved_type(&solver, &variable).unwrap(), ty);
    assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES);
    assert_eq!(
        second.resolved_type(&solver, &variable).unwrap_err().code,
        "E_LIMIT"
    );
    assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES);
}

#[test]
fn absent_checked_nominal_key_rejects_while_literal_fragments_remain_original() {
    let (_fixture, package) = Fixture::new(true);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let missing = Ty::named("$rava_link$9999999999999999", vec![]);
    assert!(Presentation::prepare(context(names), at, &[&missing], &[]).is_err());
    let p = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    assert!(p.ty(&missing).is_err());
    assert!(p.source_spelling("$rava_link$9999999999999999").is_err());
    assert_eq!(
        p.text(format_args!("$rava_link$17.Token café")).unwrap(),
        "$rava_link$17.Token café"
    );
}

#[test]
fn interface_output_and_rendering_share_one_peak_allowance() {
    use crate::package::interface::admission::Budget;
    let (_fixture, package) = Fixture::new(true);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let p = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    names.bytes.lock().unwrap().total = MAX_BYTES - 6;
    let original = names.metadata_bytes();
    {
        let mut budget = Budget::new(MAX_BYTES, at);
        budget.reserve(original).unwrap();
        budget.attach_presentation(names);
        budget.reserve(3).unwrap();
        assert_eq!(names.metadata_bytes(), original);
        assert_eq!(p.text(format_args!("abc")).unwrap(), "abc");
        assert!(p.text(format_args!("d")).is_err());
        budget.synchronize_presentation().unwrap();
        assert_eq!(budget.used(), original + 6);
        assert!(budget.reserve(1).is_err());
        assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES);
        budget.release(1);
        assert_eq!(p.text(format_args!("d")).unwrap(), "d");
        budget.synchronize_presentation().unwrap();
        assert_eq!(budget.used(), original + 6);
    }
    assert_eq!(names.bytes.lock().unwrap().scoped_external, 0);
    assert_eq!(names.bytes.lock().unwrap().total, MAX_BYTES - 2);
    assert_eq!(names.metadata_bytes(), original + 4);
}

#[test]
fn interface_projection_accounts_retained_rendering_growth_before_output() {
    use crate::package::interface::admission::Budget;
    let (_fixture, package) = Fixture::new(true);
    let (_, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let at = source(names, "app").snapshot().span(0..0).unwrap();
    let p = Presentation::prepare(context(names), at, &[], &[]).unwrap();
    let original = names.metadata_bytes();
    let mut budget = Budget::new(original + 3, at);
    budget.reserve(original).unwrap();
    budget.attach_presentation(names);
    assert_eq!(p.text(format_args!("abc")).unwrap(), "abc");
    budget.synchronize_presentation().unwrap();
    assert_eq!(budget.used(), original + 3);
    assert!(budget.reserve(1).is_err());
    assert_eq!(names.bytes.lock().unwrap().scoped_external, 0);
}

#[test]
fn resolved_alias_case_and_component_repairs_use_caller_source_spellings() {
    use rava_source::diagnostic::Reason;
    let library = "domain Library\npublic type Choice is either\n  Ready\n  or Waiting\npublic alias PublicChoice to Choice\npublic type Properties has\n  title of String\npublic def panel(properties of Properties, children of List of Ui) ret Ui =\n  return jsx\"\"\"<div/>\"\"\"\n";
    for (body, reason, expected) in [
        (
            "def main() ret L.PublicChoice =\n  return L.PublicChoice.Read\n",
            Reason::UnknownConstructor,
            "L.PublicChoice.Ready",
        ),
        (
            "def main() ret Ui =\n  return jsx\"\"\"<L.Panle title=\"Hi\"/>\"\"\"\n",
            Reason::UnknownComponent,
            "L.Panel",
        ),
    ] {
        let (fixture, _) = Fixture::new(true);
        fs::write(fixture.0.join("left/main.rava"), library).unwrap();
        fs::write(
            fixture.0.join("app/main.rava"),
            format!("# café\ndomain App\nimport Left.Library as L\n{body}"),
        )
        .unwrap();
        let package = fixture.load();
        let (module, calls) = package.linked_with_standard(true, None).unwrap();
        let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
        checker.assistance_enabled = true;
        let diagnostic = checker.check_all().unwrap_err();
        assert!(
            !format!("{diagnostic:?}").contains("$rava_link$"),
            "{diagnostic:?}"
        );
        let explanation = diagnostic.explanation.unwrap();
        assert_eq!(explanation.reason, reason);
        assert!(
            explanation
                .proposals
                .iter()
                .flat_map(|p| &p.edits)
                .any(|edit| edit.replacement == expected),
            "{explanation:?}"
        );
    }
}

#[test]
fn missing_component_keeps_alias_privacy_and_original_tag_spans() {
    let (fixture, _) = Fixture::new(true);
    fs::write(fixture.0.join("left/main.rava"), "domain Library\npublic type Properties has\n  title of String\npublic def panel(properties of Properties, children of List of Ui) ret Ui =\n  return jsx\"\"\"<div/>\"\"\"\ndef hidden(properties of Properties, children of List of Ui) ret Ui =\n  return jsx\"\"\"<div/>\"\"\"\n").unwrap();
    for (tag, code) in [("Missing.Panel", "E_SCOPE"), ("L.Hidden", "E_PRIVATE")] {
        fs::write(fixture.0.join("app/main.rava"), format!("# café\r\ndomain App\r\nimport Left.Library as L\r\ndef main() ret Ui =\r\n  return jsx\"\"\"<{tag} title=\"Hi\"/>\"\"\"\r\n")).unwrap();
        let package = fixture.load();
        let diagnostic = package.linked_with_standard(true, None).unwrap_err();
        assert_eq!(diagnostic.code, code, "{diagnostic:?}");
        let source = package
            .sources()
            .into_iter()
            .find(|s| s.name().ends_with("/app/main.rava"))
            .unwrap();
        assert!(
            diagnostic
                .labels
                .iter()
                .filter(|l| l.primary)
                .any(|l| source.slice(l.span).is_ok_and(|text| tag.contains(text))),
            "{diagnostic:?}"
        );
    }
}

#[test]
fn component_alias_does_not_resolve_through_an_unrelated_legacy_domain() {
    use rava_source::diagnostic::Reason;
    let (fixture, _) = Fixture::new(false);
    fs::write(
        fixture.0.join("app/rava.toml"),
        format!("{PROJECT}[modules]\nApp='main.rava'\nActual='actual.rava'\nL='unrelated.rava'\n"),
    )
    .unwrap();
    for (file, domain, name) in [
        ("actual.rava", "Actual", "panel"),
        ("unrelated.rava", "L", "panle"),
    ] {
        fs::write(fixture.0.join("app").join(file), format!("domain {domain}\npublic type Properties has\n  title of String\npublic def {name}(properties of Properties, children of List of Ui) ret Ui =\n  return jsx\"\"\"<div/>\"\"\"\n")).unwrap();
    }
    fs::write(fixture.0.join("app/main.rava"), "# café\r\ndomain App\r\nimport Actual as L\r\ndef main() ret Ui =\r\n  return jsx\"\"\"<L.Panle title=\"Hi\"/>\"\"\"\r\n").unwrap();
    let package = Package::load_with_context(
        &fixture.0.join("app/rava.toml"),
        &StandardContext::from_root("/absent-presentation-standard"),
    )
    .unwrap();
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    checker.assistance_enabled = true;
    let diagnostic = checker.check_all().unwrap_err();
    assert_eq!(
        diagnostic.explanation.as_ref().unwrap().reason,
        Reason::UnknownComponent,
        "{diagnostic:?}"
    );
    assert!(
        !format!("{diagnostic:?}").contains("$unresolved:"),
        "{diagnostic:?}"
    );
}

#[test]
fn field_proposals_admit_ranked_storage_and_edits_at_the_shared_byte_boundary() {
    use rava_source::diagnostic::Reason;
    let (_fixture, package) = Fixture::new(true);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let names = calls.presentation.as_ref().unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    checker.assistance_enabled = true;
    let source = source(names, "app").snapshot();
    let at = source
        .span(source.text().find("return 0").unwrap()..source.text().find("return 0").unwrap() + 6)
        .unwrap();
    let owner = Ty::named(token(names, "left", "Token"), vec![]);
    let fields = vec![("value".into(), Ty::Int, at), ("valid".into(), Ty::Int, at)];
    let diagnose = || checker.field_problem(Reason::UnknownField, &owner, "valu", at, &fields, &[]);
    let before = names.bytes.lock().unwrap().total;
    let diagnostic = diagnose();
    assert_eq!(diagnostic.code, "E_TYPE", "{diagnostic:?}");
    assert!(
        !diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .proposals
            .is_empty()
    );
    let retained = names.bytes.lock().unwrap().total - before;
    assert!(retained > 0);
    // Prepared name rows coexist with the result, then release on return. Find
    // the live construction boundary rather than treating retained output as
    // the complete peak.
    let mut accepted = before;
    let mut rejected = MAX_BYTES;
    while accepted + 1 < rejected {
        let baseline = accepted + (rejected - accepted) / 2;
        names.bytes.lock().unwrap().total = baseline;
        checker.assistance_work.set(0);
        let result = diagnose();
        match result.code {
            "E_TYPE" => accepted = baseline,
            "E_LIMIT" => rejected = baseline,
            code => panic!("Unexpected diagnostic {code}: {result:?}"),
        }
    }
    let peak = MAX_BYTES - accepted;
    assert!(peak > retained);
    names.bytes.lock().unwrap().total = accepted;
    checker.assistance_work.set(0);
    let exact = diagnose();
    assert_eq!(exact.code, "E_TYPE", "{exact:?}");
    assert_eq!(names.bytes.lock().unwrap().total, accepted + retained);
    assert_eq!(
        exact.explanation.as_ref().unwrap().proposals,
        diagnostic.explanation.as_ref().unwrap().proposals
    );
    names.bytes.lock().unwrap().total = accepted + 1;
    checker.assistance_work.set(0);
    let over = diagnose();
    assert_eq!(over.code, "E_LIMIT", "{over:?}");
    assert!(over.labels.iter().any(|label| label.span == at));
}
