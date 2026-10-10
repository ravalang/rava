use super::*;
use crate::configuration_fixture;
use crate::package::Package;
use rava_source::{SourceLimit, SourceStore};
fn package(text: &str) -> Package {
    let source = SourceStore::default()
        .add(
            "/retained/row.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let domain = ast::parse(&source).unwrap().domain;
    Package::from_immutable_standalone(
        source,
        domain.as_deref(),
        vec![],
        Arc::new(configuration_fixture::configuration(crate::package::hash)),
        0,
    )
    .unwrap()
}
fn originals(package: &Package) -> Vec<CommonSource<'_>> {
    package
        .modules
        .iter()
        .map(|(owner, unit)| CommonSource {
            owner,
            source: &unit.source,
            declarations: &unit.ast,
        })
        .collect()
}
fn authority<'a>(originals: &'a [CommonSource<'a>]) -> RowAuthorities<'a> {
    RowAuthorities {
        originals,
        graph: None,
        example_imports: None,
    }
}
const BASE: &str = "domain App\npublic def answer() ret Int =\n  return 6 times 7\n";
#[test]
fn frozen_common_contracts_and_semantic_queries_match_complete_checking() {
    let package = package(
        "domain App\ntype Account has\n  ordinal of Int\npublic def answer() ret Account =\n  return Account {ordinal: 42}\n",
    );
    let originals = originals(&package);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let ordinary = common::check_common_contracts(
        module,
        &calls,
        &originals,
        package.metadata_bytes() + 1024 * 1024,
    )
    .unwrap();
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let row = check_complete_row(
        module,
        calls,
        authority(&originals),
        package.metadata_bytes(),
    )
    .unwrap();
    for original in &originals {
        assert_eq!(
            row.common()
                .module(original.owner)
                .unwrap()
                .canonical_bytes(),
            ordinary.module(original.owner).unwrap().canonical_bytes()
        );
    }
    let checker = row.view().checker();
    assert!(matches!(checker.module, ModuleStorage::Owned(_)));
    assert!(checker.diagnostics.is_empty());
    assert!(checker.solver.expectations.is_empty());
    let (_, concept) = checker
        .concepts
        .iter()
        .find(|(_, c)| c.declaration.name == ["Account"])
        .unwrap();
    let name = checker
        .concepts
        .iter()
        .find(|(_, c)| std::ptr::eq(*c, concept))
        .unwrap()
        .0;
    let fields = checker
        .fields(&Ty::Named(name.clone(), vec![]), concept.declaration_span)
        .unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].0, "ordinal");
    assert_eq!(fields[0].1, Ty::Int);
    assert!(row.metadata_bytes() > row.common().metadata_bytes());
}
#[test]
fn complete_row_shared_allowance_accepts_exact_peak_and_rejects_one_byte_short() {
    let package = package(BASE);
    let originals = originals(&package);
    let run = |baseline| {
        let (module, calls) = package.linked_with_standard(true, None).unwrap();
        check_complete_row(module, calls, authority(&originals), baseline)
    };
    let ordinary = run(package.metadata_bytes()).unwrap();
    let allowance = ordinary.peak_metadata_bytes();
    drop(ordinary);
    let exact = run(MAXIMUM - allowance).unwrap();
    assert!(exact.metadata_bytes() <= allowance);
    drop(exact);
    let errors = run(MAXIMUM - allowance + 1).err().unwrap();
    assert_eq!(errors[0].code, "E_LIMIT");
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        originals
            .iter()
            .any(|o| o.source.slice(errors[0].labels[0].span).is_ok())
    );
}
#[test]
fn invalid_row_keeps_the_existing_full_checker_failure() {
    let package = package("domain App\npublic def answer() ret Int =\n  return true\n");
    let originals = originals(&package);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let errors = check_complete_row(
        module,
        calls,
        authority(&originals),
        package.metadata_bytes(),
    )
    .err()
    .unwrap();
    assert!(errors.iter().any(|e| e.code == "E_TYPE"));
    for error in &errors {
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}
#[test]
fn missing_original_authority_has_registered_diagnostic_evidence() {
    let package = package(BASE);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let errors = check_complete_row(module, calls, authority(&[]), package.metadata_bytes())
        .err()
        .unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "E_METADATA");
    assert!(errors[0].labels.is_empty());
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn fragment_exclusion_requires_original_backing_bytes() {
    let package = package(BASE);
    let originals = originals(&package);
    let authorities = authority(&originals);
    let original = originals[0].source;
    let fragment = original
        .fragment(original.span(0..original.text().len()).unwrap())
        .unwrap();
    assert!(authorities.fragment(&fragment));
    let foreign = SourceStore::default()
        .add("foreign.rava", BASE.as_bytes(), SourceLimit::default())
        .unwrap();
    let fragment = foreign
        .fragment(foreign.span(0..foreign.text().len()).unwrap())
        .unwrap();
    assert!(!authorities.fragment(&fragment));
}
#[test]
fn typed_storage_counts_capacity_boxes_and_shared_rigid_names_once() {
    let package = package(BASE);
    let span = package
        .modules
        .iter()
        .next()
        .unwrap()
        .1
        .source
        .span(0..0)
        .unwrap();
    let name: Arc<str> = Arc::from("Element");
    let mut arguments = Vec::with_capacity(7);
    arguments.push(Ty::Rigid {
        id: 1,
        name: name.clone(),
    });
    arguments.push(Ty::Rigid {
        id: 1,
        name: name.clone(),
    });
    let mut label = String::with_capacity(32);
    label.push_str("value");
    let mut parameters = Vec::with_capacity(4);
    parameters.push((label, Ty::Named("List".into(), arguments)));
    let value = Ty::Function(parameters, Box::new(Ty::Int), 0);
    let mut size = storage::RetainedSize::new(MAXIMUM, span, &|_| false);
    typed_storage::add_type(&value, &mut size).unwrap();
    let Ty::Function(parameters, _, _) = &value else {
        unreachable!()
    };
    let Ty::Named(list, arguments) = &parameters[0].1 else {
        unreachable!()
    };
    let expected = parameters.capacity() * size_of::<(String, Ty)>()
        + parameters[0].0.capacity()
        + list.capacity()
        + arguments.capacity() * size_of::<Ty>()
        + 2 * size_of::<usize>()
        + name.len()
        + size_of::<Ty>();
    assert_eq!(size.bytes(), expected);
    let peak = size.peak_bytes();
    let mut exact = storage::RetainedSize::new(peak, span, &|_| false);
    typed_storage::add_type(&value, &mut exact).unwrap();
    let mut short = storage::RetainedSize::new(peak - 1, span, &|_| false);
    assert_eq!(
        typed_storage::add_type(&value, &mut short)
            .unwrap_err()
            .code,
        "E_LIMIT"
    );
}

fn resolved_package(text: &str) -> Package {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "rava-frozen-row-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("rava.toml"), "[project]\nname='frozen'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n").unwrap();
    std::fs::write(path.join("main.rava"), text).unwrap();
    let package = Package::capture_configured(
        &path.join("rava.toml"),
        Arc::new(configuration_fixture::configuration(crate::package::hash)),
        &crate::standard::StandardContext::from_root(path.join("standard")),
        0,
    )
    .unwrap();
    std::fs::remove_dir_all(path).unwrap();
    package
}
#[test]
fn presentation_exclusions_require_exact_graph_routes_and_owned_tables() {
    let package = resolved_package(BASE);
    let other = resolved_package(BASE);
    let graph = package.resolved_sources_arc().unwrap();
    let foreign = other.resolved_sources_arc().unwrap();
    let originals = originals(&package);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let at = originals[0].source.span(0..0).unwrap();
    let presentation = calls.presentation.as_ref().unwrap();
    let valid = RowAuthorities {
        originals: &originals,
        graph: Some(&graph),
        example_imports: None,
    };
    valid.presentation(&calls, presentation, at).unwrap();
    for selected in [None, Some(&foreign)] {
        let error = RowAuthorities {
            originals: &originals,
            graph: selected,
            example_imports: None,
        }
        .presentation(&calls, presentation, at)
        .unwrap_err();
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(error.code, "E_METADATA");
    }
    let (_, second) = package.linked_with_standard(true, None).unwrap();
    let mut changed = calls.clone();
    changed.linked_symbols = second.linked_symbols;
    assert!(valid.presentation(&changed, presentation, at).is_err());
    changed = calls.clone();
    changed.source_ownership = second.source_ownership;
    assert!(valid.presentation(&changed, presentation, at).is_err());
    let imports = Arc::new(Vec::new());
    let foreign_imports = Arc::new(Vec::new());
    let with_imports = presentation::NamePresentation::new_with_example(
        graph.clone(),
        calls.linked_symbols.as_ref().unwrap().clone(),
        calls
            .source_ownership
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .clone(),
        0,
        &module.public,
        at,
        Some(imports.clone()),
    )
    .unwrap();
    for selected in [None, Some(&foreign_imports)] {
        assert!(
            RowAuthorities {
                originals: &originals,
                graph: Some(&graph),
                example_imports: selected
            }
            .presentation(&calls, &with_imports, at)
            .is_err()
        );
    }
    RowAuthorities {
        originals: &originals,
        graph: Some(&graph),
        example_imports: Some(&imports),
    }
    .presentation(&calls, &with_imports, at)
    .unwrap();
}
#[test]
fn frozen_rule_private_helper_alias_generic_and_closure_remain_available() {
    let text = "domain App\nalias Scalar to Int\nalias Bound to Scalar\nlet minimum be 0\ndef accepted(from number of Bound) ret Bool =\n  return number > minimum\npublic rule positive for Int =\n  call accepted(from: it)\ndef identity with any T(value of T) ret T =\n  return value\npublic def accepts(from candidate of Bound) ret Bool =\n  let predicate be function(value of Int) ret Bool =\n    return call accepted(from: value)\n  return call predicate(value: call identity(value: candidate))\n";
    let package = resolved_package(text);
    let originals = originals(&package);
    let graph = package.resolved_sources_arc().unwrap();
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let mut row = check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: &originals,
            graph: Some(&graph),
            example_imports: None,
        },
        package.metadata_bytes(),
    )
    .unwrap();
    let fingerprints = row
        .checker
        .rules
        .iter()
        .map(|(name, rule)| (name.clone(), rule.fingerprint.clone()))
        .collect::<Vec<_>>();
    assert!(!fingerprints.is_empty());
    assert!(row.checker.functions.iter().flatten().any(|f| f.lambda));
    assert!(!row.checker.generic_instances.is_empty());
    assert!(
        row.checker
            .semantic_origins
            .borrow()
            .values()
            .any(|f| row.checker.aliases.contains_key(&f.identity))
    );
    // Reproduce the dependency traversal over the retained semantic state.
    row.checker.fingerprint_rules().unwrap();
    for (name, fingerprint) in fingerprints {
        assert_eq!(row.checker.rules[&name].fingerprint, fingerprint);
    }
    let error = row.checker.module.checking().err().unwrap();
    error.explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn shared_storage_lookup_scales_with_reuse_and_preserves_insertion_orders() {
    let package = package(BASE);
    let span = package
        .modules
        .iter()
        .next()
        .unwrap()
        .1
        .source
        .span(0..0)
        .unwrap();
    let mut values = (0..1024).map(|_| Arc::new(42)).collect::<Vec<_>>();
    values.sort_by_key(|value| Arc::as_ptr(value) as usize);
    for reverse in [false, true] {
        if reverse {
            values.reverse();
        }
        let mut size = storage::RetainedSize::new(MAXIMUM, span, &|_| false);
        let mut counted = 0;
        for value in &values {
            size.shared(value, |_, _| {
                counted += 1;
                Ok(())
            })
            .unwrap();
        }
        let bytes = size.bytes();
        for _ in 0..64 {
            for value in &values {
                size.shared(value, |_, _| {
                    counted += 1;
                    Ok(())
                })
                .unwrap();
            }
        }
        assert_eq!(counted, values.len());
        assert_eq!(size.bytes(), bytes);
        let peak = size.peak_bytes();
        let mut exact = storage::RetainedSize::new(peak, span, &|_| false);
        for value in &values {
            exact.shared(value, |_, _| Ok(())).unwrap();
        }
        let mut short = storage::RetainedSize::new(peak - 1, span, &|_| false);
        assert!(
            values
                .iter()
                .any(|value| short.shared(value, |_, _| Ok(())).is_err())
        );
    }
}
