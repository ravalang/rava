use super::*;
use rava_source::configuration::ConfigurationLimit;
use std::mem::size_of;
const ALLOWANCE: usize = 2 * 1024 * 1024;

fn run_bounded(
    fixture: &Fixture,
    mode: &str,
    maximum: usize,
    cancellation: &AtomicBool,
    callback: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
) -> Result<WorkerReport, WorkerError> {
    let capsule = File::open(fixture.root.join("capsule")).unwrap();
    run_admitted(
        command(mode),
        &capsule,
        &identity(),
        Duration::from_secs(5),
        cancellation,
        maximum,
        callback,
    )
}
fn valid(kind: FrameKind, bytes: &[u8], _: usize) -> Result<(), WorkerValidationError> {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    if kind == FrameKind::Result && value["test"] != "fixture-test" {
        return Err(WorkerValidationError::Invalid("wrong selected test"));
    }
    Ok(())
}
#[test]
fn borrowed_envelopes_match_legacy_shapes_and_control_bytes() {
    use admission::Shape;
    let identity = identity();
    assert_eq!(
        admission::ControlBytes::start(&identity).unwrap().bytes(),
        control(&identity, "start").unwrap()
    );
    let shapes = [
        (control(&identity, "ready").unwrap(), Shape::Ready),
        (preparation(), Shape::Preparation),
        (result("passed"), Shape::Result),
    ];
    for (bytes, shape) in shapes {
        let mut values = vec![bytes.clone()];
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        if !matches!(shape, Shape::Ready) {
            value["version"] = serde_json::json!(2);
            value["identity_profile"] = serde_json::json!("resolved-v2");
            value["snapshot"] = serde_json::json!("c".repeat(64));
            value["diagnostics"] =
                serde_json::json!([{"nested":[null,true,false,1,-3,1.25,"á\n\t\u{1}"]}]);
            values.push(serde_json::to_vec(&value).unwrap());
        }
        for (field, wrong) in [
            ("extra", serde_json::json!(true)),
            ("version", serde_json::json!(3)),
            ("export_digest", serde_json::json!("wrong")),
            ("diagnostics", serde_json::json!({})),
            ("snapshot", serde_json::json!("x")),
            ("assertion", serde_json::json!("other")),
        ] {
            let mut bad = value.clone();
            bad[field] = wrong;
            values.push(serde_json::to_vec(&bad).unwrap());
        }
        let text = String::from_utf8(bytes.clone()).unwrap();
        values.push(
            text.replace("schema", "sche\\u006da")
                .replace("digest", "dige\\u0073t")
                .into_bytes(),
        );
        values.push(format!("{{\"version\":1,{}", &text[1..]).into_bytes());
        values.push(format!("{text}false").into_bytes());
        for bytes in values {
            let legacy = match shape {
                Shape::Ready => check_control(&bytes, &identity, "ready"),
                Shape::Preparation => check_preparation(&bytes, &identity),
                Shape::Result => check_result(&bytes, &identity),
            };
            assert_eq!(
                admission::check(&bytes, &identity, shape),
                legacy,
                "{}",
                String::from_utf8_lossy(&bytes)
            );
        }
    }
}
#[test]
fn borrowed_nested_values_keep_depth_and_number_refusals() {
    for nested in [
        format!("{}null{}", "[".repeat(140), "]".repeat(140)),
        "1e99999".into(),
        "{\"a\":}".into(),
    ] {
        let source = String::from_utf8(result("passed"))
            .unwrap()
            .replace("\"fixture-test\"", &nested);
        assert!(!check_result(source.as_bytes(), &identity()));
        assert!(!admission::check(
            source.as_bytes(),
            &identity(),
            admission::Shape::Result
        ));
    }
}
#[test]
fn early_admission_and_precancellation_never_spawn() {
    let fixture = Fixture::new();
    let exact = size_of::<WorkerReport>();
    let result = run_bounded(&fixture, "good", exact, &AtomicBool::new(true), valid).unwrap();
    assert!(!result.spawned());
    assert_eq!(result.metadata_bytes(), exact);
    assert_eq!(result.peak_metadata_bytes(), exact);
    assert_eq!(result.process().fault, Some(Fault::Cancelled));
    assert!(result.process().settlement.group_absent);
    assert!(matches!(
        run_bounded(&fixture, "good", exact - 1, &AtomicBool::new(true), valid),
        Err(WorkerError::Limit(_))
    ));
    let minimum = exact + WORKSPACE + 2 * OUTPUT_LIMIT;
    let marker = fixture.root.join("spawned");
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("printf started > \"$1\"")
        .arg("worker-marker")
        .arg(&marker);
    let result = run_admitted(
        command,
        &fixture.capsule,
        &identity(),
        Duration::from_secs(1),
        &AtomicBool::new(false),
        minimum - 1,
        |_, _, _| Ok(()),
    );
    assert!(matches!(result, Err(WorkerError::Limit(_))));
    assert!(!marker.exists());
    // At the exact initial capacity the child starts; its first frame then
    // encounters the genuinely smaller remaining decoder allowance.
    let result = run_bounded(&fixture, "good", minimum, &AtomicBool::new(false), valid).unwrap();
    assert!(result.spawned());
    assert!(result.metadata_limit().is_some());
    settled(result.process());
    assert!(result.process().duration.is_none());
}
#[test]
fn admitted_success_transfers_only_retained_buffers_and_releases_parser_scratch() {
    let fixture = Fixture::new();
    let mut seen = None;
    let result = run_bounded(
        &fixture,
        "good",
        ALLOWANCE,
        &AtomicBool::new(false),
        |kind, bytes, remaining| {
            assert!(remaining < ALLOWANCE - 2 * OUTPUT_LIMIT);
            seen = Some(remaining);
            valid(kind, bytes, remaining)
        },
    )
    .unwrap();
    let process = result.process();
    settled(process);
    assert!(result.spawned());
    assert_eq!(process.fault, None);
    assert_eq!(
        result.metadata_bytes(),
        size_of::<WorkerReport>()
            + process.stdout.prefix.capacity()
            + process.stderr.prefix.capacity()
            + process.result.as_ref().unwrap().capacity()
    );
    assert!(result.peak_metadata_bytes() > result.metadata_bytes());
    assert_eq!(
        seen.unwrap(),
        ALLOWANCE - WORKSPACE - result.metadata_bytes()
    );
    let exact = result.peak_metadata_bytes();
    assert!(
        run_bounded(&fixture, "good", exact, &AtomicBool::new(false), valid)
            .unwrap()
            .metadata_limit()
            .is_none()
    );
    let short = run_bounded(&fixture, "good", exact - 1, &AtomicBool::new(false), valid).unwrap();
    assert!(short.metadata_limit().is_some());
    settled(short.process());
}
#[test]
fn callback_limit_is_retained_with_real_settlement() {
    let fixture = Fixture::new();
    let result = run_bounded(
        &fixture,
        "good",
        ALLOWANCE,
        &AtomicBool::new(false),
        |_, _, remaining| {
            Err(WorkerValidationError::Limit(ConfigurationLimit {
                resource: "parent projection",
                maximum: remaining,
                observed: remaining + 1,
            }))
        },
    )
    .unwrap();
    assert_eq!(
        result.metadata_limit().unwrap().resource,
        "parent projection"
    );
    assert!(matches!(result.process().fault, Some(Fault::Protocol(_))));
    assert!(result.process().result.is_none());
    settled(result.process());
}
#[test]
fn admitted_protocol_and_output_failures_keep_existing_settlement() {
    let fixture = Fixture::new();
    for mode in [
        "preparation",
        "wrong-ready",
        "before-start",
        "empty",
        "partial-header",
        "oversized",
        "repeat",
        "wrong-test",
        "stderr-over",
        "cleanup-failure",
        "signal",
        "maximum-repeat",
    ] {
        let result =
            run_bounded(&fixture, mode, ALLOWANCE, &AtomicBool::new(false), valid).unwrap();
        settled(result.process());
        assert!(result.metadata_limit().is_none(), "{mode}: {result:?}");
        if mode == "preparation" {
            assert!(result.process().preparation_failure.is_some());
        } else {
            assert!(result.process().fault.is_some(), "{mode}: {result:?}");
        }
    }
}
#[test]
fn maximum_terminal_overlaps_repeated_decoder_with_bounded_receipt() {
    let fixture = Fixture::new();
    let result = run_bounded(
        &fixture,
        "maximum-repeat",
        ALLOWANCE,
        &AtomicBool::new(false),
        |_, _, _| Ok(()),
    )
    .unwrap();
    settled(result.process());
    assert!(result.metadata_limit().is_none());
    assert_eq!(result.process().result.as_ref().unwrap().len(), STATE_LIMIT);
    assert!(matches!(result.process().fault, Some(Fault::Protocol(_))));
    assert!(result.peak_metadata_bytes() <= ALLOWANCE);
    assert_eq!(
        result.metadata_bytes(),
        size_of::<WorkerReport>() + 2 * OUTPUT_LIMIT + STATE_LIMIT
    );
}
#[test]
fn admitted_timeout_and_active_cancellation_settle_descendants() {
    let fixture = Fixture::new();
    let capsule = File::open(fixture.root.join("capsule")).unwrap();
    let result = run_admitted(
        command("hang"),
        &capsule,
        &identity(),
        Duration::from_millis(75),
        &AtomicBool::new(false),
        ALLOWANCE,
        valid,
    )
    .unwrap();
    assert_eq!(result.process().fault, Some(Fault::Timeout));
    settled(result.process());
    for mode in ["cancel-preparation", "cancel", "descendant-settlement"] {
        let cancel = AtomicBool::new(false);
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(40));
                cancel.store(true, Ordering::Release);
            });
            run_bounded(&fixture, mode, ALLOWANCE, &cancel, valid).unwrap()
        });
        assert_eq!(
            result.process().fault,
            Some(Fault::Cancelled),
            "{mode}: {result:?}"
        );
        settled(result.process());
    }
}
