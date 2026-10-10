#![cfg(target_os = "macos")]
//! The value witness adapter: descriptors, generated bindings,
//! composition and both engines.

mod native_support;

use native_support::*;
use rava_source::native::{Admission, AdmissionState, Policy};
use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

/// Copy the witness package into the fixture root.
fn witness(fixture: &Fixture) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/native/value-witness");
    for relative in [
        "rava.toml",
        "witness.rava",
        "checks.rava",
        "native/adapter.json",
        "native/notices.json",
        "native/Cargo.toml",
        "native/Cargo.lock",
        "native/src/lib.rs",
    ] {
        write(
            &fixture.root.join(relative),
            &fs::read(source.join(relative)).unwrap(),
        );
    }
}

#[test]
fn the_witness_derives_one_descriptor_with_section_4_bindings() {
    if !available() {
        return;
    }
    let fixture = Fixture::new(None);
    witness(&fixture);
    let output = fixture.root.join("plan-output");
    let result = fixture.native("plan", &["--output", output.to_str().unwrap()]);
    let planned: Value = json_of(&result);
    assert_eq!(
        planned["success"],
        true,
        "{planned}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let adapters = planned["adapters"].as_array().unwrap();
    assert_eq!(adapters.len(), 1);
    let operations: Vec<&str> = adapters[0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|operation| operation["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        operations,
        [
            "apply-adjustment",
            "area",
            "describe",
            "fault-exhaust",
            "fault-panic",
            "prepare-reading",
            "reversed",
            "scaled",
            "total"
        ]
    );
    let bindings = fs::read_to_string(output.join("bindings/witness/src/lib.rs")).unwrap();
    if let Ok(copy) = std::env::var("RAVA_WITNESS_BINDINGS_COPY") {
        fs::write(copy, &bindings).unwrap();
    }
    for name in [
        "pub trait AdapterOperations",
        "pub mod op_000000",
        "pub mod op_000008",
        "pub type Argument1<'call> = crate::sdk::Callback<'call,",
        "pub mod types",
        "pub struct Type",
        "pub enum Type",
        "pub const LIMITS: [sdk::Limits; 9]",
        "pub fn dispatch<I: AdapterOperations>",
    ] {
        assert!(bindings.contains(name), "{name} missing from:\n{bindings}");
    }
}

/// One qualification campaign: the composition builds both engines' products
/// with the qualification guard, the witness tests pass on both engines, and
/// the runner serves only its own set.
#[test]
fn the_witness_qualifies_one_composition_for_both_engines() {
    if !available() {
        return;
    }
    // A composition runs this Mac's tools under a real publication's catalog;
    // qualify_macos.py's adapters step provides one after its review step.
    if host_publication().is_none() {
        eprintln!("skipped: needs RAVA_TEST_HOST_PUBLICATION");
        return;
    }
    let fixture = Fixture::new(Some(&adapter_sdk()));
    witness(&fixture);
    let output_root = fixture.output_root("qualification");
    let root = output_root.to_str().unwrap();
    let qualified = fixture.native("qualify", &["--output-root", root]);
    let qualified_json = json_of(&qualified);
    assert_eq!(
        qualified_json["success"],
        true,
        "{qualified_json}\n{}",
        String::from_utf8_lossy(&qualified.stderr)
    );
    // The campaign is recorded in the trust root and names the adapter set.
    let set = qualified_json["composition"]["adapter_set"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fs::read_dir(fixture.trust.join("qualifications"))
            .unwrap()
            .count(),
        1
    );
    // Every witness test ran on both engines and printed `true`.
    let tests = qualified_json["conformance"].as_array().unwrap();
    assert_eq!(tests.len(), 11, "{qualified_json}");
    assert!(
        tests
            .iter()
            .all(|test| test["reference"] == "true\n" && test["native"] == "true\n")
    );
    let composition = &qualified_json["composition"];
    eprintln!("composition staged {} bytes", composition["staging_bytes"]);
    assert_eq!(composition["adapter_set"], set.as_str());
    let archive = fs::read(composition["archive"].as_str().unwrap()).unwrap();
    assert!(archive.starts_with(b"!<arch>\n"));
    let guard = format!("rava_adapter_qualification_{set}");
    assert!(
        archive
            .windows(guard.len())
            .any(|window| window == guard.as_bytes()),
        "the archive carries the qualification guard"
    );
    let ordinary = format!("rava_adapter_set_{set}");
    assert!(
        !archive
            .windows(ordinary.len())
            .any(|window| window == ordinary.as_bytes()),
        "a qualification archive has no ordinary guard"
    );
    // The runner serves its own digest in qualification mode and refuses others.
    let runner = composition["runner"].as_str().unwrap();
    let handshake = |digest: &str, qualification: bool| {
        use rava_adapter_sdk::wire::{Message, read_message, write_message};
        let mut child = std::process::Command::new(runner)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        write_message(
            &mut input,
            &Message::Hello {
                digest: digest.into(),
                qualification,
            },
        )
        .unwrap();
        let reply = read_message(&mut output).unwrap();
        drop(input);
        let status = child.wait().unwrap();
        (reply, status.code())
    };
    let (reply, _) = handshake(&set, true);
    match reply {
        Some(rava_adapter_sdk::wire::Message::Ready { digest, limits }) => {
            assert_eq!(digest, set);
            assert_eq!(limits.len(), 1);
            assert_eq!(limits[0].len(), 9);
        }
        other => panic!("expected Ready, got {other:?}"),
    }
    let (reply, status) = handshake(&set, false);
    assert!(matches!(
        reply,
        Some(rava_adapter_sdk::wire::Message::Refused { .. })
    ));
    assert_eq!(status, Some(rava_adapter_sdk::serve::REFUSED_STATUS));
    let (reply, _) = handshake(&"0".repeat(64), true);
    assert!(matches!(
        reply,
        Some(rava_adapter_sdk::wire::Message::Refused { .. })
    ));
    admitted_use(&fixture, root, &qualified_json);
}

/// The source sites a failure names: each excerpt footer's file and lines.
fn sites(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| line.contains(".rava · "))
        .map(|line| line.rsplit('/').next().unwrap_or(line).to_string())
        .collect()
}

fn text_of(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Admission and ordinary use: `admit` cites the evidence, the policy
/// selects the record, the admitted composition is built once, and `lock`,
/// `check`, `run`, `reference` and `build` use it; a suspended record refuses
/// new use.
fn admitted_use(fixture: &Fixture, qualification_root: &str, qualified: &Value) {
    let evidence = qualified["evidence"].as_str().unwrap();
    // Before admission no ordinary command can use the adapter.
    let unlocked = fixture.ordinary("lock", &["--json"]);
    assert!(!unlocked.status.success(), "{}", text_of(&unlocked));
    let admitted = json_of(&fixture.native(
        "admit",
        &[
            "--evidence",
            qualification_root,
            "--maintainer",
            OWNER,
            "--reviewer",
            OWNER,
        ],
    ));
    assert_eq!(admitted["success"], true, "{admitted}");
    assert_eq!(admitted["evidence"], evidence);
    let admission = admitted["admissions"][0]["admission"]
        .as_str()
        .unwrap()
        .to_string();
    let (record, _) = Admission::read(
        &fs::read(fixture.trust.join(format!("admissions/{admission}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(record.state, AdmissionState::Admitted);
    assert_eq!(record.maintainer, record.reviewer);
    assert_eq!(record.evidence[0].as_str(), evidence);
    assert_eq!(
        record.next_review.seconds() - record.reviewed_at.seconds(),
        90 * 86_400
    );
    let (policy, _) = Policy::read(&fs::read(fixture.trust.join("policy.json")).unwrap()).unwrap();
    assert_eq!(policy.revision, record.policy_revision);
    assert!(
        policy
            .trusted_admissions
            .iter()
            .any(|row| row.digest.as_str() == admission)
    );
    // The admitted composition builds under its own output root.
    let admitted_root = fixture.output_root("admitted");
    let admitted_root = admitted_root.to_str().unwrap();
    // The lock records the selection; check rechecks it against the policy.
    let locked = fixture.ordinary("lock", &["--json"]);
    assert!(locked.status.success(), "{}", text_of(&locked));
    assert_eq!(json_of(&locked)["native"], 1);
    let lock: Value =
        serde_json::from_slice(&fs::read(fixture.root.join("rava.lock")).unwrap()).unwrap();
    assert_eq!(lock["native"][0]["admission"], admission.as_str());
    assert!(lock["native"][0]["executable_plan"].is_string(), "{lock}");
    assert_eq!(lock["observations"][0]["record_digest"], admission.as_str());
    let checked = fixture.ordinary("check", &["--json"]);
    assert!(checked.status.success(), "{}", text_of(&checked));
    // Changed native source is another descriptor (N03): rava.lock no longer
    // matches the package's inputs, and no admission names the descriptor,
    // so the lock cannot be refreshed either. Restoring the bytes restores
    // the selection.
    let source = fixture.root.join("native/src/lib.rs");
    let reviewed = fs::read(&source).unwrap();
    let mut edited = reviewed.clone();
    edited.extend_from_slice(b"// An unreviewed edit.\n");
    fs::write(&source, &edited).unwrap();
    let changed = fixture.ordinary("check", &["--json"]);
    assert!(!changed.status.success(), "{}", text_of(&changed));
    assert!(
        text_of(&changed).contains("differs from the original local inputs"),
        "{}",
        text_of(&changed)
    );
    let relocked = fixture.ordinary("lock", &["--json"]);
    assert!(!relocked.status.success(), "{}", text_of(&relocked));
    assert!(
        text_of(&relocked).contains("selects no admission"),
        "{}",
        text_of(&relocked)
    );
    fs::write(&source, &reviewed).unwrap();
    let restored = fixture.ordinary("check", &["--json"]);
    assert!(restored.status.success(), "{}", text_of(&restored));
    // run builds the admitted composition once; reference and build reuse it.
    let entry = "WitnessChecks.callback calls again";
    let ran = fixture.ordinary(
        "run",
        &["--native-output-root", admitted_root, "--entry", entry],
    );
    assert!(ran.status.success(), "{}", text_of(&ran));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "true\n");
    let referenced = fixture.ordinary(
        "reference",
        &["--native-output-root", admitted_root, "--entry", entry],
    );
    assert!(referenced.status.success(), "{}", text_of(&referenced));
    assert_eq!(String::from_utf8_lossy(&referenced.stdout), "true\n");
    let executable = fixture.root.join("witness-program");
    let built = fixture.ordinary(
        "build",
        &[
            "--native-output-root",
            admitted_root,
            "--entry",
            "WitnessChecks.closure keeps capture",
            "-o",
            executable.to_str().unwrap(),
        ],
    );
    assert!(built.status.success(), "{}", text_of(&built));
    let output = std::process::Command::new(&executable).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "true\n");
    // Faults are execution faults with the same diagnostics on both engines:
    // a panic, an exhausted work budget, and a callback one level deeper than
    // the operation allows across a nested call, which faults inside the
    // outer call's callback (Design 61 sections 5 and 6). Both engines name
    // the same source sites.
    for (entry, expected) in [
        ("WitnessChecks.panicking", "broke its contract"),
        ("WitnessChecks.exhausting", "adapter work units"),
        ("WitnessChecks.too deep", "adapter callback depth"),
    ] {
        let mut named = Vec::new();
        for command in ["run", "reference"] {
            let faulted = fixture.ordinary(
                command,
                &["--native-output-root", admitted_root, "--entry", entry],
            );
            assert!(
                !faulted.status.success(),
                "{command} {entry}: {}",
                text_of(&faulted)
            );
            assert!(
                text_of(&faulted).contains(expected),
                "{command} {entry}: {}",
                text_of(&faulted)
            );
            // Default failures never print the adapter's own text (N23).
            assert!(
                !text_of(&faulted).contains("witness fault operation panics"),
                "{command} {entry}: {}",
                text_of(&faulted)
            );
            named.push(sites(&text_of(&faulted)));
        }
        assert!(!named[0].is_empty(), "{entry}: no source site");
        assert_eq!(named[0], named[1], "{entry}: run and reference sites");
    }
    let entries: Vec<_> = fs::read_dir(Path::new(admitted_root).join("cache"))
        .unwrap()
        .collect();
    assert_eq!(entries.len(), 1, "one cached admitted composition");
    // A qualification archive cannot stand in for the admitted one.
    let cache: Value =
        serde_json::from_slice(&fs::read(entries[0].as_ref().unwrap().path()).unwrap()).unwrap();
    let archive = Path::new(admitted_root)
        .join(cache["run_directory"].as_str().unwrap())
        .join("outputs")
        .join(cache["archive"]["path"].as_str().unwrap());
    let original = fs::read(&archive).unwrap();
    let qualification_archive =
        fs::read(qualified["composition"]["archive"].as_str().unwrap()).unwrap();
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&archive, &qualification_archive).unwrap();
    let swapped = fixture.ordinary(
        "run",
        &["--native-output-root", admitted_root, "--entry", entry],
    );
    assert!(!swapped.status.success(), "{}", text_of(&swapped));
    assert!(
        text_of(&swapped).contains("changed"),
        "{}",
        text_of(&swapped)
    );
    fs::write(&archive, &original).unwrap();
    // Nor can the qualification runner stand in for the admitted runner.
    let runner = Path::new(admitted_root)
        .join(cache["run_directory"].as_str().unwrap())
        .join("outputs")
        .join(cache["runner"]["path"].as_str().unwrap());
    let original = fs::read(&runner).unwrap();
    let qualification_runner =
        fs::read(qualified["composition"]["runner"].as_str().unwrap()).unwrap();
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&runner, &qualification_runner).unwrap();
    let swapped = fixture.ordinary(
        "reference",
        &["--native-output-root", admitted_root, "--entry", entry],
    );
    assert!(!swapped.status.success(), "{}", text_of(&swapped));
    assert!(
        text_of(&swapped).contains("changed"),
        "{}",
        text_of(&swapped)
    );
    fs::write(&runner, &original).unwrap();
    // A suspended record is a new selection; new use refuses before code runs.
    let suspended = json_of(&fixture.native(
        "admit",
        &[
            "--state",
            "suspended",
            "--maintainer",
            OWNER,
            "--reviewer",
            OWNER,
        ],
    ));
    assert_eq!(suspended["success"], true, "{suspended}");
    let (policy, _) = Policy::read(&fs::read(fixture.trust.join("policy.json")).unwrap()).unwrap();
    assert!(
        !policy
            .trusted_admissions
            .iter()
            .any(|row| row.digest.as_str() == admission)
    );
    let refused = fixture.ordinary("check", &["--json"]);
    assert!(!refused.status.success(), "{}", text_of(&refused));
    assert!(
        text_of(&refused).contains("suspended"),
        "{}",
        text_of(&refused)
    );
}
