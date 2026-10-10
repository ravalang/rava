//! Files values, captured authority and byte resources through both engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use rava_host::{Host, IOWorkPolicy, Kind, Persistence, Request, files::Policy};
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
#[test]
fn files_paths_and_snapshot_values_agree_between_engines() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-files.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}
#[test]
fn files_public_host_operations_and_io_agree_between_engines() {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "rava-files-public-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let fixture = strings::Fixture::new();
    let source = include_str!("../../rava-compiler/tests/fixtures/standard-files-host.rava");
    let program = fixture.program(source);
    for memory in [true, false] {
        let mut host = if memory { Host::memory() } else { Host::real() };
        host.install_io_work(IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        let mut grants = Vec::new();
        for (name, kind, remove) in [
            ("reads", Kind::FileRead, false),
            ("writes", Kind::FileWrite, true),
        ] {
            grants.push(
                host.grant(Request {
                    name: name.into(),
                    kind,
                    root: Some(root.clone()),
                    maximum: 64,
                    persistence: Persistence::Written,
                    provider: None,
                    file_policy: Some(Policy {
                        maximum_entries: 1024,
                        remove,
                    }),
                })
                .unwrap(),
            );
        }
        let result =
            rava_reference::execute_with_host(&program, Default::default(), host, grants).unwrap();
        assert_eq!(result.output, "true\n", "memory={memory}");
        assert!(fs::read_dir(&root).unwrap().next().is_none());
    }
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let executable = root.join("program");
    rava_codegen::build(
        &program,
        &executable,
        &rava_codegen::Toolchain {
            clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
            runtime: profile.join("librava_runtime.a"),
        },
    )
    .unwrap();
    let manifest = root.join("rava.toml");
    fs::write(&manifest, format!("[grants.reads]\nkind = \"file-read\"\nroot = {:?}\nmaximum_bytes = 64\nmaximum_entries = 1024\n\n[grants.writes]\nkind = \"file-write\"\nroot = {:?}\nmaximum_bytes = 64\nmaximum_entries = 1024\nremove = true\npersistence = \"written\"\n",root,root)).unwrap();
    let output = Command::new(&executable)
        .arg("--manifest")
        .arg(&manifest)
        .args(["--grant", "reading=reads", "--grant", "using=writes"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"true\n");
    assert!(!root.join("folder").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn temporary_owners_retain_and_return_their_cleanup_allocation() {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "rava-files-heap-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let fixture = strings::Fixture::new();
    let simultaneous = "import Rava.Files as Files\ndef main(using writes of FileWrite) ret Outcome of Bool because Files.FilesIssue requires [FileWrite] =\n  let first be call Files.make temporary directory(inside: call Files.root path(), using: writes)?\n  let second_result be call Files.make temporary directory(inside: call Files.root path(), using: writes)\n  let second_ok be when second_result\n    is perfect with second then\n      let finished be call Files.finish temporary directory(directory: second, using: writes)\n      yield when finished\n        is perfect with _ then\n          yield true\n        is anything then\n          yield false\n    is anything then\n      yield false\n  let finished be call Files.finish temporary directory(directory: first, using: writes)?\n  return perfect with second_ok\n";
    let sequential = "import Rava.Files as Files\ndef once(using writes of FileWrite) ret Outcome of Bool because Files.FilesIssue requires [FileWrite] =\n  let temp be call Files.make temporary directory(inside: call Files.root path(), using: writes)?\n  let finished be call Files.finish temporary directory(directory: temp, using: writes)?\n  return perfect with true\ndef main(using writes of FileWrite) ret Outcome of Bool because Files.FilesIssue requires [FileWrite] =\n  let a be call once(using: writes)?\n  let b be call once(using: writes)?\n  let c be call once(using: writes)?\n  let d be call once(using: writes)?\n  return perfect with (a and b and c and d)\n";
    for (source, heap, passes) in [
        (simultaneous, 2 << 20, false),
        (simultaneous, 4 << 20, true),
        (sequential, 2 << 20, true),
    ] {
        let program = fixture.program(source);
        let mut host = Host::real();
        host.install_io_work(IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        let grant = host
            .grant(Request {
                name: "writes".into(),
                kind: Kind::FileWrite,
                root: Some(root.clone()),
                maximum: 64,
                persistence: Persistence::Written,
                provider: None,
                file_policy: Some(Policy {
                    maximum_entries: 1024,
                    remove: true,
                }),
            })
            .unwrap();
        let config = rava_reference::Config {
            heap_bytes: heap,
            ..Default::default()
        };
        let result = rava_reference::execute_with_host(&program, config, host, vec![grant]);
        if passes {
            assert_eq!(result.unwrap().output, "perfect(true)\n");
        } else {
            let failure = format!("{:?}", result.unwrap_err());
            assert!(failure.contains("filesystem bytes"), "{failure}");
        }
        assert!(
            fs::read_dir(&root).unwrap().next().is_none(),
            "fault or normal exit left an owned directory behind"
        );
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn completed_mutations_keep_progress_when_publication_exhausts_steps_or_values() {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "rava-files-publication-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let fixture = strings::Fixture::new();
    for mode in 0..3 {
        let finish = mode != 0;
        let wrong = mode == 2;
        let body = if finish {
            "  let owner be call Files.make temporary directory(inside: call Files.root path(), using: writes)?\n  let held be [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24]\n  let finished be call Files.finish temporary directory(directory: owner, using: writes)\n  return when call size(of: held) == 24\n    is true then\n      yield finished\n    is false then\n      yield finished\n"
        } else {
            "  let path be when call Files.child path(of: call Files.root path(), name: \"created\")\n    is perfect with p then\n      yield p\n    is anything then\n      yield call Files.root path()\n  return call Files.create directory(at: path, using: writes)\n"
        };
        let body = if wrong {
            body.replace(
                "directory: owner, using: writes",
                "directory: owner, using: other",
            )
        } else {
            body.into()
        };
        let extra = if wrong { ", other of FileWrite" } else { "" };
        let program = fixture.program(&format!("import Rava.Files as Files\ndef main(using writes of FileWrite{extra}) ret Outcome of Files.ChangeReceipt because Files.FilesIssue requires [FileWrite] =\n{body}"));
        for values in [false, true] {
            let mut saw_progress = false;
            let mut saw_success = false;
            for allowance in 1..=600 {
                let mut host = Host::real();
                host.install_io_work(
                    IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).unwrap(),
                )
                .unwrap();
                let grant = host
                    .grant(Request {
                        name: "writes".into(),
                        kind: Kind::FileWrite,
                        root: Some(root.clone()),
                        maximum: 64,
                        persistence: Persistence::Written,
                        provider: None,
                        file_policy: Some(Policy {
                            maximum_entries: 1024,
                            remove: true,
                        }),
                    })
                    .unwrap();
                let mut grants = vec![grant];
                if wrong {
                    grants.push(
                        host.grant(Request {
                            name: "other".into(),
                            kind: Kind::FileWrite,
                            root: Some(root.clone()),
                            maximum: 64,
                            persistence: Persistence::Written,
                            provider: None,
                            file_policy: Some(Policy {
                                maximum_entries: 1024,
                                remove: true,
                            }),
                        })
                        .unwrap(),
                    );
                }
                let mut config = rava_reference::Config::default();
                if values {
                    config.runtime.values = allowance;
                } else {
                    config.runtime.steps = Some(allowance as u64);
                }
                let result = rava_reference::execute_with_host(&program, config, host, grants);
                if let Err(error) = &result {
                    let message = error.to_string();
                    if message.contains("result publication failed") {
                        assert!(
                            message.contains("1 completed namespace changes"),
                            "{message}"
                        );
                        assert!(
                            message.contains(if values {
                                "live managed values"
                            } else {
                                "execution step"
                            }),
                            "{message}"
                        );
                        assert_eq!(root.join("created").exists(), !finish);
                        saw_progress = true;
                    }
                }
                if root.join("created").exists() {
                    fs::remove_dir(root.join("created")).unwrap();
                }
                assert!(
                    fs::read_dir(&root).unwrap().next().is_none(),
                    "temporary cleanup failed"
                );
                if result.is_ok() {
                    saw_success = true;
                    break;
                }
            }
            assert!(
                saw_progress && saw_success,
                "finish={finish}, values={values}, progress={saw_progress}, success={saw_success}"
            );
        }
    }
    fs::remove_dir(root).unwrap();
}
