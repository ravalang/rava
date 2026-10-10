use super::*;
use crate::package::local::immutable::CapturedStandardInput;

fn runnable(fixture: &Fixture) -> StandardContext {
    fixture.app();
    fixture.put("main.rava", "domain App\nimport App.Layout as Layout\ndef main() ret Int =\n  return call Layout.width()\n");
    let standard = fixture.0.join("standard");
    rava_stdlib::write_payload(&standard).unwrap();
    StandardContext::from_root(standard)
}
fn output(package: &Package) -> String {
    rava_reference::execute(&package.compile(None).unwrap(), Default::default())
        .unwrap()
        .output
}
#[test]
fn live_activation_checks_all_rows_and_runs_the_explicit_selected_original() {
    let f = Fixture::new();
    let context = runnable(&f);
    for (row, expected, path) in [
        ("standard", "80\n", "layout.rava"),
        ("compact", "40\n", "compact.rava"),
    ] {
        let configuration = selected(row);
        let package = Package::capture_configured(
            &f.0.join("rava.toml"),
            configuration.clone(),
            &context,
            8192,
        )
        .unwrap_or_else(|error| panic!("{:?}", error.diagnostics));
        assert!(Arc::ptr_eq(
            package.configuration().unwrap(),
            &configuration
        ));
        let graph = package.resolved_sources().unwrap();
        assert_eq!(graph.content().checked_row_count(), Some(2));
        assert_eq!(graph.content().contracts().unwrap().len(), 2);
        assert_eq!(graph.discovery().nodes()[0].files().len(), 3);
        let source = graph
            .sources()
            .iter()
            .find(|source| source.module().domain() == Some("App.Layout"))
            .unwrap();
        assert_eq!(source.relative_path(), path);
        let compiled = package.compile(None).unwrap();
        let ownership = compiled.concepts().unwrap().ownership();
        assert!(
            ownership
                .owner(source.snapshot().file(), source.snapshot().revision())
                .is_some()
        );
        let inactive = graph.discovery().nodes()[0]
            .files()
            .iter()
            .find(|file| file.path().as_str() != path && file.path().as_str() != "main.rava")
            .unwrap()
            .source();
        assert!(
            ownership
                .owner(inactive.file(), inactive.revision())
                .is_none()
        );
        assert_eq!(
            rava_reference::execute(&compiled, Default::default())
                .unwrap()
                .output,
            expected
        );
    }
}
#[test]
fn immutable_activation_rechecks_complete_sources_after_all_paths_are_removed() {
    let f = Fixture::new();
    let context = runnable(&f);
    let capture = f.capture("compact");
    let inputs = copies(&capture);
    let expected_source = inputs[0]
        .files
        .iter()
        .find(|(path, _)| path == "compact.rava")
        .unwrap()
        .1
        .clone();
    let modules = capture
        .materialize_selected(&context, crate::package::local::CapturedStandard::Live, 0)
        .unwrap();
    let standards = modules
        .sources()
        .iter()
        .filter(|source| source.node().is_none())
        .map(|source| CapturedStandardInput {
            domain: source.module().domain().unwrap().to_owned(),
            path: source.relative_path().to_owned(),
            source: Arc::clone(source.snapshot()),
        })
        .collect();
    drop(modules);
    fs::remove_dir_all(&f.0).unwrap();
    let package =
        Package::from_immutable_inputs(inputs, standards, selected("compact"), 8192).unwrap();
    let graph = package.resolved_sources().unwrap();
    assert_eq!(graph.content().checked_row_count(), Some(2));
    let source = graph
        .sources()
        .iter()
        .find(|source| source.relative_path() == "compact.rava")
        .unwrap();
    assert_eq!(source.snapshot().file(), expected_source.file());
    assert_eq!(source.snapshot().revision(), expected_source.revision());
    assert_eq!(source.snapshot().text(), expected_source.text());
    assert_eq!(output(&package), "40\n");
}
#[test]
fn activation_reports_an_inactive_type_error_on_its_original_source() {
    let f = Fixture::new();
    let context = runnable(&f);
    f.put(
        "compact.rava",
        "domain App.Layout\n# café 🌱\npublic def width() ret Int =\n  return \"bad\"\n",
    );
    let error =
        Package::capture_configured(&f.0.join("rava.toml"), selected("standard"), &context, 0)
            .err()
            .unwrap();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_TYPE")
    );
    for label in error
        .diagnostics
        .iter()
        .flat_map(|diagnostic| &diagnostic.labels)
    {
        assert!(
            error
                .sources
                .iter()
                .any(|source| source.slice(label.span).is_ok())
        );
    }
    assert!(
        error
            .sources
            .iter()
            .any(|source| source.name().ends_with("compact.rava")
                && source.text().contains("café 🌱"))
    );
}
#[test]
fn activation_refuses_different_private_layouts_in_the_common_contract() {
    let f = Fixture::new();
    let context = runnable(&f);
    let source = "domain App.Layout\npublic type Token has\n  private value of Int\npublic def width() ret Int =\n  return 80\n";
    f.put("layout.rava", source);
    f.put(
        "compact.rava",
        &source.replace("private value of Int", "private value of String"),
    );
    let error =
        Package::capture_configured(&f.0.join("rava.toml"), selected("standard"), &context, 0)
            .err()
            .unwrap();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_INTERFACE"),
        "{:?}",
        error.diagnostics
    );
    assert!(
        error
            .diagnostics
            .iter()
            .flat_map(|diagnostic| &diagnostic.labels)
            .all(|label| {
                error
                    .sources
                    .iter()
                    .any(|source| source.slice(label.span).is_ok())
            })
    );
}
#[test]
fn full_activation_uses_the_nonzero_caller_baseline_at_an_exact_boundary() {
    let configuration = plain();
    let manifest = format!("{PROJECT}[modules]\nApp='main.rava'\n");
    let node = crate::package::local::snapshots::SnapshotNodeInput {
        manifest: snapshot("/removed/rava.toml", &manifest),
        files: vec![(
            "main.rava".into(),
            snapshot(
                "/removed/main.rava",
                "domain App\ndef main() ret Int =\n  return 42\n",
            ),
        )],
        local_edges: vec![],
    };
    let build = |retained| {
        Package::from_immutable_inputs(
            vec![crate::package::local::snapshots::SnapshotNodeInput {
                manifest: node.manifest.clone(),
                files: node.files.clone(),
                local_edges: node.local_edges.clone(),
            }],
            vec![],
            configuration.clone(),
            retained,
        )
    };
    let package = build(8192).unwrap();
    assert_eq!(output(&package), "42\n");
    assert_eq!(
        package
            .resolved_sources()
            .unwrap()
            .content()
            .checked_row_count(),
        Some(1)
    );
    let (mut low, mut high) = (8192, MAX_METADATA_BYTES);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if build(middle).is_ok() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    assert!(build(low).is_ok());
    let error = build(low + 1).err().unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert!(
        error
            .labels
            .iter()
            .all(|label| node.manifest.slice(label.span).is_ok()
                || node.files[0].1.slice(label.span).is_ok())
    );
}
