use super::*;
use crate::configuration_fixture;
use crate::package::{Package, local::snapshots::SnapshotNodeInput};
use rava_source::{SourceLimit, SourceStore};
const MAXIMUM: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
const PROGRAM: &str = "domain Model\npublic closed type Box with any Item has\n  value of Item\npublic alias IntBox to Box of (Int)\npublic type Envelope has\n  box of IntBox\npublic def make() ret Envelope =\n  return Envelope {box: Box {value: 42}}\npublic def read(from value of Envelope) ret Int =\n  return value.box's value\npublic rule positive for Int =\n  it > 0\npublic alias Callback to Function (value of Int) ret (Int) requires [Console]\npublic def retain callback(value of Callback) ret Callback =\n  return value\npublic def same with any Item(left of Item, right of Item) ret Bool where Item supports equality =\n  return left is right\npublic def effect() ret Bool requires [Console] =\n  return true\n";
fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn package(resolved: bool) -> Package {
    let configuration = Arc::new(configuration_fixture::configuration(digest));
    let original = source("/unavailable/model.rava", PROGRAM);
    if resolved {
        let manifest = source(
            "/unavailable/rava.toml",
            "[project]\nname='retained'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\n",
        );
        Package::from_immutable_inputs(
            vec![SnapshotNodeInput {
                manifest: manifest.as_ref().clone(),
                files: vec![("model.rava".into(), original.as_ref().clone())],
                local_edges: vec![],
            }],
            vec![],
            configuration,
            0,
        )
        .unwrap()
    } else {
        Package::from_immutable_standalone(original, Some("Model"), vec![], configuration, 0)
            .unwrap()
    }
}
#[test]
fn retained_metadata_preserves_configured_and_resolved_facts() {
    for resolved in [false, true] {
        let package = package(resolved);
        for view in [View::Local, View::Public] {
            let old = checked_package_legacy(&package, view).unwrap();
            let admitted = checked_package_with_retained(&package, view, 4096).unwrap();
            for checked in [&old, admitted.checked()] {
                let catalog = &checked.inputs.toolchain.catalog_digest;
                assert_eq!(catalog, rava_stdlib::CORE_CATALOG_DIGEST);
                assert_ne!(
                    catalog,
                    package.configuration().unwrap().catalog().digest().as_str()
                );
                let mut core_symbols = 0;
                for declaration in &checked.declarations {
                    if let ModuleIdentity::Core { catalog_digest } = &declaration.key.module {
                        assert_eq!(catalog_digest, catalog);
                        core_symbols += 1;
                    }
                }
                assert!(core_symbols > 0);
            }
            assert_eq!(format!("{:?}", old), format!("{:?}", admitted.checked()));
            assert!(admitted.metadata_bytes() > std::mem::size_of::<CheckedMetadata>());
            assert_eq!(
                canonical_inputs(&old, 3).unwrap().bytes(),
                canonical_inputs(admitted.checked(), 3).unwrap().bytes()
            );
        }
    }
}
#[test]
fn retained_metadata_exact_peak_rejects_one_byte_short_and_releases_scratch() {
    for resolved in [false, true] {
        let package = package(resolved);
        let maximum = MAXIMUM - package.metadata_bytes();
        let mut low = 0;
        let mut high = maximum;
        while low < high {
            let middle = low + (high - low) / 2;
            if checked_package_with_retained(&package, View::Local, maximum - middle).is_ok() {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        let admitted = checked_package_with_retained(&package, View::Local, maximum - low).unwrap();
        assert!(
            admitted.metadata_bytes() < low,
            "receipt excludes peak scratch"
        );
        let short =
            checked_package_with_retained(&package, View::Local, maximum - low + 1).unwrap_err();
        assert!(short.iter().all(|error| error.code == "E_LIMIT"));
        let errors = checked_package_with_retained(&package, View::Local, MAXIMUM).unwrap_err();
        assert_eq!(errors[0].code, "E_LIMIT");
        assert_eq!(
            errors[0].explanation.as_ref().unwrap().reason,
            rava_source::diagnostic::Reason::MetadataLimit
        );
        let span = errors[0].labels[0].span;
        assert_eq!(span, package.manifest_source.span(0..0).unwrap());
        errors[0].explanation.as_ref().unwrap().validate().unwrap();
    }
}
#[test]
fn retained_metadata_grows_with_source_comments_and_long_declaration_labels() {
    let small = package(false);
    let first = checked_package_with_retained(&small, View::Local, 0).unwrap();
    let mut program = PROGRAM.to_owned();
    for i in 0..100 {
        program.push_str(&format!("# comment {i}\n"));
    }
    let name = "long ".repeat(32) + "name";
    program.push_str(&format!("public def {name}(from input of List of List of Int) ret List of List of Int =\n  return input\n"));
    let large = Package::from_immutable_standalone(
        source("/unavailable/large.rava", &program),
        Some("Model"),
        vec![],
        small.configuration().unwrap().clone(),
        0,
    )
    .unwrap();
    let second = checked_package_with_retained(&large, View::Local, 0).unwrap();
    assert!(second.metadata_bytes() > first.metadata_bytes());
    assert!(
        second
            .checked()
            .sources
            .iter()
            .map(|s| s.comments.len())
            .sum::<usize>()
            >= 100
    );
    assert_eq!(
        format!("{:?}", checked_package_legacy(&large, View::Local).unwrap()),
        format!("{:?}", second.checked())
    );
}
#[test]
fn standalone_interface_admission_keeps_version_two_shapes() {
    let package = package(false);
    let program = package.compile(None).unwrap();
    let ordinary = package.interfaces(&program).unwrap();
    let bounded = package
        .interfaces_with_metadata_limit(&program, MAXIMUM - package.metadata_bytes())
        .unwrap();
    assert_eq!(ordinary, bounded);
    assert!(package.interfaces_with_metadata_limit(&program, 1).is_err());
}
