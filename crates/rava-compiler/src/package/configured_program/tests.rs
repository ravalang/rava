use super::*;
use crate::configuration_fixture;
use crate::package::{StandardContext, hash};
use rava_source::{
    SourceLimit, SourceStore,
    identity::{ModuleIdentity, SymbolKind},
};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(
            "/retained/program.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
}
fn package(text: &str) -> Package {
    let original = source(text);
    let domain = rava_syntax::parse(&original).unwrap().domain;
    Package::from_immutable_standalone(
        original,
        domain.as_deref(),
        vec![],
        Arc::new(configuration_fixture::configuration(hash)),
        0,
    )
    .unwrap()
}
fn assert_original_error(base: &Package, error: &Diagnostic, code: &str) {
    assert_eq!(error.code, code);
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(!error.labels.is_empty());
    for label in &error.labels {
        assert!(base.manifest_source.slice(label.span).is_ok());
    }
}
fn output(program: &ConfiguredProgram<'_>) -> String {
    rava_reference::execute(program.program(), Default::default())
        .unwrap()
        .output
}
const BASE: &str = "domain App\npublic def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return call answer()\n";
#[test]
fn ordinary_named_and_domainless_programs_keep_exact_configuration() {
    for text in [BASE, "def main() ret Int =\n  return 42\n"] {
        let base = package(text);
        let configured = base.compile_configured_with_retained(None, 4096).unwrap();
        assert_eq!(output(&configured), "42\n");
        assert!(std::ptr::eq(
            configured.configuration(),
            base.configuration().unwrap().as_ref()
        ));
        assert!(std::ptr::eq(configured._base, &base));
        for source in configured.program().sources() {
            assert_eq!(
                configured.shared_generated_source_metadata_bytes(source),
                None
            );
        }
        assert_eq!(
            configured.additional_metadata_bytes(),
            size_of::<ConfiguredProgram>() + program_metadata(configured.program())
        );
        assert!(
            base.compile_configured_with_retained(None, MAXIMUM)
                .err()
                .unwrap()
                .iter()
                .any(|d| d.code == "E_LIMIT")
        );
    }
}
#[test]
fn canonical_entry_keeps_original_identity_and_rejects_foreign_keys() {
    for domain in [Some("App"), None] {
        let base = package(&format!(
            "{}public def answer() ret Int =\n  return call main()\ndef main() ret Int =\n  return 42\n",
            domain.map_or(String::new(), |d| format!("domain {d}\n"))
        ));
        let key = SymbolKey {
            module: ModuleIdentity::Standalone {
                domain: domain.map(Into::into),
            },
            kind: SymbolKind::Function,
            name: vec!["answer".into()],
        };
        let compiled = base
            .compile_configured_entry_with_retained(&key, 2048)
            .unwrap();
        assert_eq!(output(&compiled), "42\n");
        assert!(
            compiled
                .program()
                .concepts()
                .unwrap()
                .ownership()
                .declaration(&key)
                .is_some()
        );
        let mut foreign = key.clone();
        foreign.module = ModuleIdentity::Standalone {
            domain: Some("Foreign".into()),
        };
        assert!(
            base.compile_configured_entry_with_retained(&foreign, 0)
                .is_err()
        );
        foreign = key;
        foreign.name = vec!["missing".into()];
        assert!(
            base.compile_configured_entry_with_retained(&foreign, 0)
                .is_err()
        );
    }
}
#[test]
fn absent_configuration_is_an_original_source_diagnostic() {
    let mut base = package(BASE);
    base.configuration = None;
    assert!(base.compile(None).is_ok());
    let errors = base
        .compile_configured_with_retained(None, 0)
        .err()
        .unwrap();
    assert_original_error(&base, &errors[0], "E_MANIFEST");
    assert_eq!(
        errors[0].explanation.as_ref().unwrap().reason,
        Reason::PackageInput
    );
    assert!(base.manifest_source.slice(errors[0].labels[0].span).is_ok());
    let key = SymbolKey {
        module: ModuleIdentity::Standalone {
            domain: Some("App".into()),
        },
        kind: SymbolKind::Function,
        name: vec!["answer".into()],
    };
    assert_eq!(
        base.compile_configured_entry_with_retained(&key, 0)
            .err()
            .unwrap()[0]
            .code,
        "E_MANIFEST"
    );
}
#[test]
fn final_receipt_admission_accepts_exact_and_rejects_one_byte_short() {
    let base = package(BASE);
    let c = base.configuration().unwrap().as_ref();
    let program = base.compile(None).unwrap();
    let extra = MAXIMUM
        - base.metadata_bytes()
        - size_of::<ConfiguredProgram>()
        - program_metadata(&program);
    let compiled = finish(&base, c, program, &base.manifest_source, extra, 0, 0).unwrap();
    assert_eq!(
        base.metadata_bytes() + extra + compiled.additional_metadata_bytes(),
        MAXIMUM
    );
    drop(compiled);
    let error = finish(
        &base,
        c,
        base.compile(None).unwrap(),
        &base.manifest_source,
        extra + 1,
        0,
        0,
    )
    .err()
    .unwrap();
    assert_original_error(&base, &error[0], "E_LIMIT");
    let exact_header = MAXIMUM - base.metadata_bytes() - size_of::<ConfiguredProgram>();
    assert!(begin(&base, &base.manifest_source, exact_header, 0).is_ok());
    let errors = begin(&base, &base.manifest_source, exact_header + 1, 0)
        .err()
        .unwrap();
    assert_original_error(&base, &errors[0], "E_LIMIT");
}
#[test]
fn example_transfers_generated_snapshot_after_temporary_inputs_drop() {
    let base = package(BASE);
    let (configured, generated, weak, base_digest, snapshot_bytes) = {
        let binding = base
            .checked_analysis_binding_with_retained(3, 4096)
            .unwrap();
        let prepared = base.prepare_example_with_retained(source("domain Documentation\nimport App as App\ndef main() ret Bool =\n  return call App.answer() is 42\n"), binding.metadata_bytes() + 4096).unwrap();
        let checked = prepared
            .check_with_retained(binding.metadata_bytes() + 4096)
            .unwrap();
        let generated = (prepared.source().file(), prepared.source().revision());
        let weak = Arc::downgrade(prepared.source());
        let snapshot_bytes = local::snapshot_metadata(prepared.source()) + 2 * size_of::<usize>();
        let configured = prepared
            .compile_configured_with_evidence_retained(&binding, &checked, 4096)
            .unwrap();
        (
            configured,
            generated,
            weak,
            binding.snapshot().to_owned(),
            snapshot_bytes,
        )
    };
    assert_eq!(output(&configured), "true\n");
    let snapshot = weak
        .upgrade()
        .expect("program retains the generated snapshot");
    assert_eq!((snapshot.file(), snapshot.revision()), generated);
    assert_eq!(
        configured.shared_generated_source_metadata_bytes(&snapshot),
        Some(snapshot_bytes)
    );
    let separate = Arc::new(snapshot.as_ref().clone());
    assert_eq!(
        configured.shared_generated_source_metadata_bytes(&separate),
        None
    );
    assert_eq!(
        configured.shared_generated_source_metadata_bytes(&base.manifest_source),
        None
    );
    assert_eq!(
        configured
            .program()
            .example_evidence()
            .unwrap()
            .base_snapshot(),
        base_digest
    );
    assert_eq!(
        configured.additional_metadata_bytes(),
        size_of::<ConfiguredProgram>() + program_metadata(configured.program()) + snapshot_bytes
    );
    assert!(std::ptr::eq(
        configured.configuration(),
        base.configuration().unwrap().as_ref()
    ));
}
#[test]
fn resolved_fixed_package_keeps_its_admitted_configuration() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "rava-configured-program-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let cleanup = Cleanup(path);
    fs::write(cleanup.0.join("rava.toml"), "[project]\nname='program'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n").unwrap();
    fs::write(cleanup.0.join("main.rava"), BASE).unwrap();
    let configuration = Arc::new(configuration_fixture::configuration(hash));
    let base = Package::capture_configured(
        &cleanup.0.join("rava.toml"),
        configuration.clone(),
        &StandardContext::from_root(cleanup.0.join("standard")),
        2048,
    )
    .unwrap();
    let compiled = base.compile_configured_with_retained(None, 4096).unwrap();
    assert!(base.resolved_sources().is_some());
    assert!(std::ptr::eq(
        compiled.configuration(),
        configuration.as_ref()
    ));
    assert_eq!(output(&compiled), "42\n");
}
