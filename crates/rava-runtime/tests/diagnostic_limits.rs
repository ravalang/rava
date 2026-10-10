use num_bigint::BigInt;
use rava_diagnostics::{Sources, diagnostic_json, human};
use rava_runtime::{LimitKind, Limits, Runtime, RuntimeError};
use rava_source::diagnostic::{FactValue, Reason};

#[test]
fn measured_failure_survives_both_adapters_without_publishing_a_value() {
    let mut runtime = Runtime::new(Limits {
        bits: 8,
        ..Limits::default()
    });
    runtime.enter().unwrap();
    let saved = runtime.allocate(BigInt::from(255)).unwrap();
    let failure = runtime.allocate(BigInt::from(256)).unwrap_err();
    assert_eq!(
        failure,
        RuntimeError::budget("integer bit length", 8, Some(9))
    );
    assert_eq!(runtime.live_values(), 1);
    assert_eq!(runtime.get(saved).unwrap(), &BigInt::from(255));
    let diagnostic = failure.diagnostic("E_HOST_RUNTIME", "plus");
    let explanation = diagnostic.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert!(explanation.facts.iter().any(|fact| matches!(
        &fact.value,
        FactValue::Budget {
            maximum: Some(8),
            observed: Some(9),
            ..
        }
    )));
    let sources = Sources::default();
    assert_eq!(
        human(&diagnostic, &sources, false),
        "`plus` exceeds the integer bit length limit: 9 required, 8 allowed.\n"
    );
    let json = diagnostic_json(&sources, &diagnostic);
    assert!(json.to_string().contains("runtime.limit"));
    assert!(!json.to_string().contains("\\u001b"));
}

#[test]
fn allocation_failure_retains_request_without_inventing_a_memory_limit() {
    let failure = RuntimeError::allocation("record field slots", Some(128));
    let diagnostic = failure.diagnostic("E_HOST_RUNTIME", "construct Sale");
    let explanation = diagnostic.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert_eq!(explanation.reason, Reason::RuntimeAllocation);
    assert!(explanation.facts.iter().any(|fact| matches!(
        &fact.value,
        FactValue::Budget {
            maximum: None,
            observed: Some(128),
            ..
        }
    )));
    assert_eq!(
        human(&diagnostic, &Sources::default(), false),
        "`construct Sale` could not reserve 128 record field slots.\n"
    );
    assert!(matches!(failure, RuntimeError::Limit(limit) if limit.kind == LimitKind::Allocation));
}

#[test]
fn layout_count_and_name_limits_report_the_dimension_that_failed() {
    let mut runtime = Runtime::default();
    assert_eq!(
        runtime.schema_begin(rava_runtime::RECORD_KIND_BASE, 129),
        Err(RuntimeError::budget("fields per record", 128, Some(129)))
    );
    runtime
        .schema_begin(rava_runtime::RECORD_KIND_BASE, 1)
        .unwrap();
    for _ in 0..256 {
        runtime
            .schema_name(rava_runtime::RECORD_KIND_BASE, None, 'A' as u32)
            .unwrap();
    }
    assert_eq!(
        runtime.schema_name(rava_runtime::RECORD_KIND_BASE, None, 'A' as u32),
        Err(RuntimeError::budget("record name bytes", 256, Some(257)))
    );
    assert!(matches!(
        Runtime::default().schema_begin(rava_runtime::RECORD_KIND_BASE, 0),
        Err(RuntimeError::Internal(_))
    ));
}

#[test]
fn multiplication_reports_the_checked_work_bound_before_computing() {
    let mut runtime = Runtime::new(Limits {
        bits: 8,
        ..Limits::default()
    });
    runtime.enter().unwrap();
    let a = runtime.allocate(BigInt::from(255)).unwrap();
    let b = runtime.allocate(BigInt::from(3)).unwrap();
    assert_eq!(
        runtime.multiply(a, b),
        Err(RuntimeError::budget(
            "integer multiplication work bits",
            9,
            Some(10)
        ))
    );
    assert_eq!(runtime.live_values(), 2);
}
#[test]
fn execution_faults_keep_distinct_causes_and_shared_presentation() {
    use rava_runtime::RuntimeError;
    use rava_source::diagnostic::Reason;
    for (error, reason) in [
        (RuntimeError::InvalidHandle, Reason::RuntimeInvariant),
        (RuntimeError::MissingFrame, Reason::RuntimeInvariant),
        (RuntimeError::InvalidDigit, Reason::RuntimeInvariant),
        (RuntimeError::InvalidKind, Reason::RuntimeInvariant),
        (RuntimeError::Reentrant, Reason::RuntimeInvariant),
        (RuntimeError::TaskCancelled, Reason::RuntimeCancellation),
        (
            RuntimeError::UninitializedFunction,
            Reason::RuntimeInvalidFunction,
        ),
    ] {
        let d = error.diagnostic("E_RUNTIME", "evaluate callback");
        let e = d.explanation.as_ref().unwrap();
        assert_eq!(e.reason, reason);
        e.validate().unwrap();
        assert!(d.message.contains("callback") || d.message.contains("function value"));
        let data = rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &d);
        assert_eq!(data["explanation"]["reason"], reason.id());
        assert!(data["labels"].as_array().unwrap().is_empty());
    }
}
