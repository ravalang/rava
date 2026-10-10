use super::*;
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
fn capsule() -> capsule::WorkerCapsule {
    let body = "# Café\r\ndef works() ret Bool =\r\n  return true\r\n";
    let digest = capsule::Payload::new(body.into()).sha256;
    let mut value = capsule::Capsule2::new(
        capsule::Binding2 {
            identity_profile: "resolved-v2".into(),
            test: capsule::TestIdentity::Symbol(capsule::SymbolRef {
                snapshot: "a".repeat(64),
                key: SymbolKey {
                    module: ModuleIdentity::Standalone {
                        domain: Some("Tests".into()),
                    },
                    kind: SymbolKind::Function,
                    name: vec!["works".into()],
                },
            }),
            assertion: capsule::Assertion::Bool,
            export_digest: "b".repeat(64),
            snapshot: "a".repeat(64),
            toolchain: toolchain_identity(),
            engine: capsule::Engine::Reference,
            target: rava_stdlib::TARGET.into(),
            configuration: capsule::Configuration2 {
                canonical: "{}\n".into(),
                digest: capsule::Payload::new("{}\n".into()).sha256,
                catalog_digest: "c".repeat(64),
            },
            compiler_input: capsule::Payload::new("{\"version\":2}".into()),
            example_input: None,
            root: capsule::RootIdentity {
                path: b"/tmp/worker".to_vec(),
                device: 1,
                inode: 2,
            },
            root_manifest: None,
            mappings: vec![],
            parameters: vec![],
            declaration: Some(capsule::Declaration2 {
                source: "d".repeat(64),
                digest: digest.clone(),
                original: capsule::OriginalSource2 {
                    file: 11,
                    revision: 2,
                },
                start: 0,
                end: body.len() as u64,
            }),
            sources: capsule::SourceInputs2::from_rows(
                [10, 11]
                    .into_iter()
                    .map(|file| capsule::SourceInput2 {
                        kind: capsule::SourceKind2::Module,
                        key: "d".repeat(64),
                        digest: digest.clone(),
                        original: capsule::OriginalSource2 { file, revision: 2 },
                        name: format!("copy-{file}/Café.rava"),
                        text: body.into(),
                    })
                    .collect(),
            ),
        },
        None,
        0,
    )
    .unwrap();
    // Keep the test fixture's identity fields consistent with the executable.
    value.binding.toolchain = toolchain_identity();
    capsule::WorkerCapsule::Resolved(value)
}
#[test]
fn worker_bulk_map_preserves_each_captured_original_without_a_duplicate_retained_table() {
    let capsule = capsule();
    let (map, legacy) = source_map(&capsule, 1234).unwrap();
    assert!(legacy.is_empty());
    let a = &map.resolved_original(10, 2).unwrap().snapshot;
    let b = &map.resolved_original(11, 2).unwrap().snapshot;
    assert_ne!(a.file(), b.file());
    assert_eq!(a.text(), b.text());
    assert_eq!(a.name(), "copy-10/Café.rava");
    assert_eq!(b.name(), "copy-11/Café.rava");
    let declaration = capsule.binding().declaration.unwrap();
    let original = declaration.original.unwrap();
    let selected = &map
        .resolved_original(original.file, original.revision)
        .unwrap()
        .snapshot;
    assert_eq!(selected.file(), b.file());
    assert!(
        selected
            .span(declaration.start as usize..declaration.end as usize)
            .is_ok()
    );
}
#[test]
fn worker_source_map_counts_capsule_retention_before_copying_originals() {
    let capsule = capsule();
    assert!(source_map(&capsule, capsule::MAX_RESOLVED_METADATA).is_err());
    let (mut map, _) = source_map(&capsule, 0).unwrap();
    let owned = map.resolved_metadata_bytes().unwrap();
    map.set_resolved_retained_metadata(capsule::MAX_RESOLVED_METADATA - owned)
        .unwrap();
    assert!(
        map.set_resolved_retained_metadata(capsule::MAX_RESOLVED_METADATA - owned + 1)
            .is_err()
    );
    assert_eq!(map.resolved_metadata_bytes(), Some(owned));
}
