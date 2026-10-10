use super::*;

#[test]
fn parent_diagnostic_sources_retain_each_admitted_physical_revision() {
    use rava_source::{SourceLimit, SourceStore};
    let mut store = SourceStore::default();
    let text = "## @rava 1\r\n## Café.\r\npublic def answer() ret Int =\r\n  return 42\r\n";
    let original = store
        .add(
            "/rava-original.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let context = rava_compiler::standard::StandardContext::from_root("/unused-standard");
    let checked = metadata::checked_source(original.clone(), &context, View::Local).unwrap();
    let mut export = export::assemble(&checked, View::Local).unwrap();
    let key = export
        .sources
        .physical_sources()
        .find(|row| row.snapshot.file() == original.file())
        .unwrap()
        .key
        .clone();
    let copy = store
        .add("/rava-copy.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let newer = store
        .revise(copy.file(), text.as_bytes(), SourceLimit::default())
        .unwrap();
    export.sources.bind_equivalent(&key, copy.clone()).unwrap();
    export.sources.bind_equivalent(&key, newer.clone()).unwrap();
    let manifest = store
        .add("/rava.toml", b"", SourceLimit::default())
        .unwrap();
    let sources = source_map(&export, &manifest).unwrap();
    for expected in [&original, &copy, &newer] {
        let span = expected
            .span(text.find("Café").unwrap()..text.find("Café").unwrap() + "Café".len())
            .unwrap();
        let retained = sources.sources().get(span).unwrap();
        assert_eq!(retained.name(), expected.name());
        assert_eq!(retained.file(), expected.file());
        assert_eq!(retained.revision(), expected.revision());
        assert_eq!(retained.slice(span).unwrap(), "Café");
    }
}

fn empty_report() -> Value {
    json!({"schema":"rava.test-report","version":1,"export_digest":"a".repeat(64),
        "mode":"functions","status":"invalid","discovered":[],"examples":[],"receipts":[],"diagnostics":[]})
}
fn passed() -> Value {
    json!({"schema":"rava.tests","version":1,"export_digest":"a".repeat(64),
        "test":{"snapshot":"a".repeat(64),"key":{"module":{"origin":"standalone","domain":"Checks"},"kind":"function","name":["a check"]}},
        "engine":"reference","target":rava_stdlib::TARGET,"status":"passed","assertion":"passed",
        "settlement":"completed","diagnostics":[],"duration_ms":0})
}
fn has_truncation(report: &Value) -> bool {
    report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|diagnostic| {
            diagnostic["code"] == "E_LIMIT"
                && diagnostic["explanation"]["facts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|fact| {
                        fact["value"]["kind"] == "evidence_omitted"
                            && fact["value"]["cause"] == "limit"
                            && fact["value"]["amount"].is_null()
                    })
        })
}

#[test]
fn aggregate_admission_counts_unicode_escaping_and_exact_boundary() {
    let mut report = empty_report();
    let value = json!({"unicode":"😀é\n".repeat(64)});
    let initial = rava_source::canonical::encoded_len(&report, REPORT_LIMIT).unwrap();
    let reserve = rava_source::canonical::encoded_len(&truncation(), REPORT_LIMIT).unwrap() + 16;
    let size = rava_source::canonical::encoded_len(&value, REPORT_LIMIT).unwrap() - 1;
    let exact = initial + reserve + size;
    let mut budget = ReportBudget::new(&report, exact).unwrap();
    budget.push(&mut report, "receipts", value.clone()).unwrap();
    assert_eq!(budget.used + budget.reserve, exact);
    let before = report.clone();
    let used = budget.used;
    assert!(budget.push(&mut report, "receipts", json!(0)).is_err());
    assert_eq!(report, before);
    assert_eq!(budget.used, used);
    let mut report = empty_report();
    let mut budget = ReportBudget::new(&report, exact - 1).unwrap();
    assert!(budget.push(&mut report, "receipts", value).is_err());
    assert!(report["receipts"].as_array().unwrap().is_empty());
}

#[test]
fn receipt_overflow_retains_prefix_and_reports_failure_with_omission() {
    let mut report = empty_report();
    let first = passed();
    let initial = rava_source::canonical::encoded_len(&report, REPORT_LIMIT).unwrap();
    let reserve = rava_source::canonical::encoded_len(&truncation(), REPORT_LIMIT).unwrap() + 16;
    let limit =
        initial + reserve + rava_source::canonical::encoded_len(&first, REPORT_LIMIT).unwrap() - 1;
    let mut budget = ReportBudget::new(&report, limit).unwrap();
    budget.push(&mut report, "receipts", first.clone()).unwrap();
    assert!(budget.push(&mut report, "receipts", passed()).is_err());
    mark_truncated(&mut report);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["receipts"], json!([first]));
    assert!(has_truncation(&report));
    let bytes = rava_source::canonical::encode(&report, limit).unwrap();
    assert!(bytes.len() <= limit);
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed, report);
}

#[test]
fn discovery_overflow_and_final_fallback_remain_structured_and_never_pass() {
    let mut report = empty_report();
    mark_truncated(&mut report);
    assert_eq!(report["status"], "invalid");
    assert!(has_truncation(&report));
    report["receipts"] = json!([passed()]);
    report["status"] = "passed".into();
    let fallback = truncated_fallback(&report);
    assert_eq!(fallback["status"], "failed");
    assert_eq!(fallback["export_digest"], report["export_digest"]);
    assert_eq!(fallback["mode"], report["mode"]);
    assert!(fallback["receipts"].as_array().unwrap().is_empty());
    assert!(has_truncation(&fallback));
    assert!(rava_source::canonical::encode(&fallback, 4096).is_ok());
}

#[test]
fn forced_kill_or_unreaped_scope_preserves_unknown_settlement() {
    let mut value = process::Settlement {
        leader_reaped: true,
        group_absent: true,
        ..Default::default()
    };
    assert_eq!(settlement(&value), "completed");
    value.term_requested = true;
    assert_eq!(settlement(&value), "failed");
    value.kill_requested = true;
    assert_eq!(settlement(&value), "unknown");
    value.kill_requested = false;
    value.group_absent = false;
    assert_eq!(settlement(&value), "unknown");
    value.group_absent = true;
    value.leader_reaped = false;
    assert_eq!(settlement(&value), "unknown");
}

#[test]
fn preparation_cancellation_retains_registered_interruption_diagnostic() {
    let token = AtomicBool::new(false);
    assert!(interrupted(&token).is_ok());
    token.store(true, Ordering::Release);
    let errors = interrupted(&token).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "E_TEST");
    let explanation = errors[0].explanation.as_ref().unwrap();
    assert_eq!(
        explanation.reason,
        rava_source::diagnostic::Reason::TestInterrupted
    );
    explanation.validate().unwrap();
}

fn failure_options(extra: &[&str]) -> Options {
    let arguments = ["test", "checks.rava", "--json"]
        .into_iter()
        .chain(extra.iter().copied())
        .map(std::ffi::OsString::from)
        .collect::<Vec<_>>();
    tooling_command::parse(&arguments).unwrap()
}

#[test]
fn early_failures_preserve_mode_and_original_source_without_execution_receipts() {
    let mut store = SourceStore::default();
    store
        .add("unrelated.rava", b"", SourceLimit::default())
        .unwrap();
    let source = store
        .add(
            "checks.rava",
            b"\nwrong declaration\n",
            SourceLimit::default(),
        )
        .unwrap();
    let diagnostic = tooling::test_error(
        rava_source::diagnostic::Reason::TestEntry,
        "The selected declaration is invalid.",
        Some(source.span(1..5).unwrap()),
    );
    for (extra, mode) in [
        (vec![], "functions"),
        (vec!["--list"], "list"),
        (vec!["--doc"], "documentation"),
    ] {
        let report = failure_report(
            &failure_options(&extra),
            std::slice::from_ref(&source),
            std::slice::from_ref(&diagnostic),
        );
        let mut output = Vec::new();
        assert_eq!(finish_json(&report, 1, &mut output), 1);
        let parsed: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(parsed["mode"], mode);
        assert_eq!(parsed["status"], "invalid");
        assert!(parsed["export_digest"].is_null());
        for field in ["discovered", "examples", "receipts"] {
            assert!(parsed[field].as_array().unwrap().is_empty());
        }
        let diagnostic = &parsed["diagnostics"][0];
        assert_eq!(diagnostic["source"], "checks.rava");
        assert_eq!(diagnostic["labels"][0]["line"], 2);
        assert_eq!(diagnostic["labels"][0]["file_id"], source.file().number());
        assert_eq!(diagnostic["explanation"]["facts"][0]["origin"]["line"], 2);
        assert!(!has_truncation(&parsed));
    }
}

#[test]
fn early_failure_route_bounds_large_diagnostics_and_keeps_json_off_stderr() {
    const CHILD: &str = "RAVA_E02_REPORT_ADMISSION_CHILD";
    const TEST: &str = "testing::report_tests::early_failure_route_bounds_large_diagnostics_and_keeps_json_off_stderr";
    // Each large message occupies roughly 20 MiB after canonical escaping;
    // together they exceed the real 32 MiB cap, despite only four diagnostics.
    let length = REPORT_LIMIT / 10;
    if std::env::var_os(CHILD).is_some() {
        let mut errors = [
            "first retained diagnostic",
            "large retained",
            "large omitted",
            "last omitted",
        ]
        .map(|message| {
            tooling::test_error(rava_source::diagnostic::Reason::TestEntry, message, None)
        });
        errors[1].message = "\u{0001}".repeat(length).into();
        errors[2].message = "\u{0002}".repeat(length).into();
        let status = tooling::failed(&failure_options(&[]), &[], &errors);
        std::process::exit(i32::from(status));
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--nocapture", "--quiet"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    // Remove only libtest's pre-test banner. The child exits immediately after
    // the real CLI route, so all following bytes are its single JSON document.
    let start = output.stdout.iter().position(|byte| *byte == b'{').unwrap();
    let bytes = &output.stdout[start..];
    assert!(!bytes.is_empty());
    assert!(bytes.len() <= REPORT_LIMIT);
    assert_eq!(bytes.last(), Some(&b'\n'));
    let report: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(report["status"], "invalid");
    assert!(report["export_digest"].is_null());
    assert!(report["receipts"].as_array().unwrap().is_empty());
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 3);
    assert_eq!(diagnostics[0]["message"], "first retained diagnostic");
    let retained = diagnostics[1]["message"].as_str().unwrap();
    assert_eq!(retained.len(), length);
    assert!(retained.bytes().all(|byte| byte == 1));
    assert_eq!(diagnostics[2]["code"], "E_LIMIT");
    assert!(has_truncation(&report));
}

#[test]
fn json_writer_emits_a_failure_envelope_when_final_encoding_fails() {
    let mut report = empty_report();
    // Canonical report encoding rejects fractional numbers. Exercise the final
    // defensive route itself, including its nonempty output and failure status.
    report["discovered"] = json!([1.25]);
    let mut output = Vec::new();
    assert_eq!(finish_json(&report, 0, &mut output), 1);
    assert!(!output.is_empty());
    assert!(output.len() <= 4096);
    let report: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["status"], "invalid");
    assert!(has_truncation(&report));
}

#[test]
fn worker_frame_profile_and_snapshot_join_before_diagnostic_projection() {
    use rava_source::{SourceLimit, SourceStore};
    let source = SourceStore::default()
        .add(
            "frame.rava",
            b"public def answer() ret Int =\n  return 42\n",
            SourceLimit::default(),
        )
        .unwrap();
    let mut checked = metadata::checked_source(
        source,
        &rava_compiler::standard::StandardContext::from_root("/unused-standard"),
        View::Local,
    )
    .unwrap();
    let test = json!({"selected":"test"});
    for resolved in [false, true] {
        if resolved {
            checked.identity = metadata::MetadataIdentity::ResolvedV2(None);
        }
        let export = export::assemble(&checked, View::Local).unwrap();
        for kind in [
            process::FrameKind::PreparationFailure,
            process::FrameKind::Result,
        ] {
            let mut frame = json!({"version":if resolved {2} else {1},"export_digest":export.digest(),"test":test});
            if resolved {
                frame["identity_profile"] = "resolved-v2".into();
                frame["snapshot"] = export.snapshot().into();
            }
            frame_identity(&export, &test, kind, &frame).unwrap();
            for mutation in 0..4 {
                let mut bad = frame.clone();
                match mutation {
                    0 => bad["version"] = 0.into(),
                    1 => bad["export_digest"] = "0".repeat(64).into(),
                    2 => bad["snapshot"] = "0".repeat(64).into(),
                    _ => bad["identity_profile"] = "project-v1".into(),
                }
                assert!(frame_identity(&export, &test, kind, &bad).is_err());
            }
            if kind == process::FrameKind::Result {
                frame["test"] = json!({"selected":"other"});
                assert!(frame_identity(&export, &test, kind, &frame).is_err());
            }
        }
    }
}
