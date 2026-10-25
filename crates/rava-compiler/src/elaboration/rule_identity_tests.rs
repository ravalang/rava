use super::*;
use crate::{
    package::local::{LocalIdentityContext, capture, identify_local, materialize_local},
    standard::StandardContext,
};
use rava_source::{SourceLimit, SourceStore, package_identity::Digest};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const PROJECT: &str = "[project]\nname='rule-identities'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
const RULES: &str = "domain Rules\nimport Left.Shared as Left\nimport Right.Shared as Right\ntype Payload has\n  count of Int\nalias Detail to Payload\npublic type Team has\n  people of List of Int\n  and detail of Detail\nnoun team names Team\ndef selected(value of Team) ret List of Int =\n  return [call Left.answer(), call Right.answer()]\nmembers people of Team use selected\npublic A valid team must have at least 2 people\npublic def accepted(value of Team) ret Bool =\n  return value satisfies valid team\n";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-resolved-rules-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Self(root);
        for directory in ["root", "rules", "left", "right"] {
            fs::create_dir(fixture.0.join(directory)).unwrap();
        }
        fixture.write(
            "root/main.rava",
            "domain Application\ndef main() ret Int =\n  return 42\n",
        );
        fixture.write("root/rava.toml", &format!("{PROJECT}[modules]\nApplication='main.rava'\n[dependencies.Rules]\npath='../rules/rava.toml'\n"));
        fixture.write("rules/main.rava", RULES);
        fixture.write("rules/rava.toml", &format!("{PROJECT}[package]\nname='rules'\nversion='1.0.0'\nexports=['Rules']\n[modules]\nRules='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"));
        for (directory, value) in [("left", 1), ("right", 2)] {
            fixture.write(
                &format!("{directory}/main.rava"),
                &format!("domain Shared\npublic def answer() ret Int =\n  return {value}\n"),
            );
            fixture.write(&format!("{directory}/rava.toml"), &format!("{PROJECT}[package]\nname='{directory}'\nversion='1.0.0'\nexports=['Shared']\n[modules]\nShared='main.rava'\n"));
        }
        fixture
    }
    fn write(&self, path: &str, text: &str) {
        fs::write(self.0.join(path), text).unwrap();
    }
    fn inspect(&self) -> (String, String, Vec<String>) {
        let discovery = Arc::new(capture(&self.0.join("root/rava.toml")).unwrap());
        let identities = identify_local(
            &discovery,
            &LocalIdentityContext::new(
                "0.1/M06-04-tasks",
                Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let context = StandardContext::from_root("/absent-resolved-rule-standard");
        let package = materialize_local(discovery, identities, &context)
            .unwrap()
            .into_package(&context)
            .unwrap();
        let (module, calls) = package.linked_with_standard(true, None).unwrap();
        let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
        checker.check_all().unwrap();
        let (name, rule) = checker
            .rules
            .iter()
            .find(|(name, _)| checker.authored_rule_name(name) == "valid team")
            .unwrap();
        assert_eq!(rule.threshold.as_deref(), Some("2"));
        assert_eq!(rule.policy.as_deref(), Some("occurrences"));
        assert!(rule.selector.is_some());
        (
            name.clone(),
            rule.fingerprint.clone(),
            rule.dependencies.clone(),
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn resolved_sentence_uses_authored_vocabulary_and_keeps_same_display_dependencies() {
    let fixture = Fixture::new();
    let (_, fingerprint, dependencies) = fixture.inspect();
    assert_eq!(fingerprint.len(), 64);
    assert_eq!(
        dependencies
            .iter()
            .filter(|name| name.as_str() == "Shared.answer")
            .count(),
        2
    );
    assert!(dependencies.iter().any(|name| name == "Rules.selected"));
    assert!(dependencies.iter().any(|name| name == "Rules.Team"));
    assert!(dependencies.iter().any(|name| name == "Rules.Payload"));
    assert!(
        dependencies
            .iter()
            .all(|name| !name.contains("$rava_link$"))
    );
}

#[test]
fn unrelated_module_reorders_linker_ordinals_without_changing_the_rule() {
    let fixture = Fixture::new();
    let (name, fingerprint, _) = fixture.inspect();
    fixture.write(
        "root/extra.rava",
        "domain Extra\npublic def unused() ret Int =\n  return 7\n",
    );
    fixture.write("root/rava.toml", &format!("{PROJECT}[modules]\nApplication='main.rava'\nExtra='extra.rava'\n[dependencies.Rules]\npath='../rules/rava.toml'\n"));
    let (shifted, unchanged, _) = fixture.inspect();
    assert_ne!(name, shifted);
    assert_eq!(fingerprint, unchanged);
}

#[test]
fn changed_reachable_helper_or_nested_type_changes_the_rule() {
    let fixture = Fixture::new();
    let (_, fingerprint, _) = fixture.inspect();
    fixture.write(
        "left/main.rava",
        "domain Shared\npublic def answer() ret Int =\n  return 3\n",
    );
    let (_, changed_helper, _) = fixture.inspect();
    assert_ne!(fingerprint, changed_helper);
    fixture.write(
        "rules/main.rava",
        &RULES.replace("count of Int", "count of String"),
    );
    let (_, changed_type, dependencies) = fixture.inspect();
    assert_ne!(changed_helper, changed_type);
    assert!(dependencies.iter().any(|name| name == "Rules.Payload"));
}

#[test]
fn checked_type_reference_collection_keeps_original_file_and_revision() {
    let mut store = SourceStore::default();
    let first = store
        .add(
            "first.rava",
            b"type Sample has\n  value of Int\ntype Other has\n  value of Int\n",
            SourceLimit::default(),
        )
        .unwrap();
    let second = store
        .add(
            "second.rava",
            first.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let revised = store
        .revise(
            first.file(),
            first.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ast::parse(&first).unwrap();
    let mut calls = crate::standard_intrinsics::Calls::default();
    let owner = crate::source_ownership::collect(
        first.clone(),
        &module,
        rava_source::identity::ModuleIdentity::Standalone { domain: None },
    );
    calls.linked_symbols = Some(Arc::new(
        crate::package::local::LinkedSymbols::from_sources(&vec![owner], 0, None).unwrap(),
    ));
    let checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    let at = first.span(5..11).unwrap();
    checker
        .name_origin("Sample", "type", at, None, false)
        .unwrap();
    checker
        .name_origin("Other", "type", second.span(5..11).unwrap(), None, false)
        .unwrap();
    checker
        .name_origin("Other", "type", revised.span(5..11).unwrap(), None, false)
        .unwrap();
    let mut found = BTreeSet::new();
    checker.referenced_types(at, 0..first.text().len(), &mut found);
    assert_eq!(found, BTreeSet::from(["Sample".into()]));
}
