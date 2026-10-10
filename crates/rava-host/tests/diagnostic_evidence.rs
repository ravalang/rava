use rava_host::{Host, HostError, Kind, Persistence, Request};
use rava_source::diagnostic::{FactValue, Reason};

fn request(name: &str, kind: Kind, maximum: usize) -> Request {
    Request {
        file_policy: None,
        name: name.into(),
        kind,
        maximum,
        persistence: Persistence::Written,
        root: None,
        provider: None,
    }
}
fn reason(error: &HostError, expected: Reason) {
    let diagnostic = error.diagnostic("E_GRANT");
    let e = diagnostic.explanation.unwrap();
    assert_eq!(e.reason, expected);
    e.validate().unwrap();
}
fn state(error: HostError) -> String {
    reason(&error, Reason::GrantValidity);
    error
        .diagnostic("E_GRANT")
        .explanation
        .unwrap()
        .facts
        .into_iter()
        .find_map(|f| match f.value {
            FactValue::Authority { state, .. } => Some(state),
            _ => None,
        })
        .unwrap()
}
#[test]
fn grant_states_are_distinct_and_do_not_reveal_another_hosts_grant() {
    let mut host = Host::memory();
    let grant = host.grant(request("cells", Kind::State, 1)).unwrap();
    assert_eq!(
        state(host.validate(grant, Kind::Clock).unwrap_err()),
        "wrong_kind"
    );
    let mut other = Host::memory();
    other
        .grant(request("private-name", Kind::State, 1))
        .unwrap();
    let error = other.validate(grant, Kind::State).unwrap_err();
    assert!(!format!("{error:?}").contains("private-name"));
    assert_eq!(state(error), "foreign_host");
    host.revoke(grant).unwrap();
    assert_eq!(
        state(host.validate(grant, Kind::State).unwrap_err()),
        "revoked"
    );
}
#[test]
fn quotas_and_attenuation_retain_measured_bounds_and_preserve_authority() {
    let mut host = Host::memory();
    let grant = host.grant(request("cells", Kind::State, 1)).unwrap();
    host.new_cell(grant).unwrap();
    let error = host.new_cell(grant).unwrap_err();
    reason(&error, Reason::HostLimit);
    assert!(
        error
            .diagnostic("E_HOST_RUNTIME")
            .explanation
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(
                &f.value,
                FactValue::Budget {
                    maximum: Some(1),
                    observed: Some(2),
                    ..
                }
            ))
    );
    host.release_cell(grant);
    host.new_cell(grant).unwrap();
    let files = host.grant(request("files", Kind::FileWrite, 32)).unwrap();
    let error = host.attenuate(files, "child", 33).unwrap_err();
    reason(&error, Reason::GrantAttenuation);
    assert!(error.diagnostic("E_GRANT").explanation.unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Bounds { maximum: Some(n), observed, .. } if n == "32" && observed == "33")));
    host.validate(files, Kind::FileWrite).unwrap();
    host.seed_directory(files, "child").unwrap();
    let child = host.attenuate(files, "child", 16).unwrap();
    host.revoke(files).unwrap();
    assert_eq!(
        state(host.validate(child, Kind::FileWrite).unwrap_err()),
        "revoked"
    );
}
#[test]
fn grant_selection_retains_labels_kinds_and_missing_declarations() {
    let manifest = "[grants.clock]\nkind='clock'\n";
    let parameters = vec![("using".into(), "State".into())];
    let empty =
        rava_host::selections(manifest, std::path::Path::new("."), &[], &parameters).unwrap_err();
    reason(&empty, Reason::GrantSelection);
    assert!(
        empty
            .diagnostic("E_GRANT")
            .explanation
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(
                &f.value,
                FactValue::Arity {
                    expected: 1,
                    actual: 0,
                    ..
                }
            ))
    );
    let wrong = rava_host::selections(
        manifest,
        std::path::Path::new("."),
        &["using=clock".into()],
        &parameters,
    )
    .unwrap_err();
    assert_eq!(state(wrong), "wrong_kind");
    let missing = rava_host::selections(
        manifest,
        std::path::Path::new("."),
        &["using=missing".into()],
        &parameters,
    )
    .unwrap_err();
    reason(&missing, Reason::GrantSelection);
    assert!(
        missing
            .diagnostic("E_GRANT")
            .explanation
            .unwrap()
            .facts
            .iter()
            .any(
                |f| matches!(&f.value, FactValue::Alternatives { names, .. } if names == &["clock"])
            )
    );
}
#[test]
fn file_failures_clock_context_and_binding_lifecycle_keep_their_causes() {
    let missing = std::env::temp_dir()
        .join(format!("rava-absent-host-{}", std::process::id()))
        .join("rava.toml");
    let error = rava_host::read_manifest(&missing).unwrap_err();
    reason(&error, Reason::HostIo);
    assert!(error.diagnostic("E_GRANT").explanation.unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Source { name, .. } if name == &missing.display().to_string())));
    let mut host = Host::memory();
    let clock = host.grant(request("clock", Kind::Clock, 1)).unwrap();
    host.set_clock(None).unwrap();
    reason(&host.now(clock).unwrap_err(), Reason::ClockUnavailable);
    host.set_clock(Some(-17)).unwrap();
    assert_eq!(host.now(clock).unwrap(), -17);
    let mut changed = request("clock", Kind::Clock, 1);
    changed.maximum = 2;
    reason(&host.grant(changed).unwrap_err(), Reason::GrantRequest);
}
#[test]
fn host_lifecycle_and_fault_boundaries_keep_their_operation_and_requirement() {
    for (error, expected) in [
        (
            HostError::state(
                "open stream",
                "the host is sealed",
                "Open streams before sealing the host.",
            ),
            Reason::HostState,
        ),
        (
            HostError::resource(
                "pull",
                "stream",
                "already closed",
                "Use a live stream belonging to the current task.",
            ),
            Reason::HostOwnership,
        ),
        (
            HostError::internal("join task", "worker state is unavailable"),
            Reason::HostInvariant,
        ),
    ] {
        reason(&error, expected);
        let d = error.diagnostic("E_HOST_RUNTIME");
        assert!(!d.notes.is_empty());
        assert!(
            d.explanation
                .unwrap()
                .facts
                .iter()
                .any(|f| matches!(f.value, FactValue::Operation(_)))
        );
    }
}
