//! Repeat allocation-frame renewal, value retention and failure recovery.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_runtime::{Limits, Runtime, RuntimeError};

fn runtime() -> Runtime {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 16,
            frames: 4,
            bits: 1024,
            steps: None,
        },
        4096,
    );
    r.enter().unwrap();
    r
}

#[test]
fn numeric_iteration_reclaims_old_state_and_preserves_outer_values() {
    let mut r = runtime();
    let ancestor = r.allocate_string("outer".into()).unwrap();
    r.enter().unwrap();
    let mut state = r.allocate(BigInt::from(0)).unwrap();
    for n in 1..=10000 {
        let one = r.allocate(BigInt::from(1)).unwrap();
        let next = r.add(state, one).unwrap();
        let garbage = r.allocate_string(format!("iteration {n}")).unwrap();
        r.renew(next, 0).unwrap();
        assert!(r.get(state).is_err());
        assert!(r.get(one).is_err());
        assert!(r.get_string(garbage).is_err());
        assert_eq!(r.get_string(ancestor).unwrap(), "outer");
        assert_eq!(r.live_values(), 2);
        assert_eq!(r.frame_count(), 2);
        assert_eq!(*r.get(next).unwrap(), BigInt::from(n));
        state = next;
    }
    r.leave(state, 0).unwrap();
    r.leave(state, 0).unwrap();
    assert_eq!(r.finish(state, 0).unwrap(), "10000\n");
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn exact_number_iteration_releases_temporary_fractions() {
    let mut r = runtime();
    r.enter().unwrap();
    let mut state = r
        .allocate_number(BigRational::from_integer(BigInt::from(0)))
        .unwrap();
    for _ in 0..10000 {
        let tenth = r
            .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(10)))
            .unwrap();
        let next = r.number_add(state, tenth).unwrap();
        r.renew(next, 3).unwrap();
        assert!(r.get_number(state).is_err());
        assert!(r.get_number(tenth).is_err());
        assert_eq!(r.live_values(), 1);
        assert_eq!(r.frame_count(), 2);
        state = next;
    }
    r.leave(state, 3).unwrap();
    r.leave(state, 3).unwrap();
    assert_eq!(r.finish(state, 3).unwrap(), "1000\n");
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn string_iteration_preserves_only_the_new_result() {
    let mut r = runtime();
    let borrowed = r.allocate_string("a".into()).unwrap();
    r.enter().unwrap();
    let mut current = r.allocate_string("old".into()).unwrap();
    for _ in 0..10000 {
        let next = r.concatenate(borrowed, borrowed).unwrap();
        r.renew(next, 4).unwrap();
        assert!(r.get_string(current).is_err());
        assert_eq!(r.get_string(next).unwrap(), "aa");
        assert_eq!(r.get_string(borrowed).unwrap(), "a");
        assert_eq!(r.live_values(), 2);
        current = next;
    }
    r.leave(current, 4).unwrap();
    r.leave(current, 4).unwrap();
    assert_eq!(r.finish(current, 4).unwrap(), "aa\n");
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn renewal_can_borrow_an_ancestor_without_transferring_its_owner() {
    let mut r = runtime();
    let ancestor = r.allocate(BigInt::from(42)).unwrap();
    r.enter().unwrap();
    for _ in 0..2048 {
        let garbage = r.allocate(BigInt::from(1)).unwrap();
        assert_eq!(r.renew(ancestor, 0).unwrap(), ancestor);
        assert!(r.get(garbage).is_err());
        assert_eq!(r.live_values(), 1);
        assert_eq!(*r.get(ancestor).unwrap(), BigInt::from(42));
    }
    r.leave(0, 2).unwrap();
    assert_eq!(r.live_values(), 1);
    r.leave(ancestor, 0).unwrap();
    assert_eq!(r.finish(ancestor, 0).unwrap(), "42\n");
}
#[test]
fn boolean_and_unit_states_release_all_iteration_owned_values() {
    for (value, kind) in [(0, 1), (1, 1), (0, 2)] {
        let mut r = runtime();
        r.enter().unwrap();
        let integer = r.allocate(BigInt::from(1)).unwrap();
        let text = r.allocate_string("unused".into()).unwrap();
        assert_eq!(r.renew(value, kind).unwrap(), value);
        assert_eq!(r.live_values(), 0);
        assert_eq!(r.charged_bytes(), 0);
        assert!(r.get(integer).is_err());
        assert!(r.get_string(text).is_err());
        assert_eq!(r.frame_count(), 2);
    }
}
#[test]
fn failed_renewal_does_not_reclaim_live_values() {
    let mut r = runtime();
    let integer = r.allocate(BigInt::from(42)).unwrap();
    let text = r.allocate_string("saved".into()).unwrap();
    let charge = r.charged_bytes();
    for (value, kind) in [(integer, 3), (text, 0), (2, 1), (1, 2), (0, 255)] {
        assert!(r.renew(value, kind).is_err());
        assert_eq!(r.charged_bytes(), charge);
        assert_eq!(r.live_values(), 2);
        assert_eq!(*r.get(integer).unwrap(), BigInt::from(42));
        assert_eq!(r.get_string(text).unwrap(), "saved");
    }
    let stale = r.allocate(BigInt::from(7)).unwrap();
    r.renew(integer, 0).unwrap();
    assert_eq!(r.renew(stale, 0), Err(RuntimeError::InvalidHandle));
    assert_eq!(*r.get(integer).unwrap(), BigInt::from(42));
}
#[test]
fn step_exhaustion_precedes_renewal_mutation() {
    let mut r = Runtime::new(Limits {
        values: 16,
        frames: 4,
        bits: 1024,
        steps: Some(3),
    });
    r.enter().unwrap();
    let value = r.allocate(BigInt::from(42)).unwrap();
    r.enter().unwrap();
    let charged = r.charged_bytes();
    assert_eq!(
        r.renew(value, 0),
        Err(RuntimeError::budget("execution step", 3, Some(4)))
    );
    assert_eq!(r.frame_count(), 2);
    assert_eq!(r.live_values(), 1);
    assert_eq!(r.charged_bytes(), charged);
    r.leave(value, 0).unwrap();
    r.leave(value, 0).unwrap();
    assert_eq!(r.finish(value, 0).unwrap(), "42\n");
}
#[test]
fn renewal_checks_sealed_values_and_frame_presence() {
    let mut r = runtime();
    let builder = r.start_string().unwrap();
    r.string_push(builder, 'a' as u32).unwrap();
    assert!(r.renew(builder, 4).is_err());
    assert_eq!(r.live_values(), 1);
    r.seal_string(builder).unwrap();
    r.renew(builder, 4).unwrap();
    assert_eq!(r.get_string(builder).unwrap(), "a");
    let mut empty = Runtime::default();
    assert_eq!(empty.renew(0, 2), Err(RuntimeError::MissingFrame));
}
#[test]
fn nested_iteration_frames_retain_outer_current_state() {
    let mut r = runtime();
    r.enter().unwrap();
    let outer = r.allocate_string("outer".into()).unwrap();
    r.enter().unwrap();
    let mut inner = r.allocate(BigInt::from(0)).unwrap();
    for n in 0..2048 {
        let next = r.allocate(BigInt::from(n)).unwrap();
        r.renew(next, 0).unwrap();
        assert!(r.get(inner).is_err());
        assert_eq!(r.get_string(outer).unwrap(), "outer");
        inner = next;
    }
    r.leave(inner, 0).unwrap();
    assert_eq!(r.live_values(), 2);
    r.renew(outer, 4).unwrap();
    assert!(r.get(inner).is_err());
    r.leave(outer, 4).unwrap();
    r.leave(outer, 4).unwrap();
    assert_eq!(r.finish(outer, 4).unwrap(), "outer\n");
}
