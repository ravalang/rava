use rava_compiler::package::manifest::{Dependency, Manifest};
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use std::sync::Arc;

const HEADER: &str = "# café 🌱\r\n[project]\r\nname='My application with spaces'\r\nlanguage='0.0.1'\r\nunicode='16.0.0'\r\nmarkdown='commonmark-0.31.2-safe'\r\n[grants]\r\n[modules]\r\n'Commerce.Money'='money.rava'\r\n";
const PACKAGE: &str = "[package]\nname='prices'\nversion='1.4.0'\nexports=['Commerce.Money']\n";
const SOURCE: &str = "[sources.community]\nid='source:11111111111111111111111111111111'\n";
const PUBLISHED: &str = "[dependencies.Prices]\nsource='community'\npackage='package:22222222222222222222222222222222'\nname='prices'\nversion='>=1.4.0 <2.0.0'\n";

fn source(tail: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(
            "rava.toml",
            format!("{HEADER}{tail}").as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
}
fn error(tail: &str, fragment: &str) {
    let source = source(tail);
    let diagnostic = Manifest::parse(&source).unwrap_err();
    assert_eq!(diagnostic.code, "E_MANIFEST", "{diagnostic:?}");
    assert_eq!(diagnostic.explanation.as_ref().unwrap().validate(), Ok(()));
    assert!(
        diagnostic
            .labels
            .iter()
            .any(|label| source.slice(label.span).unwrap().contains(fragment)),
        "{diagnostic:?}"
    );
}

#[test]
fn project_names_keep_their_own_grammar_and_optional_package_is_explicit() {
    let old = Manifest::parse(&source("")).unwrap();
    assert!(old.package.is_none());
    assert!(old.dependencies.is_empty());
    let manifest = Manifest::parse(&source(PACKAGE)).unwrap();
    let package = manifest.package.unwrap();
    assert_eq!(package.name.to_string(), "prices");
    assert_eq!(package.version.to_string(), "1.4.0");
    assert_eq!(package.exports, ["Commerce.Money"]);
    assert_eq!(
        manifest.data["project"]["name"].as_str(),
        Some("My application with spaces")
    );
}

#[test]
fn dependency_form_retains_stable_source_key_requirement_and_original_span() {
    let snapshot = source(&format!(
        "{SOURCE}{PUBLISHED}[dependencies.Rules]\npath='../rules/rava.toml'\n"
    ));
    let manifest = Manifest::parse(&snapshot).unwrap();
    let Dependency::Published {
        source_alias,
        package,
        name,
        version,
    } = &manifest.dependencies["Prices"]
    else {
        panic!("published")
    };
    assert_eq!(source_alias, "community");
    assert_eq!(
        package.source_id.to_string(),
        "source:11111111111111111111111111111111"
    );
    assert_eq!(
        package.package_key.to_string(),
        "package:22222222222222222222222222222222"
    );
    assert_eq!(name.to_string(), "prices");
    assert_eq!(version.to_string(), ">=1.4.0 <2.0.0");
    assert!(
        matches!(&manifest.dependencies["Rules"], Dependency::Local { path } if path == "../rules/rava.toml")
    );
    let span = manifest.dependency_span(&snapshot, "Prices").unwrap();
    assert!(snapshot.slice(span).unwrap().contains("source='community'"));
}

#[test]
fn package_metadata_rejects_missing_or_invalid_fields_at_the_authored_value() {
    for (tail, fragment) in [
        (
            "[package]\nname='Prices'\nversion='1.0.0'\nexports=[]",
            "'Prices'",
        ),
        (
            "[package]\nname='prices'\nversion='01.0.0'\nexports=[]",
            "'01.0.0'",
        ),
        (
            "[package]\nname='prices'\nversion='1.0.0+build'\nexports=[]",
            "'1.0.0+build'",
        ),
        (
            "[package]\nname='prices'\nversion='1.0.0'\nexports=['Missing']",
            "'Missing'",
        ),
        (
            "[package]\nname='prices'\nversion='1.0.0'\nexports=['Commerce.Money','Commerce.Money']",
            "'Commerce.Money'",
        ),
        (
            "[package]\nname='prices'\nversion='1.0.0'\nexports=42",
            "42",
        ),
        (
            "[package]\nname='prices'\nversion='1.0.0'\nexports=[]\nurl='https://example.test'",
            "url",
        ),
    ] {
        error(tail, fragment);
    }
    assert!(Manifest::parse(&source("[package]\nname='prices'\nversion='1.0.0'\n")).is_err());
    assert!(Manifest::parse(&source(&PACKAGE.replace("['Commerce.Money']", "[]"))).is_ok());
}

#[test]
fn source_dependency_kinds_and_aliases_are_checked_without_name_lookup() {
    for tail in [
        "[sources.Community]\nid='source:11111111111111111111111111111111'",
        "[sources.community]\nid='source:FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF'",
        "[sources.community]\nid='source:11111111111111111111111111111111'\nurl='https://example.test'",
        "[dependencies.Core]\npath='../rules/rava.toml'",
        "[dependencies.rules]\npath='../rules/rava.toml'",
        "[dependencies.Rules]\npath='../rules/rava.toml'\n[dependencies.RULES]\npath='../other/rava.toml'",
        "[dependencies.Rules]\npath='../rules/rava.toml'\nversion='1.0.0'",
        "[dependencies.Rules]\npath=42",
    ] {
        assert!(Manifest::parse(&source(tail)).is_err(), "{tail}");
    }
    error(PUBLISHED, "'community'");
    error(
        &format!("{SOURCE}{}", PUBLISHED.replace(">=1.4.0 <2.0.0", "^1.4")),
        "'^1.4'",
    );
    error(
        &format!(
            "{SOURCE}{}",
            PUBLISHED.replace(">=1.4.0 <2.0.0", ">=1.4.0-preview <2.0.0")
        ),
        "'>=1.4.0-preview <2.0.0'",
    );
    assert!(
        Manifest::parse(&source(&format!(
            "{SOURCE}{}",
            PUBLISHED.replace(">=1.4.0 <2.0.0", "1.4.0-preview.1")
        )))
        .is_ok()
    );
}

#[test]
fn relative_paths_are_explicit_and_direct_edges_are_bounded() {
    for path in [
        "../rules/rava.toml",
        "rules/rava.toml",
        "./rules/rava.toml",
        "../配置/rava.toml",
    ] {
        assert!(Manifest::parse(&source(&format!("[dependencies.Rules]\npath='{path}'"))).is_ok());
    }
    for path in [
        "/rules/rava.toml",
        "https://example.test/rava.toml",
        "C:/rules/rava.toml",
        "\\\\host\\rules\\rava.toml",
    ] {
        error(&format!("[dependencies.Rules]\npath='{path}'"), path);
    }
    let mut many = String::new();
    for n in 0..64 {
        many.push_str(&format!(
            "[dependencies.Library{n}]\npath='../lib{n}/rava.toml'\n"
        ));
    }
    assert_eq!(
        Manifest::parse(&source(&many)).unwrap().dependencies.len(),
        64
    );
    many.push_str("[dependencies.Last]\npath='../last/rava.toml'\n");
    assert!(Manifest::parse(&source(&many)).is_err());
}

#[test]
fn dependency_role_keeps_host_authority_at_the_application_root() {
    let plain = source("");
    assert!(
        Manifest::parse(&plain)
            .unwrap()
            .validate_dependency(&plain, false)
            .is_err()
    );
    let packaged = source(PACKAGE);
    Manifest::parse(&packaged)
        .unwrap()
        .validate_dependency(&packaged, true)
        .unwrap();
    let local = source(&format!(
        "{PACKAGE}[dependencies.Rules]\npath='../rules/rava.toml'"
    ));
    let manifest = Manifest::parse(&local).unwrap();
    manifest.validate_dependency(&local, false).unwrap();
    let error = manifest.validate_dependency(&local, true).unwrap_err();
    assert_eq!(
        local.slice(error.labels[0].span).unwrap(),
        "'../rules/rava.toml'"
    );
    let adapters = source(&format!("{PACKAGE}[adapters]\n"));
    assert!(
        Manifest::parse(&adapters)
            .unwrap()
            .validate_dependency(&adapters, false)
            .is_err()
    );
    let grants = source(&format!("{PACKAGE}[grants.clock]\nkind='clock'\n"));
    assert!(
        Manifest::parse(&grants)
            .unwrap()
            .validate_dependency(&grants, false)
            .is_err()
    );
}

#[test]
fn resolver_projection_keeps_requirement_origins_and_checked_local_bindings() {
    use rava_compiler::package::external::DependencyTarget;
    use std::collections::BTreeMap;
    let snapshot = source(&format!(
        "{SOURCE}{PUBLISHED}[dependencies.Rules]\npath='../rules/rava.toml'\n"
    ));
    let manifest = Manifest::parse(&snapshot).unwrap();
    assert!(
        manifest
            .resolution_projection(&snapshot, &BTreeMap::new())
            .is_err()
    );
    let mut locals = BTreeMap::from([("Rules".into(), 1)]);
    let projection = manifest.resolution_projection(&snapshot, &locals).unwrap();
    assert_eq!(projection.admitted_bytes, snapshot.text().len());
    let prices = &projection.dependencies[0];
    assert!(matches!(&prices.target, DependencyTarget::Published { .. }));
    let origin = prices.origin.as_ref().unwrap();
    assert_eq!(
        origin.snapshot().slice(origin.span()).unwrap(),
        "'>=1.4.0 <2.0.0'"
    );
    assert!(matches!(
        projection.dependencies[1].target,
        DependencyTarget::Local { node: 1 }
    ));
    locals.insert("Unrelated".into(), 2);
    assert!(manifest.resolution_projection(&snapshot, &locals).is_err());
    let another = source(&format!(
        "{SOURCE}{PUBLISHED}[dependencies.Rules]\npath='../rules/rava.toml'\n"
    ));
    locals.remove("Unrelated");
    assert!(manifest.resolution_projection(&another, &locals).is_err());
    assert!(manifest.validate_dependency(&another, false).is_err());
}

#[test]
fn dependency_locations_belong_to_the_original_snapshot() {
    let text = format!("{SOURCE}{PUBLISHED}");
    let original = source(&text);
    let manifest = Manifest::parse(&original).unwrap();
    assert!(manifest.dependency_span(&original, "Prices").is_some());
    let same_bytes = source(&text);
    assert!(manifest.dependency_span(&same_bytes, "Prices").is_none());
    let moved_entry = source(&format!("# moved\n{text}"));
    assert!(manifest.dependency_span(&moved_entry, "Prices").is_none());
}

#[test]
fn modified_dependency_alias_returns_a_diagnostic() {
    use std::collections::BTreeMap;
    let original = source(&format!("{SOURCE}{PUBLISHED}"));
    let mut manifest = Manifest::parse(&original).unwrap();
    let declaration = manifest.dependencies.remove("Prices").unwrap();
    manifest
        .dependencies
        .insert("invalid alias".into(), declaration);
    let diagnostic = manifest
        .resolution_projection(&original, &BTreeMap::new())
        .unwrap_err();
    assert_eq!(diagnostic.code, "E_MANIFEST");
    assert!(
        diagnostic
            .labels
            .iter()
            .all(|label| original.slice(label.span).is_ok())
    );
}

#[test]
fn unresolved_requirements_are_reported_before_source_loading() {
    use rava_compiler::package::Package;
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path =
        std::env::temp_dir().join(format!("rava-dependency-manifest-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let text = format!("{HEADER}[dependencies.Rules]\npath='../rules/rava.toml'\n");
    std::fs::write(fixture.0.join("rava.toml"), &text).unwrap();
    let error = Package::load(&fixture.0.join("rava.toml")).unwrap_err();
    assert_eq!(error.diagnostics.len(), 1);
    let diagnostic = &error.diagnostics[0];
    assert_eq!(diagnostic.code, "E_MANIFEST");
    assert!(
        diagnostic
            .labels
            .iter()
            .any(|label| error.sources.iter().any(|source| source
                .slice(label.span)
                .is_ok_and(|text| text.contains("path='../rules/rava.toml'"))))
    );
}
