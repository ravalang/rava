use super::*;
use crate::{
    package::local::{
        PhysicalSourceId, SourceRole, configured_modules::ConfiguredModuleSet,
        materialized::CapturedStandard,
    },
    source_ownership,
};
use rava_core::source_ownership::{AdmittedSourceModule, SourceOwnership, SourceOwnershipTable};
use rava_source::identity::ModuleIdentity;

fn captured(f: &Fixture, name: &str) -> ConfiguredLocalCapture {
    let capture = f.capture(name);
    ConfiguredLocalCapture::from_snapshots(copies(&capture), selected(name), 4096).unwrap()
}
fn owners(graph: &ConfiguredModuleSet) -> Vec<SourceOwnership> {
    graph
        .sources()
        .iter()
        .filter(|row| PhysicalSourceId::of(row.snapshot()) == row.representative())
        .map(|row| {
            source_ownership::collect(
                row.snapshot().clone(),
                &rava_syntax::parse(row.snapshot()).unwrap(),
                row.module().clone(),
            )
        })
        .collect()
}
fn assertions(graph: &ConfiguredModuleSet) -> Vec<AdmittedSourceModule> {
    graph
        .sources()
        .iter()
        .filter(|row| PhysicalSourceId::of(row.snapshot()) == row.representative())
        .map(|row| AdmittedSourceModule {
            module: row.module().clone(),
            relative_path: row.relative_path().into(),
            length: row.snapshot().text().len(),
            source_digest: crate::package::external::Digest::parse(&crate::package::hash(
                row.snapshot().text().as_bytes(),
            ))
            .unwrap(),
        })
        .collect()
}
fn materialize(f: &Fixture, name: &str) -> ConfiguredModuleSet {
    let standard = f.0.join("standard");
    if !standard.exists() {
        rava_stdlib::write_payload(&standard).unwrap();
    }
    captured(f, name)
        .materialize_selected(
            &StandardContext::from_root(standard),
            CapturedStandard::Live,
            512,
        )
        .unwrap()
}
#[test]
fn selected_originals_preserve_complete_union_and_exact_snapshot_identity() {
    let f = Fixture::new();
    f.app();
    for (name, expected, inactive) in [
        ("standard", "layout.rava", "compact.rava"),
        ("compact", "compact.rava", "layout.rava"),
    ] {
        let graph = materialize(&f, name);
        assert_eq!(
            graph.configuration().record().root_configuration.as_deref(),
            Some(name)
        );
        assert_eq!(graph.instances().modules().len(), 2);
        assert_eq!(graph.content().sources().len(), 3);
        assert_eq!(graph.discovery().nodes()[0].files().len(), 3);
        let original = graph.discovery().nodes()[0]
            .files()
            .iter()
            .find(|file| file.path().as_str() == expected)
            .unwrap()
            .source();
        let selected = graph
            .sources()
            .iter()
            .find(|row| row.relative_path() == expected)
            .unwrap();
        assert_eq!(
            PhysicalSourceId::of(original),
            PhysicalSourceId::of(selected.snapshot())
        );
        assert_eq!(original.text(), selected.snapshot().text());
        assert!(
            !graph
                .sources()
                .iter()
                .any(|row| row.relative_path() == inactive)
        );
        assert!(
            graph
                .sources()
                .iter()
                .any(|row| row.role() == SourceRole::Standard)
        );
        assert!(
            graph
                .imports()
                .iter()
                .any(|row| row.target() == selected.module())
        );
        let table = source_ownership::check_selected(owners(&graph), &graph, 256, false).unwrap();
        assert!(table.owner(original.file(), original.revision()).is_some());
        let inactive = graph.discovery().nodes()[0]
            .files()
            .iter()
            .find(|file| file.path().as_str() == inactive)
            .unwrap()
            .source();
        assert!(table.owner(inactive.file(), inactive.revision()).is_none());
    }
}
#[test]
fn byte_equal_inactive_original_cannot_replace_selected_physical_owner() {
    let f = Fixture::new();
    f.app();
    let text = "domain App.Layout\npublic def width() ret Int =\n  return 80\n";
    f.put("layout.rava", text);
    f.put("compact.rava", text);
    let graph = materialize(&f, "compact");
    let inactive = graph.discovery().nodes()[0]
        .files()
        .iter()
        .find(|file| file.path().as_str() == "layout.rava")
        .unwrap()
        .source();
    let mut rows = owners(&graph);
    let row = rows
        .iter_mut()
        .find(|row| row.module.domain() == Some("App.Layout"))
        .unwrap();
    *row = source_ownership::collect(
        Arc::new(inactive.clone()),
        &rava_syntax::parse(inactive).unwrap(),
        row.module.clone(),
    );
    assert!(source_ownership::check_selected(rows, &graph, 0, false).is_err());
}
#[test]
fn core_selected_assertions_reject_inactive_paths_foreign_owners_and_changed_bytes() {
    let f = Fixture::new();
    f.app();
    let graph = materialize(&f, "compact");
    let selection = graph.selection(MAX_METADATA_BYTES).unwrap();
    let input = assertions(&graph);
    for mutation in 0..5 {
        let mut rows = input.clone();
        let layout = rows
            .iter_mut()
            .find(|row| row.module.domain() == Some("App.Layout"))
            .unwrap();
        match mutation {
            0 => layout.relative_path = "layout.rava".into(),
            1 => {
                layout.source_digest =
                    crate::package::external::Digest::parse(&"0".repeat(64)).unwrap()
            }
            2 => {
                layout.module = ModuleIdentity::Local {
                    instance: "0".repeat(64),
                    domain: "App.Layout".into(),
                }
            }
            3 => {
                rows.pop();
            }
            _ => rows.push(rows[0].clone()),
        }
        assert!(
            SourceOwnershipTable::new_selected_with_metadata_limit(
                owners(&graph),
                vec![],
                &selection,
                &rows,
                MAX_METADATA_BYTES
            )
            .is_err(),
            "mutation {mutation}"
        );
    }
    let mut changed = owners(&graph);
    let row = changed
        .iter_mut()
        .find(|row| row.module.domain() == Some("App.Layout"))
        .unwrap();
    let source = Arc::new(snapshot(
        "changed.rava",
        "domain App.Layout\npublic def width() ret Int =\n  return 41\n",
    ));
    *row = source_ownership::collect(
        source.clone(),
        &rava_syntax::parse(&source).unwrap(),
        row.module.clone(),
    );
    assert!(
        SourceOwnershipTable::new_selected_with_metadata_limit(
            changed,
            vec![],
            &selection,
            &input,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
}
#[test]
fn selected_generated_example_keeps_its_independent_owner_and_entry() {
    let f = Fixture::new();
    f.app();
    let graph = materialize(&f, "compact");
    let source = Arc::new(snapshot(
        "example.rava",
        "domain Documentation\ndef main() ret Int =\n  return 1\n",
    ));
    let mut rows = owners(&graph);
    rows.push(source_ownership::collect(
        source.clone(),
        &rava_syntax::parse(&source).unwrap(),
        ModuleIdentity::Standalone {
            domain: Some("Documentation".into()),
        },
    ));
    let table = source_ownership::check_selected(rows.clone(), &graph, 0, true).unwrap();
    assert_eq!(table.example().unwrap().source().file(), source.file());
    rows.last_mut().unwrap().module = ModuleIdentity::Standalone {
        domain: Some("App".into()),
    };
    assert!(source_ownership::check_selected(rows, &graph, 0, true).is_err());
}
#[test]
fn selected_admission_reports_original_domain_and_import_failures() {
    for text in [
        "domain Wrong\ndef width() ret Int =\n  return 1\n",
        "domain App.Layout\nimport Missing as Other\ndef width() ret Int =\n  return 1\n",
    ] {
        let f = Fixture::new();
        f.app();
        f.put("compact.rava", text);
        rava_stdlib::write_payload(&f.0.join("standard")).unwrap();
        let error = captured(&f, "compact")
            .materialize_selected(
                &StandardContext::from_root(f.0.join("standard")),
                CapturedStandard::Live,
                0,
            )
            .unwrap_err();
        assert!(!error.diagnostics[0].labels.is_empty());
        let at = error.diagnostics[0].labels[0].span;
        let original = error
            .sources
            .iter()
            .find(|source| source.file() == at.file() && source.revision() == at.revision())
            .unwrap();
        assert_eq!(original.text(), text);
        assert!(original.slice(at).is_ok());
    }
}
#[test]
fn selected_materialization_shares_retained_boundary_and_survives_source_removal() {
    let f = Fixture::new();
    f.app();
    // Remove Standard from this exact-boundary fixture; its separate complete
    // closure is exercised above and remains live through ordinary source tests.
    f.put(
        "rava.toml",
        &layout().replace("[standard]\nmodules=['Rava.String']\n", ""),
    );
    f.put(
        "compact.rava",
        "domain App.Layout\npublic def width() ret Int =\n  return 40\n",
    );
    let initial = f.capture("compact");

    fs::remove_dir_all(&f.0).unwrap();
    let build = |extra| {
        ConfiguredLocalCapture::from_snapshots(copies(&initial), selected("compact"), 4096)
            .unwrap()
            .materialize_selected(
                &StandardContext::from_root("/unavailable-standard"),
                CapturedStandard::Inputs(&[]),
                extra,
            )
    };
    assert!(build(0).is_ok());
    let (mut low, mut high) = (0, MAX_METADATA_BYTES);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if build(mid).is_ok() {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let graph = build(low).unwrap();
    assert!(graph.metadata_bytes() <= MAX_METADATA_BYTES);
    let error = build(low + 1).unwrap_err();
    assert_eq!(error.diagnostics[0].code, "E_LIMIT");
    let at = error.diagnostics[0].labels[0].span;
    assert!(
        error
            .sources
            .iter()
            .any(|source| source.file() == at.file() && source.revision() == at.revision())
    );
}
#[test]
fn selected_equal_dependency_copies_keep_only_selected_representatives() {
    let f = Fixture::new();
    f.app();
    let dependency = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='mac'\ntarget='aarch64-apple-darwin'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='linux'\ntarget='aarch64-unknown-linux-gnu'\nfeatures=[]\nprofile='development'\n[build.modules.Library]\nalternatives=[{{configuration='mac',path='library.rava'}},{{configuration='linux',path='linux.rava'}}]\n"
    );
    for directory in ["left", "right"] {
        f.put(&format!("{directory}/rava.toml"), &dependency);
        for path in ["library.rava", "linux.rava"] {
            f.put(
                &format!("{directory}/{path}"),
                "domain Library\npublic def answer() ret Int =\n  return 21\n",
            );
        }
    }
    f.put("rava.toml", &format!("{}\n[dependencies.Left]\npath='left/rava.toml'\n[dependencies.Right]\npath='right/rava.toml'\n", layout()));
    f.put("main.rava", "domain App\nimport Left.Library as Left\nimport Right.Library as Right\ndef main() ret Int =\n  return 42\n");
    let graph = materialize(&f, "compact");
    assert_eq!(graph.instances().instances().len(), 2);
    assert_eq!(graph.content().sources().len(), 5);
    let library: Vec<_> = graph
        .sources()
        .iter()
        .filter(|row| row.module().domain() == Some("Library"))
        .collect();
    assert_eq!(library.len(), 2);
    assert_ne!(
        PhysicalSourceId::of(library[0].snapshot()),
        PhysicalSourceId::of(library[1].snapshot())
    );
    assert_eq!(library[0].module(), library[1].module());
    assert_eq!(library[0].relative_path(), library[1].relative_path());
    assert_eq!(library[0].representative(), library[1].representative());
    let table = source_ownership::check_selected(owners(&graph), &graph, 0, false).unwrap();
    for source in library {
        assert!(
            table
                .owner(source.snapshot().file(), source.snapshot().revision())
                .is_some()
        );
    }
    // Both inactive physical copies remain outside the selected owner table.
    for node in &graph.discovery().nodes()[1..] {
        for file in node.files() {
            if !graph.sources().iter().any(|row| {
                PhysicalSourceId::of(row.snapshot()) == PhysicalSourceId::of(file.source())
            }) {
                assert!(
                    table
                        .owner(file.source().file(), file.source().revision())
                        .is_none()
                );
            }
        }
    }
}
#[test]
fn selected_standard_admission_and_retained_closure_keep_original_sources() {
    let f = Fixture::new();
    f.app();
    let graph = materialize(&f, "compact");
    let retained: Vec<_> = graph
        .sources()
        .iter()
        .filter(|row| row.role() == SourceRole::Standard)
        .map(|row| crate::package::local::CapturedStandardInput {
            domain: row.module().domain().unwrap().into(),
            path: row.relative_path().into(),
            source: row.snapshot().clone(),
        })
        .collect();
    let input = captured(&f, "compact");
    fs::remove_dir_all(f.0.join("standard")).unwrap();
    let restored = input
        .materialize_selected(
            &StandardContext::from_root("/missing-bundle"),
            CapturedStandard::Inputs(&retained),
            graph.metadata_bytes(),
        )
        .unwrap();
    for row in &retained {
        let physical = restored
            .sources()
            .iter()
            .find(|source| {
                source.role() == SourceRole::Standard
                    && source.module().domain() == Some(row.domain.as_str())
            })
            .unwrap();
        assert_eq!(
            PhysicalSourceId::of(physical.snapshot()),
            PhysicalSourceId::of(&row.source)
        );
    }
    f.put(
        "rava.toml",
        &layout().replace("[standard]\nmodules=['Rava.String']\n", ""),
    );
    let input = captured(&f, "compact");
    let error = input
        .materialize_selected(
            &StandardContext::from_root("/missing-bundle"),
            CapturedStandard::Inputs(&[]),
            0,
        )
        .unwrap_err();
    assert_eq!(error.diagnostics[0].code, "E_IMPORT");
}
#[test]
fn selected_core_tables_obey_exact_remaining_allowance_and_equivalence_checks() {
    use rava_core::source_ownership::{EquivalentSource, SnapshotRef};
    let f = Fixture::new();
    f.app();
    let graph = materialize(&f, "compact");
    let selection = graph.selection(MAX_METADATA_BYTES).unwrap();
    let asserted = assertions(&graph);
    let build = |maximum| {
        SourceOwnershipTable::new_selected_with_metadata_limit(
            owners(&graph),
            vec![],
            &selection,
            &asserted,
            maximum,
        )
    };
    let (mut low, mut high) = (0, MAX_METADATA_BYTES);
    while low < high {
        let mid = low + (high - low) / 2;
        if build(mid).is_ok() {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    let table = build(low).unwrap();
    assert!(table.metadata_bytes() <= low);
    let error = build(low - 1).unwrap_err();
    assert_eq!(
        error.1.check,
        rava_core::verification::Check::SourceOwnershipBudgetExceeded
    );
    let source = graph
        .sources()
        .iter()
        .find(|row| row.module().domain() == Some("App.Layout"))
        .unwrap();
    let copy = Arc::new(snapshot("copy.rava", source.snapshot().text()));
    let good = EquivalentSource {
        snapshot: copy.clone(),
        module: source.module().clone(),
        representative: SnapshotRef {
            file: source.snapshot().file(),
            revision: source.snapshot().revision(),
            content_digest: crate::package::hash(source.snapshot().text().as_bytes()),
        },
    };
    assert!(
        SourceOwnershipTable::new_selected_with_metadata_limit(
            owners(&graph),
            vec![good.clone()],
            &selection,
            &asserted,
            MAX_METADATA_BYTES
        )
        .is_ok()
    );
    let mut foreign = good;
    foreign.representative.file = copy.file();
    assert!(
        SourceOwnershipTable::new_selected_with_metadata_limit(
            owners(&graph),
            vec![foreign],
            &selection,
            &asserted,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
}
