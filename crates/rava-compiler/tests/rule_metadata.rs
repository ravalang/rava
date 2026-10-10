mod support;
use rava_core::{RuleMetadata, Type, TypeRole, VerifiedProgram};
use rava_runtime::evidence::{ProjectionContext, TestAssertion};
use rava_source::{
    Diagnostic, SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
    evidence::OmissionCause,
    identity::{ModuleIdentity, SymbolKind},
};

fn compile(text: &str) -> VerifiedProgram {
    let source = SourceStore::default()
        .add("rules.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap_or_else(|errors| panic!("{errors:#?}"))
}
// Isolate descriptor validation from generated rule-check bodies. Source
// programs separately retain the immutable rules used during concept admission.
fn descriptors(rules: Vec<RuleMetadata>) -> Result<VerifiedProgram, rava_core::VerificationError> {
    rava_core::verify(vec![])?.with_rules(rules)
}
fn assessment(public: bool, value: i32) -> VerifiedProgram {
    compile(&format!(
        "domain Rules\n{}rule positive for Int =\n  it > 0\ndef main() ret Assessment of (Int) =\n  return {value} should satisfy positive\n",
        if public { "public " } else { "" }
    ))
}
fn observe(program: &VerifiedProgram) -> TestAssertion {
    let context = ProjectionContext {
        snapshot: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        declaration: None,
        operation: None,
    };
    let result = rava_reference::test_execution::execute_test_with_requests(
        program,
        Default::default(),
        vec![],
        &context,
        Default::default(),
    );
    assert!(result.failure.is_none(), "{:?}", result.failure);
    result.assertion.unwrap()
}
fn failure(program: &VerifiedProgram) -> Diagnostic {
    let TestAssertion::Failed(diagnostic) = observe(program) else {
        panic!("expected a failed assertion")
    };
    diagnostic.explanation.as_ref().unwrap().validate().unwrap();
    *diagnostic
}
fn rule_results(diagnostic: &Diagnostic) -> Vec<(&str, &str)> {
    diagnostic
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .iter()
        .filter_map(|fact| match &fact.value {
            FactValue::RuleResult {
                name,
                fingerprint,
                passed,
            } => {
                assert!(!passed);
                Some((name.as_str(), fingerprint.as_str()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn assessment_only_program_retains_checked_public_rule_evidence() {
    let program = assessment(true, -1);
    assert!(
        program
            .metadata()
            .iter()
            .all(|m| m.role != TypeRole::Validated)
    );
    assert_eq!(program.rules().len(), 1);
    let rule = &program.rules()[0];
    assert_eq!(rule.key.kind, SymbolKind::Rule);
    assert_eq!(rule.key.name, ["positive"]);
    assert_eq!(
        rule.key.module,
        ModuleIdentity::Standalone {
            domain: Some("Rules".into())
        }
    );
    assert_eq!(rule.subject, Type::Int.native_kind());
    assert!(rule.public);
    assert!(rava_source::identity::valid_digest(&rule.fingerprint));
    let diagnostic = failure(&program);
    assert_eq!(
        diagnostic.explanation.as_ref().unwrap().reason,
        Reason::TestConcerns
    );
    assert_eq!(
        rule_results(&diagnostic),
        [("Rules.positive", rule.fingerprint.as_str())]
    );
    assert!(matches!(
        observe(&assessment(true, 1)),
        TestAssertion::Passed
    ));
}

#[test]
fn private_rule_descriptor_remains_internal_to_observation() {
    let program = assessment(false, -1);
    assert!(!program.rules()[0].public);
    let diagnostic = failure(&program);
    assert!(rule_results(&diagnostic).is_empty());
    let explanation = diagnostic.explanation.as_ref().unwrap();
    assert!(explanation.facts.iter().any(|fact| matches!(
        fact.value,
        FactValue::EvidenceOmitted {
            cause: OmissionCause::Protected,
            ..
        }
    )));
    assert!(!format!("{explanation:?}").contains("positive"));
    assert!(!format!("{explanation:?}").contains(&program.rules()[0].fingerprint));
}

#[test]
fn repeated_rule_uses_share_the_descriptor_and_preserve_ordinary_execution() {
    let program = compile(
        "domain Rules\npublic rule positive for Int =\n  it > 0\ndef main() ret Bool =\n  let assessment be 0 should satisfy positive\n  let concerns be call size(of: assessment.concerns)\n  return when 42 must satisfy positive\n    is perfect with checked then\n      yield checked.value == 42 and concerns == (call size(of: [1]))\n    is imperfect with reason then\n      yield false\n",
    );
    assert_eq!(program.rules().len(), 1);
    assert!(
        program
            .metadata()
            .iter()
            .any(|m| m.role == TypeRole::Validated)
    );
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
}

#[test]
fn core_rejects_duplicate_conflicting_and_malformed_rule_descriptors() {
    let program = assessment(true, -1);
    let rule = program.rules()[0].clone();
    assert!(descriptors(vec![rule.clone(), rule.clone()]).is_err());
    for mutation in 0..6 {
        let mut changed = rule.clone();
        match mutation {
            0 => changed.key.kind = SymbolKind::Function,
            1 => changed.fingerprint = "invalid".into(),
            2 => changed.key.name.clear(),
            3 => changed.subject = u32::MAX,
            4 => {
                changed.key.module = ModuleIdentity::Standard {
                    bundle_digest: "bad".into(),
                    domain: "Rules".into(),
                }
            }
            _ => changed.key.name[0].push('\n'),
        }
        assert!(descriptors(vec![changed]).is_err(), "mutation {mutation}");
    }
    let mut other = rule.clone();
    other.subject = Type::Bool.native_kind();
    assert!(descriptors(vec![rule.clone(), other.clone()]).is_ok());
    other.public = false;
    assert!(descriptors(vec![rule.clone(), other.clone()]).is_err());
    other.public = true;
    other.fingerprint = "f".repeat(64);
    assert!(descriptors(vec![rule, other]).is_err());
}

#[test]
fn nominal_subject_requires_its_checked_form() {
    let program = compile(
        "public type Value has\n  number of Int\npublic rule positive for Value =\n  it.number > 0\ndef main() ret Assessment of (Value) =\n  return Value {number: -1} should satisfy positive\n",
    );
    assert_eq!(program.rules().len(), 1);
    let subject = program.rules()[0].subject;
    assert!(subject > 4);
    assert_eq!(rule_results(&failure(&program))[0].0, "positive");
    let mut metadata = program.metadata().to_vec();
    for row in &mut metadata {
        row.form = None;
        row.rule_public = None;
    }
    assert!(
        support::reverify(
            &program,
            program.functions().to_vec(),
            program.records().to_vec(),
            program.variants().to_vec(),
            metadata,
        )
        .is_err()
    );
}

#[test]
fn rule_transport_admits_exact_encoded_bytes_and_shared_metadata_budget() {
    let program = assessment(true, -1);
    let mut rule = program.rules()[0].clone();
    rule.key.name = vec!["café \\\" sentinel".into()];
    let length = serde_json::to_vec(&rule).unwrap().len();
    assert_eq!(rule.encoded_len(length).unwrap(), length);
    assert!(rule.encoded_len(length - 1).is_err());
    rule.key.name = vec!["x".repeat(60_000)];
    assert!(descriptors(vec![rule.clone()]).is_ok());
    rule.key.name[0] = "\\".repeat(40_000);
    assert!(rule.key.field_bytes(65_536).is_ok());
    assert!(descriptors(vec![rule]).is_err());
    let rules: Vec<RuleMetadata> = (0..20)
        .map(|index| {
            let mut rule = program.rules()[0].clone();
            rule.key.name = vec![format!("{index}{}", "x".repeat(60_000))];
            rule
        })
        .collect();
    assert!(descriptors(rules).is_err());
}

#[test]
fn imported_rule_uses_keep_original_project_identity_and_public_evidence() {
    struct Directory(std::path::PathBuf);
    impl Directory {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("rava-rule-metadata-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let root = Directory(path);
    std::fs::write(
        root.path().join("model.rava"),
        "domain Model\npublic rule positive for Int =\n  it > 0\n",
    )
    .unwrap();
    std::fs::write(root.path().join("app.rava"), "domain App\nimport Model as M\ndef main() ret Assessment of (Int) =\n  return -1 should satisfy M.positive\n").unwrap();
    std::fs::write(root.path().join("rava.toml"), "[project]\nname='rules'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n").unwrap();
    let package = rava_compiler::package::Package::load(&root.path().join("rava.toml")).unwrap();
    let program = package.compile(None).unwrap();
    let rule = &program.rules()[0];
    assert_eq!(
        rule.key.module,
        ModuleIdentity::Project {
            domain: "Model".into()
        }
    );
    assert_eq!(rule.key.name, ["positive"]);
    assert_eq!(
        rule_results(&failure(&program)),
        [("Model.positive", rule.fingerprint.as_str())]
    );
}
