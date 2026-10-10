use super::*;

#[test]
fn parent_admission_preserves_exact_and_short_caller_boundaries() {
    let own = size_of::<NativeReport>() + WORKSPACE;
    let caller = MAX_CONFIGURATION_BYTES - own;
    let mut exact = Budget::new(caller).unwrap();
    exact.reserve(own).unwrap();
    assert_eq!(exact.used, MAX_CONFIGURATION_BYTES);
    assert_eq!(exact.peak, MAX_CONFIGURATION_BYTES);
    let mut short = Budget::new(caller + 1).unwrap();
    let ParentError::Limit(limit) = short.reserve(own).unwrap_err() else {
        panic!("parent admission must retain its exact limit")
    };
    assert_eq!(limit.maximum, MAX_CONFIGURATION_BYTES);
    assert_eq!(limit.observed, MAX_CONFIGURATION_BYTES + 1);
}

#[test]
fn parent_retains_actual_digest_capacities_and_releases_only_descendants() {
    let caller = 729;
    let mut budget = Budget::new(caller).unwrap();
    budget.reserve(size_of::<ControlIdentity>()).unwrap();
    let identity = ControlIdentity {
        prepared_digest: budget.copy_digest(&"a".repeat(64)).unwrap(),
        export_digest: budget.copy_digest(&"b".repeat(64)).unwrap(),
    };
    let owned = size_of::<ControlIdentity>()
        + identity.prepared_digest.capacity()
        + identity.export_digest.capacity();
    assert_eq!(budget.used, caller + owned);
    let peak = budget.peak;
    drop(identity);
    budget.release(owned);
    assert_eq!(budget.used, caller);
    assert_eq!(budget.peak, peak);
    assert!(matches!(
        budget.copy_digest("unverified"),
        Err(ParentError::Invalid(_))
    ));
}

#[test]
fn callback_limit_rebases_supervisor_then_complete_parent_exactly_once() {
    let complete_baseline = 1245;
    let supervisor_live = 987;
    let child = ConfigurationLimit {
        resource: "original diagnostic metadata bytes",
        maximum: 250,
        observed: 251,
    };
    let supervisor = rebase_limit(
        child,
        supervisor_live,
        MAX_CONFIGURATION_BYTES - complete_baseline,
    );
    let parent = rebase_limit(supervisor, complete_baseline, MAX_CONFIGURATION_BYTES);
    assert_eq!(parent.resource, child.resource);
    assert_eq!(parent.maximum, MAX_CONFIGURATION_BYTES);
    assert_eq!(
        parent.observed,
        complete_baseline + supervisor_live + child.observed
    );
    assert_eq!(
        rebase_wire(
            AdmittedWireError::Limit(child),
            complete_baseline + supervisor_live
        ),
        AdmittedWireError::Limit(parent)
    );
    assert_eq!(
        rebase_wire(WireError::Malformed.into(), complete_baseline),
        AdmittedWireError::Wire(WireError::Malformed)
    );
}

#[test]
fn parent_settlement_retains_term_kill_and_unsettled_facts() {
    let mut value = process::Settlement {
        leader_reaped: true,
        group_absent: true,
        ..Default::default()
    };
    assert_eq!(settled(&value), ReceiptSettlement::Completed);
    value.term_requested = true;
    assert_eq!(settled(&value), ReceiptSettlement::Failed);
    value.kill_requested = true;
    assert_eq!(settled(&value), ReceiptSettlement::Unknown);
    value.kill_requested = false;
    value.group_absent = false;
    assert_eq!(settled(&value), ReceiptSettlement::Unknown);
    value.group_absent = true;
    value.leader_reaped = false;
    assert_eq!(settled(&value), ReceiptSettlement::Unknown);
}

#[test]
fn parent_missing_result_and_observed_interruption_never_pass() {
    let mut report = ProcessReport {
        preparation_failure: None,
        result: None,
        stdout: Default::default(),
        stderr: Default::default(),
        duration: None,
        exit_code: Some(0),
        signal: None,
        fault: None,
        settlement: process::Settlement {
            leader_reaped: true,
            group_absent: true,
            ..Default::default()
        },
    };
    assert_eq!(
        classify(&report, None, false, false),
        ReceiptStatus::Faulted
    );
    for fault in [process::Fault::Timeout, process::Fault::Cancelled] {
        report.fault = Some(fault);
        assert_eq!(
            classify(&report, None, true, true),
            ReceiptStatus::Interrupted
        );
    }
}
