use super::*;
use crate::{
    metadata,
    package::{external::MAX_METADATA_BYTES, host_session::tests::with_locked_session},
};
use rava_source::{SourceLimit, SourceStore};
use std::fs;

const SIMPLE: &str = "domain App\ndef main() ret Int =\n  return 42\n";
const HEADER: &str = "[project]\nname='preview'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";

fn app(package: &Package) -> Arc<SourceSnapshot> {
    package
        .resolved_sources()
        .unwrap()
        .sources()
        .iter()
        .find(|source| source.role() == SourceRole::Application)
        .unwrap()
        .snapshot()
        .clone()
}
fn output(package: &Package) -> String {
    rava_reference::execute(&package.compile(None).unwrap(), Default::default())
        .unwrap()
        .output
}

#[test]
fn application_preview_retains_original_versions_and_refuses_published_build_evidence() {
    with_locked_session(
        false,
        |_| {},
        |session, manifest, standard| {
            let baseline = session
                .load_editor_baseline(manifest, None, standard, 4096)
                .unwrap();
            let original = app(&baseline);
            let revised = original
                .revised(
                    "domain App\r\n# é🌱\r\ndef main() ret Int =\r\n  return 43\r\n".as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap();
            let preview = baseline
                .preview_configuration(std::slice::from_ref(&revised), session.metadata_bytes())
                .unwrap();
            assert_eq!(baseline.input_state(), "locked");
            assert_eq!(preview.input_state(), "local-preview");
            assert!(Arc::ptr_eq(
                baseline.configuration().unwrap(),
                preview.configuration().unwrap()
            ));
            let admitted = app(&preview);
            assert_eq!(
                (admitted.file(), admitted.revision()),
                (revised.file(), revised.revision())
            );
            assert_eq!(admitted.text(), revised.text());
            assert_eq!(original.text(), SIMPLE);
            assert_eq!(output(&baseline), "42\n");
            assert_eq!(output(&preview), "43\n");
            assert_eq!(preview.clone().input_state(), "local-preview");
            assert!(metadata::checked_package(&preview, metadata::View::Local).is_ok());
            for error in [
                metadata::checked_package(&preview, metadata::View::Public).unwrap_err(),
                preview
                    .compile_configured_with_retained(None, 0)
                    .err()
                    .unwrap(),
                preview.capture_resolved().err().unwrap(),
            ] {
                assert_eq!(error[0].code, "E_MANIFEST");
                assert!(
                    error[0]
                        .labels
                        .iter()
                        .all(|label| baseline.manifest_source.slice(label.span).is_ok())
                );
            }
            let envelope =
                local::envelope::LocalSelection::begin(preview.configuration().unwrap(), None)
                    .unwrap()
                    .finish(preview.resolved_sources().unwrap(), MAX_METADATA_BYTES)
                    .unwrap();
            let error = super::super::lock::v3::producer::CheckedLock::build(
                &preview,
                &envelope,
                MAX_METADATA_BYTES,
            )
            .err()
            .unwrap();
            assert_eq!(error[0].code, "E_MANIFEST");
            assert!(preview.preview_configuration(&[], 0).is_err());
        },
    );
}

#[test]
fn unchanged_bytes_remain_locked_and_duplicate_foreign_or_dependency_overlays_refuse() {
    with_locked_session(
        false,
        |root| {
            fs::create_dir(root.join("child")).unwrap();
            fs::write(root.join("child/rava.toml"), format!("{HEADER}[package]\nname='child'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n")).unwrap();
            fs::write(
                root.join("child/library.rava"),
                "domain Library\npublic def answer() ret Int =\n  return 7\n",
            )
            .unwrap();
            fs::write(root.join("rava.toml"), format!("{HEADER}[modules]\nApp='app.rava'\n[dependencies.Child]\npath='child/rava.toml'\n")).unwrap();
        },
        |session, manifest, standard| {
            let baseline = session
                .load_editor_baseline(manifest, None, standard, 0)
                .unwrap();
            let original = app(&baseline);
            let equal = original
                .revised(original.text().as_bytes(), SourceLimit::default())
                .unwrap();
            let preview = baseline
                .preview_configuration(std::slice::from_ref(&equal), session.metadata_bytes())
                .unwrap();
            assert_eq!(preview.input_state(), "locked");
            assert_eq!(app(&preview).revision(), equal.revision());
            assert_eq!(output(&preview), "42\n");
            let foreign = SourceStore::default()
                .add("/other/app.rava", SIMPLE.as_bytes(), SourceLimit::default())
                .unwrap();
            let dependency = baseline
                .resolved_sources()
                .unwrap()
                .sources()
                .iter()
                .find(|source| source.role() == SourceRole::LocalDependency)
                .unwrap()
                .snapshot()
                .clone();
            for overlays in [vec![foreign], vec![dependency], vec![equal.clone(), equal]] {
                let error = baseline
                    .preview_configuration(&overlays, session.metadata_bytes())
                    .unwrap_err();
                assert_eq!(error.diagnostics[0].code, "E_MANIFEST");
                assert!(Arc::ptr_eq(&app(&baseline), &original));
            }
        },
    );
}

#[test]
fn dependencies_standard_and_manifests_remain_locked_while_application_disk_bytes_can_change() {
    with_locked_session(
        true,
        |root| {
            fs::create_dir(root.join("child")).unwrap();
            fs::write(root.join("child/rava.toml"), format!("{HEADER}[package]\nname='child'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n")).unwrap();
            fs::write(
                root.join("child/library.rava"),
                "domain Library\npublic def answer() ret Int =\n  return 7\n",
            )
            .unwrap();
            fs::write(root.join("rava.toml"), format!("{HEADER}[modules]\nApp='app.rava'\n[dependencies.Child]\npath='child/rava.toml'\n[standard]\nmodules=['Rava.String']\n")).unwrap();
        },
        |session, manifest, standard| {
            let baseline = session
                .load_editor_baseline(manifest, None, standard, 0)
                .unwrap();
            let original = app(&baseline);
            let revised = original
                .revised(
                    SIMPLE.replace("42", "43").as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap();
            fs::write(
                original.name(),
                "unsaved physical bytes are outside the borrowed inventory",
            )
            .unwrap();
            let preview = baseline
                .preview_configuration(std::slice::from_ref(&revised), session.metadata_bytes())
                .unwrap();
            for source in baseline
                .resolved_sources()
                .unwrap()
                .sources()
                .iter()
                .filter(|source| source.role() != SourceRole::Application)
            {
                let retained = preview
                    .resolved_sources()
                    .unwrap()
                    .sources()
                    .iter()
                    .find(|next| next.snapshot().name() == source.snapshot().name())
                    .unwrap();
                assert_eq!(retained.snapshot().text(), source.snapshot().text());
                assert_eq!(
                    (retained.snapshot().file(), retained.snapshot().revision()),
                    (source.snapshot().file(), source.snapshot().revision())
                );
            }
            fs::write(
                manifest.parent().unwrap().join("child/library.rava"),
                "changed dependency",
            )
            .unwrap();
            let error = baseline
                .preview_configuration(std::slice::from_ref(&revised), session.metadata_bytes())
                .unwrap_err();
            assert!(
                error
                    .diagnostics
                    .iter()
                    .any(|error| error.code == "E_MANIFEST")
            );
            assert_eq!(baseline.input_state(), "locked");
            fs::write(manifest, "changed manifest").unwrap();
            assert!(
                baseline
                    .preview_configuration(&[revised], session.metadata_bytes())
                    .is_err()
            );
        },
    );
}

#[test]
fn malformed_application_retains_overlay_diagnostic_sources_without_replacing_the_baseline() {
    with_locked_session(
        false,
        |_| {},
        |session, manifest, standard| {
            let baseline = session
                .load_editor_baseline(manifest, None, standard, 0)
                .unwrap();
            let original = app(&baseline);
            let revised = original
                .revised(
                    b"domain App\r\ndef main() ret Int =\r\n  return true\r\n",
                    SourceLimit::default(),
                )
                .unwrap();
            let error = baseline
                .preview_configuration(std::slice::from_ref(&revised), session.metadata_bytes())
                .unwrap_err();
            assert!(error.diagnostics.iter().any(|error| error.code == "E_TYPE"));
            assert!(
                error
                    .sources
                    .iter()
                    .any(|source| Arc::ptr_eq(source, &revised))
            );
            assert!(
                error
                    .diagnostics
                    .iter()
                    .flat_map(|error| &error.labels)
                    .all(|label| error
                        .sources
                        .iter()
                        .any(|source| source.slice(label.span).is_ok()))
            );
            assert!(Arc::ptr_eq(&app(&baseline), &original));
            assert_eq!(output(&baseline), "42\n");
        },
    );
}

#[test]
fn baseline_handoff_is_independent_of_prior_external_receipts_and_preview_peak_is_exact() {
    with_locked_session(
        false,
        |_| {},
        |session, manifest, standard| {
            let baseline = session
                .load_editor_baseline(manifest, None, standard, 0)
                .unwrap();
            let other = session
                .load_editor_baseline(manifest, None, standard, 8192 + baseline.metadata_bytes())
                .unwrap();
            assert_eq!(baseline.metadata_bytes(), other.metadata_bytes());
            let original = app(&baseline);
            let revised = original
                .revised(
                    SIMPLE.replace("42", "43").as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap();
            let zero = baseline
                .preview_configuration(std::slice::from_ref(&revised), 0)
                .unwrap();
            let mut low = 0;
            let mut high = MAX_METADATA_BYTES;
            while low < high {
                let middle = low + (high - low).div_ceil(2);
                if baseline
                    .preview_configuration(std::slice::from_ref(&revised), middle)
                    .is_ok()
                {
                    low = middle;
                } else {
                    high = middle - 1;
                }
            }
            assert!(low > baseline.metadata_bytes());
            let exact = baseline
                .preview_configuration(std::slice::from_ref(&revised), low)
                .unwrap();
            assert_eq!(exact.metadata_bytes(), zero.metadata_bytes());
            let error = baseline
                .preview_configuration(&[revised], low + 1)
                .unwrap_err();
            assert!(
                error
                    .diagnostics
                    .iter()
                    .any(|error| error.code == "E_LIMIT")
            );
            assert!(Arc::ptr_eq(&app(&baseline), &original));
        },
    );
}
