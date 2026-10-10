use super::*;
use rava_source::{
    SourceStore,
    identity::{InlineType, PublicTypeIdentity},
};
use std::sync::atomic::{AtomicU64, Ordering};

#[test]
fn example_failure_has_complete_diagnostic_evidence() {
    let source = SourceStore::default()
        .add(
            "café.rava",
            b"def main() ret Int = 42\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let diagnostic = failure(&source, "The example source and its owner differ.");
    let explanation = diagnostic.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert!(explanation.facts.iter().any(|fact| matches!(
        &fact.value,
        FactValue::Source { name, byte_offset: Some(0), byte_length: Some(0) }
            if name == source.name() && fact.origin == Some(source.span(0..0).unwrap())
    )));
}

const PROJECT: &str = "[project]\nname='examples'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-generated-example-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn put(&self, path: &str, bytes: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn app(&self, package: bool, dependencies: &str) {
        let package = if package {
            "[package]\nname='application'\nversion='1.0.0'\nexports=['App']\n"
        } else {
            ""
        };
        self.put(
            "app/rava.toml",
            &format!("{PROJECT}{package}[modules]\nApp='main.rava'\n{dependencies}"),
        );
        self.put("app/main.rava", "domain App\npublic def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return 0\n");
    }
    fn library(&self, path: &str, body: &str) {
        self.put(&format!("{path}/rava.toml"), &format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n"));
        self.put(&format!("{path}/main.rava"), body);
    }
    fn load(&self) -> Package {
        let discovery = Arc::new(local::capture(&self.0.join("app/rava.toml")).unwrap());
        let context = local::LocalIdentityContext::new(
            rava_stdlib::LANGUAGE_PROFILE,
            rava_source::package_identity::Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap();
        let identities = local::identify_local(&discovery, &context).unwrap();
        Package::from_local_capture(
            discovery,
            identities,
            &StandardContext::from_root("/absent-example-standard"),
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(
            "<documentation>",
            text.as_bytes(),
            SourceLimit { max_bytes: 100_000 },
        )
        .unwrap()
}
fn run(example: &PreparedExample<'_>) -> String {
    let program = example.compile().unwrap_or_else(|e| panic!("{e:?}"));
    rava_reference::execute(&program, Default::default())
        .unwrap()
        .output
}

#[test]
fn public_consumer_runs_with_and_without_application_package_metadata() {
    for package_metadata in [false, true] {
        let fixture = Fixture::new();
        fixture.app(package_metadata, "");
        let base = fixture.load();
        let root = base.resolved_sources().unwrap().instances().root().clone();
        let owners = base
            .modules
            .iter()
            .map(|(owner, _)| owner.clone())
            .collect::<Vec<_>>();
        let example = base.prepare_example(source("domain Documentation\nimport App as Application\ndef main() ret Int =\n  return call Application.answer()\n")).unwrap();
        assert_eq!(run(&example), "42\n");
        assert_eq!(base.resolved_sources().unwrap().instances().root(), &root);
        assert_eq!(
            base.modules
                .iter()
                .map(|(owner, _)| owner.clone())
                .collect::<Vec<_>>(),
            owners
        );
        assert!(matches!(
            example.entry().module,
            ModuleIdentity::Standalone { .. }
        ));
        assert!(example.check().unwrap().test().is_err());
    }
}

#[test]
fn equivalent_copies_keep_the_selected_physical_import() {
    let fixture = Fixture::new();
    let library = "domain Library\npublic def answer() ret Int =\n  return 42\n";
    fixture.library("left", library);
    fixture.library("right", library);
    fixture.app(false,"[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n");
    let base = fixture.load();
    let example = base.prepare_example(source("domain Documentation\nimport Left.Library as L\nimport Right.Library as R\ndef main() ret Int =\n  return call R.answer()\n")).unwrap();
    assert_eq!(example.imports[0].target(), example.imports[1].target());
    assert_ne!(
        example.imports[0].physical_target(),
        example.imports[1].physical_target()
    );
    fs::remove_dir_all(fixture.0.join("left")).unwrap();
    fs::remove_dir_all(fixture.0.join("right")).unwrap();
    fs::remove_dir_all(fixture.0.join("app")).unwrap();
    assert_eq!(run(&example), "42\n");
}

#[test]
fn generated_consumer_keeps_public_only_scope() {
    let fixture = Fixture::new();
    fixture.library("library", "domain Library\npublic closed type Secret has\n  value of Int\npublic def make() ret Secret =\n  return Secret {value: 42}\ndef hidden() ret Int =\n  return 42\n");
    fixture.app(false, "[dependencies.Dep]\npath='../library/rava.toml'\n");
    let base = fixture.load();
    for body in [
        "return call L.hidden()",
        "let secret be call L.make()\n  return secret.value",
    ] {
        let example = base
            .prepare_example(source(&format!(
                "domain Documentation\nimport Dep.Library as L\ndef main() ret Int =\n  {body}\n"
            )))
            .unwrap();
        let errors = example.compile().unwrap_err();
        assert!(!errors.is_empty());
        assert!(errors.iter().any(|error| {
            error
                .labels
                .iter()
                .any(|label| label.span.file() == example.source().file())
        }));
    }
}

#[test]
fn attachment_rejects_domain_entry_and_unselected_imports() {
    let fixture = Fixture::new();
    fixture.app(false, "");
    let base = fixture.load();
    for text in [
        "domain App\ndef main() ret Int =\n  return 1\n",
        "domain Documentation\ndef other() ret Int =\n  return 1\n",
        "domain Documentation\nimport Rava.String as S\ndef main() ret Int =\n  return 1\n",
        "domain Documentation\nimport Missing.Library as L\ndef main() ret Int =\n  return 1\n",
    ] {
        assert!(base.prepare_example(source(text)).is_err(), "{text}");
    }
    let mut text = "domain Documentation\ndef main() ret Int =\n  return 1\n".to_owned();
    text.extend(std::iter::repeat_n(' ', 65_537 - text.len()));
    assert!(base.prepare_example(source(&text)).is_err());
}

#[test]
fn checked_evidence_binds_generated_source_and_exact_base() {
    let fixture = Fixture::new();
    fixture.app(false, "");
    let base = fixture.load();
    let binding = CheckedAnalysisBinding {
        base: &base,
        version: 3,
        snapshot: "a".repeat(64),
    };
    let make = |answer| {
        source(&format!(
            "domain Documentation\ntype Token has\n  value of Int\ndef main() ret Bool =\n  return {answer}\n"
        ))
    };
    let first = base.prepare_example(make("true")).unwrap();
    let second = base.prepare_example(make("false")).unwrap();
    let checked = first.check().unwrap();
    assert!(checked.test().is_ok());
    let context = first.evidence_context(&binding, &checked).unwrap();
    let next = second
        .evidence_context(&binding, &second.check().unwrap())
        .unwrap();
    assert_ne!(context.analysis_snapshot(), next.analysis_snapshot());
    assert!(second.evidence_context(&binding, &checked).is_err());
    let ty = InlineType::Named {
        declaration: SymbolKey {
            module: context.generated_owner().clone(),
            kind: SymbolKind::Record,
            name: vec!["Token".into()],
        },
        arguments: vec![],
        opaque: false,
    };
    let mut identity = PublicTypeIdentity {
        snapshot: Some(context.analysis_snapshot().into()),
        form: ty,
    };
    context.check_public_type(&identity).unwrap();
    identity.snapshot = Some(next.analysis_snapshot().into());
    assert!(context.check_public_type(&identity).is_err());
    identity.snapshot = None;
    assert!(context.check_public_type(&identity).is_err());
    let other = fixture.load();
    let other_binding = CheckedAnalysisBinding {
        base: &other,
        version: 3,
        snapshot: "a".repeat(64),
    };
    assert!(first.evidence_context(&other_binding, &checked).is_err());
}

#[test]
fn native_proof_binds_the_compiled_generated_body_and_original_entry() {
    let fixture = Fixture::new();
    fixture.app(false, "");
    let base = fixture.load();
    let binding = CheckedAnalysisBinding {
        base: &base,
        version: 3,
        snapshot: "a".repeat(64),
    };
    let first = base.prepare_example(source("domain Documentation\ntype Token has\n  value of Int\ndef main() ret Bool =\n  return true\n")).unwrap();
    let second = base.prepare_example(source("domain Documentation\ntype Token has\n  value of Int\ndef main() ret Bool =\n  return false\n")).unwrap();
    let checked = first.check().unwrap();
    let context = first.evidence_context(&binding, &checked).unwrap();
    let program = first.compile_with_evidence(&binding, &checked).unwrap();
    assert_eq!(
        program.example_evidence().unwrap().analysis_snapshot(),
        context.analysis_snapshot()
    );
    let wire = program
        .example_evidence_bytes(&"c".repeat(64), 32 * 1024 * 1024)
        .unwrap()
        .unwrap();
    let table = rava_core::example_evidence::NativeExampleEvidence::decode(&wire, 32 * 1024 * 1024)
        .unwrap();
    assert_eq!(table.entry(), first.entry());
    assert_eq!(table.source_digest(), context.source_digest());
    assert!(
        second
            .compile()
            .unwrap()
            .with_example_evidence(
                context.base_snapshot(),
                context.analysis_snapshot(),
                &checked.owners,
                32 * 1024 * 1024
            )
            .is_err()
    );
    assert!(
        program
            .with_example_evidence(
                context.base_snapshot(),
                context.analysis_snapshot(),
                &checked.owners,
                32 * 1024 * 1024
            )
            .is_err()
    );
    assert!(
        first
            .compile()
            .unwrap()
            .with_example_evidence(
                &"0".repeat(64),
                context.analysis_snapshot(),
                &checked.owners,
                32 * 1024 * 1024
            )
            .is_err()
    );
    let exact = std::mem::size_of::<rava_core::example_evidence::CheckedExampleEvidence>() + 128;
    assert!(
        first
            .compile()
            .unwrap()
            .with_example_evidence(
                context.base_snapshot(),
                context.analysis_snapshot(),
                &checked.owners,
                exact
            )
            .is_ok()
    );
    assert!(
        first
            .compile()
            .unwrap()
            .with_example_evidence(
                context.base_snapshot(),
                context.analysis_snapshot(),
                &checked.owners,
                exact - 1
            )
            .is_err()
    );
    assert!(
        first
            .compile()
            .unwrap()
            .example_evidence_bytes(&"c".repeat(64), 0)
            .unwrap()
            .is_none()
    );
    assert!(
        base.compile_with_retained(None, rava_source::package_identity::PACKAGE_METADATA_BYTES)
            .is_err()
    );
}

#[test]
fn retained_compile_allowance_applies_during_syntax_diagnostic_enrichment() {
    let fixture = Fixture::new();
    fixture.app(false, "");
    fixture.put(
        "app/main.rava",
        "domain App\ndef main() ret Int =\n  return 1 times\n",
    );
    let package = fixture.load();
    assert!(!package.syntax_diagnostics.is_empty());
    let ordinary = package.compile(None).unwrap_err();
    assert!(ordinary.iter().any(|d| d.code == "E_PARSE"));
    assert!(!ordinary.iter().any(|d| d.code == "E_LIMIT"));
    let limited = package
        .compile_with_retained(None, rava_source::package_identity::PACKAGE_METADATA_BYTES)
        .unwrap_err();
    assert!(limited.iter().any(|d| d.code == "E_PARSE"));
    assert!(limited.iter().any(|d| d.code == "E_LIMIT"));
}
