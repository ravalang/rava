use super::*;
use rava_source::identity::ModuleIdentity;
use std::{
    fs,
    io::{Seek, SeekFrom},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    project: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-capsule-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let project = root.join("raíz");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("Main.rava"), "original source").unwrap();
        fs::write(project.join("Rava.toml"), "original manifest").unwrap();
        Self { root, project }
    }
    fn binding(&self) -> Binding {
        let text = "domain Checks\n# 🦀\n".to_owned();
        let source_digest = digest(text.as_bytes());
        Binding {
            test: TestIdentity::Symbol(SymbolRef {
                snapshot: "a".repeat(64),
                key: SymbolKey {
                    module: ModuleIdentity::Project {
                        domain: "Checks".into(),
                    },
                    kind: SymbolKind::Function,
                    name: vec!["valid".into()],
                },
            }),
            assertion: Assertion::Bool,
            export_digest: "b".repeat(64),
            snapshot: "a".repeat(64),
            toolchain: ToolchainIdentity {
                compiler_digest: "c".repeat(64),
                catalog_digest: "d".repeat(64),
                bundle_digest: "e".repeat(64),
                bridge_digest: "f".repeat(64),
            },
            engine: Engine::Reference,
            target: "aarch64-apple-darwin".into(),
            compiler_input: Payload::new("{\"version\":1,\"captured\":\"retained source\"}".into()),
            example_input: None,
            root: RootIdentity::capture(&self.project).unwrap(),
            manifest: Payload::new("[grants]\n".into()),
            mappings: vec![],
            parameters: vec![],
            declaration: Some(Declaration {
                source: "1".repeat(64),
                digest: source_digest.clone(),
                start: 0,
                end: text.len() as u64,
            }),
            sources: vec![SourceInput {
                key: "1".repeat(64),
                digest: source_digest,
                name: "Main.rava".into(),
                text,
            }],
        }
    }
    fn file(&self, bytes: &[u8]) -> File {
        let path = self
            .root
            .join(format!("input-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        output.write_all(bytes).unwrap();
        drop(output);
        File::open(path).unwrap()
    }
    fn roundtrip(&self, bytes: &[u8]) -> Result<Capsule, Error> {
        Capsule::read(&mut self.file(bytes))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn capsule_roundtrip_uses_retained_graph_after_original_paths_change() {
    let fixture = Fixture::new();
    let capsule = Capsule::new(fixture.binding(), None).unwrap();
    let original = capsule.encode().unwrap();
    fs::remove_file(fixture.project.join("Main.rava")).unwrap();
    fs::write(fixture.project.join("Rava.toml"), "replacement").unwrap();
    let restored = fixture.roundtrip(&original).unwrap();
    assert_eq!(restored, capsule);
    assert_eq!(restored.encode().unwrap(), original);
    let pin = restored
        .validate_worker(
            &capsule.binding.toolchain,
            &capsule.binding.target,
            Engine::Reference,
            None,
            None,
        )
        .unwrap();
    restored.binding.root.recheck(&pin).unwrap();
    assert_eq!(restored.binding.sources[0].text, "domain Checks\n# 🦀\n");
    assert_eq!(restored.binding.manifest.text, "[grants]\n");
}

#[test]
fn every_captured_body_is_checked_before_binding_can_omit_it() {
    let fixture = Fixture::new();
    let original = Capsule::new(fixture.binding(), None).unwrap();
    for field in ["compiler", "manifest", "source"] {
        let mut changed = original.clone();
        match field {
            "compiler" => changed.binding.compiler_input.text.push(' '),
            "manifest" => changed.binding.manifest.text.push(' '),
            _ => changed.binding.sources[0].text.push(' '),
        }
        assert!(changed.binding.digest().is_err(), "{field}");
        match field {
            "compiler" => {
                changed.binding.compiler_input.sha256 =
                    digest(changed.binding.compiler_input.text.as_bytes())
            }
            "manifest" => {
                changed.binding.manifest.sha256 = digest(changed.binding.manifest.text.as_bytes())
            }
            _ => {
                changed.binding.sources[0].digest =
                    digest(changed.binding.sources[0].text.as_bytes());
                changed.binding.declaration.as_mut().unwrap().digest =
                    changed.binding.sources[0].digest.clone();
            }
        }
        assert!(
            changed.validate().is_err(),
            "{field} may not replace the pinned binding"
        );
        assert_ne!(changed.binding.digest().unwrap(), original.binding_digest);
    }
}

#[test]
fn native_binding_precedes_artifact_and_checks_actual_executable() {
    let fixture = Fixture::new();
    let mut binding = fixture.binding();
    binding.engine = Engine::Native;
    let first = fixture.file(b"native artifact one");
    let second = fixture.file(b"native artifact two");
    let first = Capsule::new(binding.clone(), Some(hash_file(&first).unwrap())).unwrap();
    let second = Capsule::new(binding.clone(), Some(hash_file(&second).unwrap())).unwrap();
    assert_eq!(first.binding_digest, second.binding_digest);
    assert_ne!(first.prepared_digest, second.prepared_digest);
    let binary = fixture.file(b"native artifact one");
    first
        .validate_worker(
            &binding.toolchain,
            &binding.target,
            Engine::Native,
            Some(&first.binding_digest),
            Some(&binary),
        )
        .unwrap();
    assert!(
        first
            .validate_worker(
                &binding.toolchain,
                &binding.target,
                Engine::Native,
                Some(&"0".repeat(64)),
                Some(&binary)
            )
            .is_err()
    );
    let other = fixture.file(b"native artifact two");
    assert!(
        first
            .validate_worker(
                &binding.toolchain,
                &binding.target,
                Engine::Native,
                Some(&first.binding_digest),
                Some(&other)
            )
            .is_err()
    );
    assert!(Capsule::new(binding, None).is_err());
    assert!(Capsule::new(fixture.binding(), first.artifact).is_err());
}

#[test]
fn worker_rejects_mismatched_toolchain_target_engine_and_missing_origin() {
    let fixture = Fixture::new();
    let capsule = Capsule::new(fixture.binding(), None).unwrap();
    for field in ["compiler", "catalog", "bundle", "bridge"] {
        let mut expected = capsule.binding.toolchain.clone();
        match field {
            "compiler" => expected.compiler_digest = "0".repeat(64),
            "catalog" => expected.catalog_digest = "0".repeat(64),
            "bundle" => expected.bundle_digest = "0".repeat(64),
            _ => expected.bridge_digest = "0".repeat(64),
        }
        assert!(
            capsule
                .validate_worker(
                    &expected,
                    &capsule.binding.target,
                    Engine::Reference,
                    None,
                    None
                )
                .is_err(),
            "{field}"
        );
    }
    assert!(
        capsule
            .validate_worker(
                &capsule.binding.toolchain,
                "x86_64-unknown-linux-gnu",
                Engine::Reference,
                None,
                None
            )
            .is_err()
    );
    assert!(
        capsule
            .validate_worker(
                &capsule.binding.toolchain,
                &capsule.binding.target,
                Engine::Native,
                None,
                None
            )
            .is_err()
    );
    let mut binding = capsule.binding.clone();
    binding.declaration = None;
    let preparation = Capsule::new(binding, None).unwrap();
    assert!(
        preparation
            .validate_worker(
                &preparation.binding.toolchain,
                &preparation.binding.target,
                Engine::Reference,
                None,
                None
            )
            .is_err()
    );
}

#[test]
fn declaration_and_all_source_identities_are_closed_and_utf8_aligned() {
    let fixture = Fixture::new();
    for mutation in 0..6 {
        let mut binding = fixture.binding();
        match mutation {
            0 => binding.sources.push(binding.sources[0].clone()),
            1 => binding.declaration.as_mut().unwrap().source = "2".repeat(64),
            2 => binding.declaration.as_mut().unwrap().digest = "2".repeat(64),
            3 => binding.declaration.as_mut().unwrap().end = u64::MAX,
            4 => binding.declaration.as_mut().unwrap().start = 100,
            _ => {
                binding.declaration.as_mut().unwrap().end =
                    (binding.sources[0].text.find('🦀').unwrap() + 1) as u64
            }
        }
        assert!(binding.validate().is_err(), "mutation {mutation}");
    }
    let mut binding = fixture.binding();
    binding.sources.push(SourceInput {
        key: "2".repeat(64),
        digest: digest(b"second"),
        name: "Second.rava".into(),
        text: "second".into(),
    });
    binding.validate().unwrap();
    binding.sources[1].text.push('!');
    assert!(binding.validate().is_err());
}

#[test]
fn root_pin_preserves_raw_path_and_refuses_replacement_or_symlink() {
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    let fixture = Fixture::new();
    let identity = RootIdentity::capture(&fixture.project).unwrap();
    assert_eq!(
        identity.path,
        fixture
            .project
            .canonicalize()
            .unwrap()
            .as_os_str()
            .as_bytes()
    );
    let pin = identity.pin().unwrap();
    identity.recheck(&pin).unwrap();
    let moved = fixture.root.join("moved");
    fs::rename(&fixture.project, &moved).unwrap();
    fs::create_dir(&fixture.project).unwrap();
    assert!(identity.pin().is_err());
    assert!(identity.recheck(&pin).is_err());
    fs::remove_dir(&fixture.project).unwrap();
    symlink(&moved, &fixture.project).unwrap();
    assert!(identity.pin().is_err());
    assert!(identity.recheck(&pin).is_err());
}

#[test]
fn capsule_read_rejects_unknown_duplicate_missing_and_version_fields() {
    let fixture = Fixture::new();
    let capsule = Capsule::new(fixture.binding(), None).unwrap();
    let original = serde_json::to_value(&capsule).unwrap();
    for pointer in [
        "",
        "/binding",
        "/binding/toolchain",
        "/binding/root",
        "/binding/sources/0",
        "/binding/test",
    ] {
        let mut changed = original.clone();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), true.into());
        assert!(
            fixture
                .roundtrip(&serde_json::to_vec(&changed).unwrap())
                .is_err(),
            "unknown {pointer}"
        );
    }
    for (parent, key) in [
        ("", "artifact"),
        ("/binding", "example_input"),
        ("/binding", "declaration"),
    ] {
        let mut changed = original.clone();
        changed
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        assert!(
            fixture
                .roundtrip(&serde_json::to_vec(&changed).unwrap())
                .is_err(),
            "missing {key}"
        );
    }
    let encoded = String::from_utf8(capsule.encode().unwrap()).unwrap();
    let duplicate = encoded.replacen('{', "{\"version\":1,", 1);
    assert!(fixture.roundtrip(duplicate.as_bytes()).is_err());
    let mut changed = original;
    changed["version"] = 2.into();
    assert!(
        fixture
            .roundtrip(&serde_json::to_vec(&changed).unwrap())
            .is_err()
    );
    let mut binding = fixture.binding();
    binding.compiler_input = Payload::new("{\"a\":1,\"a\":2}".into());
    assert!(binding.validate().is_err());
}

#[test]
fn example_body_and_input_limits_are_admitted_before_execution() {
    let fixture = Fixture::new();
    let mut binding = fixture.binding();
    let TestIdentity::Symbol(owner) = binding.test.clone() else {
        unreachable!()
    };
    binding.test = TestIdentity::Example(ExampleRef {
        owner,
        example: "minimal".into(),
    });
    binding.example_input = Some(Payload::new("x".repeat(MAX_EXAMPLE_BYTES)));
    let admitted = Capsule::new(binding.clone(), None).unwrap();
    fixture.roundtrip(&admitted.encode().unwrap()).unwrap();
    binding.example_input = Some(Payload::new("x".repeat(MAX_EXAMPLE_BYTES + 1)));
    assert!(matches!(
        binding.validate(),
        Err(Error::Limit("example bytes"))
    ));
    binding.example_input = None;
    assert!(binding.validate().is_err());
    // A sparse oversized descriptor proves read admission precedes reservation
    // or traversal, without allocating or writing a maximum-sized capsule.
    let path = fixture.root.join("oversized");
    let output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    output.set_len(MAX_CAPSULE_BYTES as u64 + 1).unwrap();
    drop(output);
    assert!(matches!(
        Capsule::read(&mut File::open(path).unwrap()),
        Err(Error::Limit("encoded capsule"))
    ));
}

#[test]
fn hashing_is_descriptor_owned_and_preserves_caller_offset() {
    let fixture = Fixture::new();
    let mut file = fixture.file(b"retained artifact bytes");
    file.seek(SeekFrom::Start(5)).unwrap();
    let identity = hash_file(&file).unwrap();
    assert_eq!(identity.sha256, digest(b"retained artifact bytes"));
    assert_eq!(identity.byte_length, 23);
    assert_eq!(file.stream_position().unwrap(), 5);
    assert!(hash_file(&File::open(&fixture.project).unwrap()).is_err());
}

#[test]
fn metadata_admission_counts_empty_rows_and_exact_escaped_bytes_before_cloning() {
    let fixture = Fixture::new();
    let mut binding = fixture.binding();
    let base = admit_metadata(&BindingMetadata::new(&binding), MAX_METADATA_BYTES).unwrap();
    binding.mappings = vec![String::new(); 1000];
    let rows = admit_metadata(&BindingMetadata::new(&binding), MAX_METADATA_BYTES).unwrap();
    assert_eq!(rows, base + 2999);
    assert!(matches!(
        admit_metadata(&BindingMetadata::new(&binding), rows - 1),
        Err(Error::Limit("binding metadata"))
    ));
    assert_eq!(
        admit_metadata(&BindingMetadata::new(&binding), rows).unwrap(),
        rows
    );
    binding.mappings = vec!["\u{1}\n\t\"\\é🦀".repeat(1000)];
    let view = BindingMetadata::new(&binding);
    let measured = admit_metadata(&view, MAX_METADATA_BYTES).unwrap();
    let exact = canonical(&serde_json::to_value(&view).unwrap()).unwrap();
    assert_eq!(measured, exact.len());
    assert!(admit_metadata(&view, measured - 1).is_err());
    assert_eq!(admit_metadata(&view, measured).unwrap(), measured);
    // Content is below the 16 MiB source limit, but its canonical escaping alone
    // exceeds metadata admission. digest must stop before constructing Value.
    binding.mappings = vec!["\u{1}".repeat(MAX_METADATA_BYTES / 6 + 1)];
    binding.validate().unwrap();
    assert!(matches!(
        binding.digest(),
        Err(Error::Limit("binding metadata"))
    ));
}

#[test]
fn versioned_reader_preserves_legacy_binding_and_encoded_bytes() {
    let fixture = Fixture::new();
    let capsule = Capsule::new(fixture.binding(), None).unwrap();
    let expected = capsule.encode().unwrap();
    let read = WorkerCapsule::read(&mut fixture.file(&expected), 0).unwrap();
    assert_eq!(read.version(), 1);
    assert_eq!(read.identity_profile(), "project-v1");
    assert_eq!(read.binding_digest(), capsule.binding_digest);
    assert_eq!(read.prepared_digest(), capsule.prepared_digest);
    assert_eq!(
        read.binding().manifest,
        Some(capsule.binding.manifest.text.as_str())
    );
    assert_eq!(read.binding().declaration.unwrap().original, None);
    assert_eq!(read.encode(0).unwrap(), expected);
    assert!(
        read.binding()
            .sources
            .all(|source| source.original.is_none())
    );
}
