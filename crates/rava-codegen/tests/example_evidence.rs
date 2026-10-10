#![cfg(unix)]
use rava_compiler::package::{Package, captured::Capture2, local};
use rava_core::example_evidence::NativeExampleEvidence;
use rava_host::{test_capsule as capsule, test_process as process};
use rava_source::{
    SourceLimit, SourceSnapshot, SourceStore,
    package_identity::{CheckedInstanceGraph, Digest},
};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use std::{fs, os::unix::ffi::OsStrExt, sync::Arc};
#[path = "../../rava-source/test_support/configuration.rs"]
mod configuration_fixture;

const MANIFEST: &str = "[project]\nname='native examples'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[modules]\nApp='app.rava'\n[grants]\n";
const ORIGINAL: &str = concat!(
    "domain App\n## @rava 1\r\n## @example result test\r\n## ```rava\r\n",
    "## # Café 😀\r\n## domain Documentation\r\n## type Token has\r\n",
    "##   amount of Int\r\n## def main() ret Bool =\r\n",
    "##   let product be 12 times 12\r\n##   let token be Token {amount: product}\r\n",
    "##   return token.amount == 144\r\n## ```\r\n",
    "public def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return 0\n",
);
const EXAMPLE: &str = "# Café 😀\r\ndomain Documentation\r\ntype Token has\r\n  amount of Int\r\ndef main() ret Bool =\r\n  let product be 12 times 12\r\n  let token be Token {amount: product}\r\n  return token.amount == 144\r\n";
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn fixture() -> (
    rava_codegen::TemporaryDirectory,
    Package,
    Arc<SourceSnapshot>,
) {
    let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let root = fs::canonicalize(directory.path()).unwrap();
    fs::write(root.join("rava.toml"), MANIFEST).unwrap();
    fs::write(root.join("app.rava"), ORIGINAL).unwrap();
    fs::write(root.join("example.rava"), EXAMPLE).unwrap();
    let discovered = local::capture(&root.join("rava.toml")).unwrap();
    let context = local::LocalIdentityContext::new(
        rava_stdlib::LANGUAGE_PROFILE,
        Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
    )
    .unwrap();
    let identities = local::identify_local(&discovered, &context).unwrap();
    let instance = identities.nodes()[0].instance_digest();
    let graph = CheckedInstanceGraph::admit(
        instance.clone(),
        identities.instances().to_vec(),
        identities.modules().to_vec(),
    )
    .unwrap();
    let node = &discovered.nodes()[0];
    let mut originals = [node.manifest_source(), node.files()[0].source()];
    originals.sort_unstable_by_key(|source| (source.file().number(), source.revision().number()));
    let index = |source: &SourceSnapshot| {
        originals
            .iter()
            .position(|other| {
                other.file() == source.file() && other.revision() == source.revision()
            })
            .unwrap()
    };
    let sources = originals.iter().enumerate().map(|(id, source)| json!({
        "id":id,"original":{"file":source.file().number(),"revision":source.revision().number()},
        "name":source.name(),"text":source.text(),"digest":hash(source.text().as_bytes())
    })).collect::<Vec<_>>();
    let configuration = Arc::new(configuration_fixture::configuration(hash));
    // Construct transport through public capture/identity APIs; restoration
    // independently checks every original and canonical graph preimage.
    let capture: Capture2 = serde_json::from_value(json!({
        "schema":"rava.compiler-input","version":2,"identity_profile":"resolved-v2",
        "root":root.as_os_str().as_bytes(),
        "configuration":{"canonical":std::str::from_utf8(configuration.canonical_bytes()).unwrap(),
            "digest":configuration.digest().as_str(),"catalog_digest":configuration.catalog().digest().as_str()},
        "sources":sources,
        "project":{"root":0,"nodes":[{"id":0,"manifest":index(node.manifest_source()),
            "files":[{"path":"app.rava","source":index(node.files()[0].source())}],
            "input_digest":node.input_digest().as_str(),"instance":instance.as_str()}],"edges":[],
            "graph":String::from_utf8(graph.wire_bytes(32*1024*1024).unwrap()).unwrap()},
        "standalone":null,"standard":[],"bundle_digest":rava_stdlib::BUNDLE_DIGEST,
        "compiler_digest":rava_stdlib::COMPILER_DIGEST
    })).unwrap();
    let source = SourceStore::default()
        .add(
            root.join("example.rava").to_str().unwrap(),
            EXAMPLE.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    for file in ["rava.toml", "app.rava", "example.rava"] {
        fs::remove_file(root.join(file)).unwrap();
    }
    let restored = capture.restore(configuration).unwrap();
    let (package, _) = restored.into_parts();
    (directory, package, source)
}
fn standalone_fixture() -> (
    rava_codegen::TemporaryDirectory,
    Package,
    Arc<SourceSnapshot>,
) {
    let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let root = fs::canonicalize(directory.path()).unwrap();
    fs::write(root.join("app.rava"), ORIGINAL).unwrap();
    fs::write(root.join("example.rava"), EXAMPLE).unwrap();
    let mut store = SourceStore::default();
    let original = store
        .add(
            root.join("app.rava").to_str().unwrap(),
            ORIGINAL.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let source = store
        .add(
            root.join("example.rava").to_str().unwrap(),
            EXAMPLE.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let selected = Arc::new(configuration_fixture::configuration(hash));
    let capture: Capture2 = serde_json::from_value(json!({
        "schema":"rava.compiler-input","version":2,"identity_profile":"resolved-v2",
        "root":root.as_os_str().as_bytes(),
        "configuration":{"canonical":std::str::from_utf8(selected.canonical_bytes()).unwrap(),
            "digest":selected.digest().as_str(),"catalog_digest":selected.catalog().digest().as_str()},
        "sources":[{"id":0,"original":{"file":original.file().number(),"revision":original.revision().number()},
            "name":original.name(),"text":original.text(),"digest":hash(original.text().as_bytes())}],
        "project":null,"standalone":{"source":0,"domain":"App"},"standard":[],
        "bundle_digest":rava_stdlib::BUNDLE_DIGEST,"compiler_digest":rava_stdlib::COMPILER_DIGEST
    })).unwrap();
    fs::remove_file(root.join("app.rava")).unwrap();
    fs::remove_file(root.join("example.rava")).unwrap();
    let restored = capture.restore(selected).unwrap();
    assert!(restored.package().resolved_sources().is_none());
    let (package, _) = restored.into_parts();
    (directory, package, source)
}
fn constant(ir: &str, name: &str) -> Vec<u8> {
    let line = ir.lines().find(|line| line.starts_with(name)).unwrap();
    let encoded = line.split_once("c\"").unwrap().1.split('"').next().unwrap();
    let mut bytes = Vec::new();
    let mut at = 0;
    while at < encoded.len() {
        if encoded.as_bytes()[at] == b'\\' {
            bytes.push(u8::from_str_radix(&encoded[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            bytes.push(encoded.as_bytes()[at]);
            at += 1;
        }
    }
    bytes
}
#[test]
fn checked_example_embeds_exact_authority_and_combined_preparation_after_source_removal() {
    let (_directory, package, source) = fixture();
    assert!(!std::path::Path::new(source.name()).exists());
    let example = package.prepare_example(source.clone()).unwrap();
    let checked = example.check().unwrap();
    let base = package.checked_analysis_binding(3).unwrap();
    let evidence = example.evidence_context(&base, &checked).unwrap();
    let program = example.compile_with_evidence(&base, &checked).unwrap();
    let binding = "a".repeat(64);
    let ir = rava_codegen::emit_test(&program, &binding).unwrap();
    let bytes = constant(&ir, "@rava_test_example_evidence =");
    assert_eq!(
        bytes,
        program
            .example_evidence_bytes(&binding, 32 * 1024 * 1024)
            .unwrap()
            .unwrap()
    );
    let table = NativeExampleEvidence::decode(&bytes, 32 * 1024 * 1024).unwrap();
    assert_eq!(table.base_snapshot(), base.snapshot());
    assert_eq!(table.analysis_snapshot(), evidence.analysis_snapshot());
    assert_eq!(table.binding_digest(), binding);
    assert_eq!(table.source_digest(), hash(EXAMPLE.as_bytes()));
    assert_eq!(table.source_name(), source.name());
    assert_eq!(table.entry(), example.entry());
    assert_eq!(constant(&ir, "@rava_test_binding ="), binding.as_bytes());
    assert_eq!(
        ir.matches("call i32 @rava_test_prepare_example_v1(")
            .count(),
        1
    );
    assert!(!ir.contains("call i32 @rava_test_prepare(ptr"));
    let diagnostic =
        rava_diagnostics::native::Table::decode(&constant(&ir, "@rava_diagnostic_table ="))
            .unwrap();
    let site = diagnostic
        .sites
        .iter()
        .find(|site| site.operation == "times")
        .unwrap();
    assert_eq!(&EXAMPLE[site.bytes.clone()], "12 times 12");
    assert_eq!(site.start.line, 6);
    assert_eq!(diagnostic.sources[site.source].file_id, table.source_file());
    assert_eq!(
        diagnostic.sources[site.source].revision,
        table.source_revision()
    );
    assert_eq!(diagnostic.sources[site.source].hash, table.source_digest());
    let mut limits = rava_reference::Config::default();
    limits.runtime.bits = 4;
    let fault = rava_reference::execute(&program, limits)
        .unwrap_err()
        .diagnostic(&program);
    assert_eq!(
        fault.explanation.as_ref().unwrap().reason.id(),
        "runtime.limit"
    );
    assert_eq!(source.slice(fault.labels[0].span).unwrap(), "12 times 12");
    assert_eq!(site.bytes, fault.labels[0].span.range());
    let ordinary = rava_codegen::emit_test(&example.compile().unwrap(), &binding).unwrap();
    assert!(ordinary.contains("call i32 @rava_test_prepare(ptr @rava_test_binding, i64 64)"));
    assert!(!ordinary.contains("@rava_test_example_evidence"));
    assert!(!ordinary.contains("@rava_test_prepare_example_v1"));
}

#[test]
fn removed_example_original_keeps_native_and_reference_failure_ranges() {
    let (directory, package, source) = fixture();
    let example = package.prepare_example(source.clone()).unwrap();
    let checked = example.check().unwrap();
    let base = package.checked_analysis_binding(3).unwrap();
    let program = example.compile_with_evidence(&base, &checked).unwrap();
    let executable = directory.path().join("retained-example");
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    rava_codegen::build(
        &program,
        &executable,
        &rava_codegen::Toolchain {
            clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
            runtime: profile.join("librava_runtime.a"),
        },
    )
    .unwrap();
    assert!(!std::path::Path::new(source.name()).exists());
    let native = std::process::Command::new(&executable)
        .env("RAVA_MAX_BITS", "4")
        .env("RAVA_DIAGNOSTICS_FORMAT", "json")
        .output()
        .unwrap();
    assert_eq!(native.status.code(), Some(70));
    assert!(native.stdout.is_empty());
    let response: serde_json::Value = serde_json::from_slice(&native.stderr).unwrap();
    let diagnostic = &response["diagnostics"][0];
    assert_eq!(diagnostic["explanation"]["reason"], "runtime.limit");
    assert_eq!(diagnostic["native_site"]["operation"], "times");
    assert_eq!(diagnostic["labels"][0]["line"], 6);
    let mut limits = rava_reference::Config::default();
    limits.runtime.bits = 4;
    let reference = rava_reference::execute(&program, limits)
        .unwrap_err()
        .diagnostic(&program);
    assert_eq!(
        reference.message.as_ref(),
        diagnostic["message"].as_str().unwrap()
    );
    assert_eq!(
        source.slice(reference.labels[0].span).unwrap(),
        "12 times 12"
    );
    assert_eq!(
        reference.labels[0].span.range().start,
        diagnostic["labels"][0]["start"].as_u64().unwrap() as usize
    );
    assert_eq!(
        reference.labels[0].span.range().end,
        diagnostic["labels"][0]["end"].as_u64().unwrap() as usize
    );
}

fn capsule_binding(
    package: &Package,
    source: &SourceSnapshot,
    snapshot: &str,
) -> capsule::Binding2 {
    use rava_source::identity::{SymbolKey, SymbolKind};
    let configuration = package.configuration().unwrap();
    let captured = package.capture_resolved().unwrap();
    let captured_bytes = captured.encode(configuration).unwrap();
    let captured: serde_json::Value = serde_json::from_slice(&captured_bytes).unwrap();
    let owner = SymbolKey {
        module: package.project_modules().next().unwrap().owner().clone(),
        kind: SymbolKind::Function,
        name: vec!["answer".into()],
    };
    let canonical = |value: serde_json::Value| {
        rava_source::canonical::encode(&value, 32 * 1024 * 1024).unwrap()
    };
    let example_key = hash(&canonical(json!({
        "snapshot":snapshot,"owner":owner,"example":"result"
    })));
    let mut root_manifest = None;
    let mut rows = Vec::new();
    for row in captured["sources"].as_array().unwrap() {
        let text = row["text"].as_str().unwrap();
        let original = capsule::OriginalSource2 {
            file: row["original"]["file"].as_u64().unwrap(),
            revision: row["original"]["revision"].as_u64().unwrap(),
        };
        let digest = row["digest"].as_str().unwrap().to_owned();
        let (kind, key) = if text == MANIFEST {
            root_manifest = Some(original);
            (
                capsule::SourceKind2::Manifest,
                capsule::resolved_manifest_key(&digest).unwrap(),
            )
        } else {
            assert_eq!(text, ORIGINAL);
            (
                capsule::SourceKind2::Module,
                hash(&canonical(json!({
                    "module":owner.module,"path":"app.rava"
                }))),
            )
        };
        rows.push(capsule::SourceInput2 {
            kind,
            key,
            digest,
            original,
            name: row["name"].as_str().unwrap().into(),
            text: text.into(),
        });
    }
    let generated = capsule::OriginalSource2 {
        file: source.file().number(),
        revision: source.revision().number(),
    };
    rows.push(capsule::SourceInput2 {
        kind: capsule::SourceKind2::Example,
        key: example_key.clone(),
        digest: hash(source.text().as_bytes()),
        original: generated,
        name: source.name().into(),
        text: source.text().into(),
    });
    rows.sort_unstable_by_key(|row| row.original);
    let authored = rows
        .iter()
        .find(|row| row.kind == capsule::SourceKind2::Module)
        .unwrap();
    let declaration = capsule::Declaration2 {
        source: authored.key.clone(),
        digest: authored.digest.clone(),
        original: authored.original,
        start: ORIGINAL.find("## @example").unwrap() as u64,
        end: ORIGINAL.find("public def answer").unwrap() as u64,
    };
    capsule::Binding2 {
        identity_profile: "resolved-v2".into(),
        test: capsule::TestIdentity::Example(capsule::ExampleRef {
            owner: capsule::SymbolRef {
                snapshot: snapshot.into(),
                key: owner,
            },
            example: "result".into(),
        }),
        assertion: capsule::Assertion::Bool,
        // This boundary fixture uses its exact captured input as the retained
        // export identity; the CLI's checked Export join is exercised separately.
        export_digest: hash(&captured_bytes),
        snapshot: snapshot.into(),
        toolchain: capsule::ToolchainIdentity {
            compiler_digest: rava_stdlib::COMPILER_DIGEST.into(),
            catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            bridge_digest: rava_stdlib::BRIDGE_DIGEST.into(),
        },
        engine: capsule::Engine::Native,
        target: rava_stdlib::TARGET.into(),
        configuration: capsule::Configuration2 {
            canonical: std::str::from_utf8(configuration.canonical_bytes())
                .unwrap()
                .into(),
            digest: configuration.digest().as_str().into(),
            catalog_digest: configuration.catalog().digest().as_str().into(),
        },
        compiler_input: capsule::Payload::new(String::from_utf8(captured_bytes).unwrap()),
        example_input: Some(capsule::Payload::new(source.text().into())),
        root: capsule::RootIdentity::capture(std::path::Path::new(source.name()).parent().unwrap())
            .unwrap(),
        root_manifest,
        mappings: vec![],
        parameters: vec![],
        declaration: Some(declaration),
        sources: capsule::SourceInputs2::from_rows(rows),
    }
}

fn run_capsule(
    executable: &std::path::Path,
    capsule: &capsule::Capsule2,
    bits: Option<&str>,
) -> process::ProcessReport {
    let path = executable.with_extension("capsule");
    fs::write(&path, capsule.encode(0).unwrap()).unwrap();
    let mut command = std::process::Command::new(executable);
    if let Some(bits) = bits {
        command.env("RAVA_MAX_BITS", bits);
    }
    let expected_test = serde_json::to_value(&capsule.binding.test).unwrap();
    process::run(
        command,
        &fs::File::open(path).unwrap(),
        &process::ControlIdentity {
            prepared_digest: capsule.prepared_digest.clone(),
            export_digest: capsule.binding.export_digest.clone(),
        },
        std::time::Duration::from_secs(30),
        &std::sync::atomic::AtomicBool::new(false),
        |kind, bytes| {
            let value: serde_json::Value =
                serde_json::from_slice(bytes).map_err(|_| "result JSON")?;
            if kind != process::FrameKind::Result
                || value["schema"] != "rava.test-result"
                || value["version"] != 2
                || value["identity_profile"] != "resolved-v2"
                || value["snapshot"] != capsule.binding.snapshot
                || value["export_digest"] != capsule.binding.export_digest
                || value["test"] != expected_test
                || !value["diagnostics"].is_array()
            {
                return Err("result identity");
            }
            Ok(())
        },
    )
    .unwrap()
}

#[test]
fn native_example_preparation_joins_capsule_body_base_binding_and_artifact_before_start() {
    native_example_preparation(false);
}
#[test]
fn standalone_native_example_joins_capsule_and_retains_null_graph_after_source_removal() {
    native_example_preparation(true);
}
fn native_example_preparation(standalone: bool) {
    let (directory, package, source) = if standalone {
        standalone_fixture()
    } else {
        fixture()
    };
    assert!(!std::path::Path::new(source.name()).exists());
    assert!(!directory.path().join("app.rava").exists());
    assert_eq!(package.resolved_sources().is_none(), standalone);
    let example = package.prepare_example(source.clone()).unwrap();
    let checked = example.check().unwrap();
    let base = package.checked_analysis_binding(3).unwrap();
    let program = example.compile_with_evidence(&base, &checked).unwrap();
    let evidence_bytes = program
        .example_evidence_bytes(&"a".repeat(64), 32 * 1024 * 1024)
        .unwrap()
        .unwrap();
    let binding = capsule_binding(&package, &source, base.snapshot());
    let capsule::TestIdentity::Example(selected) = &binding.test else {
        unreachable!()
    };
    NativeExampleEvidence::decode_for_example(
        &evidence_bytes,
        32 * 1024 * 1024,
        &selected.owner.key,
    )
    .unwrap();
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let toolchain = rava_codegen::Toolchain {
        clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
        runtime: profile.join("librava_runtime.a"),
    };
    for case in ["valid", "body", "base", "binding", "artifact", "anchor"] {
        let mut binding = capsule_binding(&package, &source, base.snapshot());
        if case == "body" {
            let changed = EXAMPLE.replace("== 144", "== 145");
            binding.example_input = Some(capsule::Payload::new(changed.clone()));
            let mut rows = binding.sources.into_rows();
            let row = rows
                .iter_mut()
                .find(|row| row.kind == capsule::SourceKind2::Example)
                .unwrap();
            row.digest = hash(changed.as_bytes());
            row.text = changed;
            binding.sources = capsule::SourceInputs2::from_rows(rows);
        }
        if case == "base" {
            binding.snapshot = "0".repeat(64);
            let capsule::TestIdentity::Example(value) = &mut binding.test else {
                unreachable!()
            };
            value.owner.snapshot = binding.snapshot.clone();
        }
        let digest = binding.digest(0).unwrap();
        let embedded = if case == "binding" {
            "0".repeat(64)
        } else {
            digest
        };
        let executable = directory.path().join(case);
        rava_codegen::build_test(
            &program,
            &executable,
            &toolchain,
            &embedded,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let mut artifact = capsule::hash_file(&fs::File::open(&executable).unwrap()).unwrap();
        if case == "artifact" {
            artifact.sha256 = "0".repeat(64);
        }
        if case == "anchor" {
            // The changed range still belongs to the captured Module, but the
            // compiled binding selects the documentation origin above.
            let declaration = binding.declaration.as_mut().unwrap();
            declaration.start = ORIGINAL.rfind("def main").unwrap() as u64;
            declaration.end = ORIGINAL.len() as u64;
        }
        let capsule = capsule::Capsule2::new(binding, Some(artifact), 0).unwrap();
        let report = run_capsule(&executable, &capsule, None);
        assert!(
            report.settlement.leader_reaped && report.settlement.group_absent,
            "{case}: {report:?}"
        );
        assert!(
            report.stdout.prefix.is_empty() && report.stderr.prefix.is_empty(),
            "{case}: {report:?}"
        );
        if case == "valid" {
            assert!(report.fault.is_none(), "{report:?}");
            assert!(report.duration.is_some());
            let frame: serde_json::Value =
                serde_json::from_slice(report.result.as_ref().unwrap()).unwrap();
            assert_eq!(frame["assertion"], "passed");
            assert_eq!(frame["diagnostics"], json!([]));
            let fault = run_capsule(&executable, &capsule, Some("4"));
            assert!(fault.fault.is_none(), "{fault:?}");
            let frame: serde_json::Value =
                serde_json::from_slice(fault.result.as_ref().unwrap()).unwrap();
            assert_eq!(frame["assertion"], "not_observed");
            assert_eq!(
                frame["diagnostics"][0]["explanation"]["reason"],
                "runtime.limit"
            );
        } else {
            // Rejecting an untrusted capsule closes the channels before the
            // worker returns 70. The supervisor may observe that EOF first
            // and complete its owned SIGTERM settlement.
            assert!(
                matches!(
                    report.fault,
                    Some(process::Fault::Protocol(
                        "state closed without a complete result"
                    )) | Some(process::Fault::Exit(Some(70)))
                ),
                "{case}: {report:?}"
            );
            assert!(
                report.exit_code == Some(70)
                    || (report.signal == Some(15) && report.settlement.term_requested),
                "{case}: {report:?}"
            );
            assert!(
                report.duration.is_none() && report.result.is_none(),
                "{case}: {report:?}"
            );
        }
    }
}
