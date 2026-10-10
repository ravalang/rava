use crate::{
    package::{Package, local},
    standard::StandardContext,
};
use rava_source::{identity::ModuleIdentity, package_identity::Digest};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn resolved_standard_intrinsics_use_the_recorded_nominal_owners() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "rava-resolved-intrinsic-types-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    fs::create_dir(&fixture.0).unwrap();
    let standard_root = fixture.0.join("standard");
    rava_stdlib::write_payload(&standard_root).unwrap();
    let standard = StandardContext::from_root(&standard_root);
    // Checking each imported module also checks the signatures of its private
    // kernel calls, including nested Codec/Failure and Arguments result types.
    fs::write(fixture.0.join("rava.toml"), "[project]\nname='intrinsic owners'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n[standard]\nmodules=['Rava.String','Rava.Codec','Rava.Json','Rava.Arguments']\n").unwrap();
    fs::write(fixture.0.join("main.rava"), "domain App\nimport Rava.String as Strings\nimport Rava.Codec as Codec\nimport Rava.Json as Json\nimport Rava.Arguments as Arguments\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é🌱\")\n").unwrap();
    let discovery = Arc::new(local::capture(&fixture.0.join("rava.toml")).unwrap());
    let context = local::LocalIdentityContext::new(
        rava_stdlib::LANGUAGE_PROFILE,
        Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
    )
    .unwrap();
    let identities = local::identify_local(&discovery, &context).unwrap();
    let package = Package::from_local_capture(discovery, identities, &standard).unwrap();
    let program = package
        .compile(None)
        .unwrap_or_else(|errors| panic!("{errors:?}"));
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "2\n"
    );

    let (module, mut calls) = package.linked_with_standard(true, None).unwrap();
    let (span, intrinsic) = calls
        .entries
        .iter()
        .find(|(_, i)| i.operation as u32 == 122)
        .cloned()
        .unwrap();
    let owner = calls
        .declarations
        .values_mut()
        .find(|d| {
            matches!(&d.key.module, ModuleIdentity::Standard { domain, .. } if domain == "Rava.String")
                && d.key.name == ["ScalarRange"]
        })
        .unwrap();
    // An identically named declaration in another owner cannot satisfy a
    // Standard intrinsic's contract.
    owner.key.module = ModuleIdentity::Local {
        instance: "a".repeat(64),
        domain: "Rava.String".into(),
    };
    let mut checker = super::Checker::with_standard(&module, false, None, &calls).unwrap();
    let error = checker.standard_signature(&intrinsic, span).unwrap_err();
    assert_eq!(error.code, "E_CORE");
    assert_eq!(error.labels[0].span, span);
}
