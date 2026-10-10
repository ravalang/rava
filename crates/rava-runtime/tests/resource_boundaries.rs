use rava_host::{Host, Kind, Persistence, Request};
use rava_runtime::{Limits, RECORD_KIND_BASE as BASE, Runtime};
fn schema(r: &mut Runtime, k: u32, name: &str, fields: &[(&str, u32)], role: u32, label: &str) {
    r.schema_begin(k, fields.len()).unwrap();
    for c in name.chars() {
        r.schema_name(k, None, c as u32).unwrap();
    }
    for (i, (name, kind)) in fields.iter().enumerate() {
        r.schema_field(k, i, *kind).unwrap();
        for c in name.chars() {
            r.schema_name(k, Some(i), c as u32).unwrap();
        }
    }
    r.type_role(k, role).unwrap();
    for c in label.chars() {
        r.type_label(k, c as u32).unwrap();
    }
}
fn state_runtime() -> (Runtime, u64) {
    let mut r = Runtime::default();
    schema(&mut r, BASE, "State", &[("_storage", 0)], 33, "State");
    schema(
        &mut r,
        BASE + 1,
        "Cell",
        &[("_task", 0), ("_grant", 0), ("_value", 0)],
        33,
        "Cell of (Int)",
    );
    schema(&mut r, BASE + 2, "Boxed", &[("cell", BASE + 1)], 0, "Boxed");
    r.seal_schemas().unwrap();
    let mut host = Host::memory();
    let grant = host
        .grant(Request {
            file_policy: None,
            provider: None,
            name: "state".into(),
            kind: Kind::State,
            root: None,
            maximum: 4,
            persistence: Persistence::Written,
        })
        .unwrap();
    r.install_host(host, vec![grant]).unwrap();
    let arguments = r.grant_arguments(&[("using".into(), BASE)]).unwrap();
    r.enter().unwrap();
    (r, arguments[0])
}
#[test]
fn native_storage_cannot_be_constructed_projected_or_compared() {
    let (mut r, state) = state_runtime();
    assert!(r.start_record(BASE).is_err());
    assert!(r.project_record(state, BASE, 0, 0).is_err());
    assert!(r.record_equal(state, state).is_err());
    let x = r.allocate(42.into()).unwrap();
    assert!(
        r.collection(52, &[(x, 0), (state, BASE)], BASE + 1)
            .is_err()
    );
    r.effect_enter(64).unwrap();
    let cell = r
        .collection(52, &[(x, 0), (state, BASE)], BASE + 1)
        .unwrap();
    assert_eq!(r.collection(53, &[(cell, BASE + 1)], 0).unwrap(), x);
    assert!(r.project_record(cell, BASE + 1, 2, 0).is_err());
    let boxed = r.start_record(BASE + 2).unwrap();
    r.record_set(boxed, 0, cell, BASE + 1).unwrap();
    let boxed = r.seal_record(boxed).unwrap();
    assert!(!r.transferable(boxed, BASE + 2).unwrap());
    assert!(r.transferable(state, BASE).unwrap());
    assert!(r.record_equal(boxed, boxed).is_err());
}
#[test]
fn value_handles_and_grants_are_runtime_local() {
    let (mut a, ga) = state_runtime();
    let (mut b, gb) = state_runtime();
    assert_ne!(ga, gb);
    a.effect_enter(64).unwrap();
    b.effect_enter(64).unwrap();
    let x = b.allocate(1.into()).unwrap();
    assert!(b.collection(52, &[(x, 0), (ga, BASE)], BASE + 1).is_err());
    let local = b.collection(52, &[(x, 0), (gb, BASE)], BASE + 1).unwrap();
    assert!(a.collection(53, &[(local, BASE + 1)], 0).is_err());
}
#[test]
fn bytes_keep_full_string_boundary_and_reclaim_storage() {
    let mut r = Runtime::new(Limits::default());
    schema(&mut r, BASE, "Bytes", &[("_storage", 2)], 33, "Bytes");
    r.seal_schemas().unwrap();
    r.enter().unwrap();
    for size in [0, 256, 512 * 1024, 1024 * 1024] {
        r.enter().unwrap();
        let string = r.allocate_string("x".repeat(size)).unwrap();
        let a = r.collection(33, &[(string, 4)], BASE).unwrap();
        let b = r.collection(33, &[(string, 4)], BASE).unwrap();
        assert!(r.record_equal(a, b).unwrap());
        assert!(r.project_record(a, BASE, 0, 2).is_err());
        r.leave(0, 2).unwrap();
        assert_eq!(r.live_values(), 0);
        assert_eq!(r.charged_bytes(), 0);
    }
    r.leave(0, 2).unwrap();
    assert_eq!(r.finish(0, 2).unwrap(), "");
}
#[test]
fn effect_frames_check_nested_upper_bounds() {
    let mut r = Runtime::default();
    r.effect_enter(65).unwrap();
    assert!(r.effect_enter(2).is_err());
    r.effect_enter(1).unwrap();
    assert!(r.effect_enter(64).is_err());
    r.effect_exit().unwrap();
    r.effect_exit().unwrap();
    assert!(r.effect_exit().is_err());
}
