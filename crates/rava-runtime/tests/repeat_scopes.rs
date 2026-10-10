//! Repeat-iteration reclamation and nested allocation-frame transfers.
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
fn one_hundred_thousand_renewals_keep_bounded_storage() {
    let mut r = runtime();
    let ancestor = r.allocate(BigInt::from(1)).unwrap();
    r.enter().unwrap();
    let mut state = r.allocate(BigInt::from(0)).unwrap();
    for _ in 0..100000 {
        let next = r.add(state, ancestor).unwrap();
        let old = state;
        state = r.renew(next, 0).unwrap();
        assert!(r.get(old).is_err());
        assert_eq!(r.live_values(), 2);
        assert_eq!(r.frame_count(), 2);
        assert!(r.charged_bytes() < 300);
    }
    assert_eq!(r.get(state).unwrap().to_string(), "100000");
    r.leave(state, 0).unwrap();
    r.leave(state, 0).unwrap();
    assert_eq!(r.finish(state, 0).unwrap(), "100000\n");
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn renewal_can_borrow_an_ancestor_without_reowning_it() {
    let mut r = runtime();
    let ancestor = r.allocate_string("outer".into()).unwrap();
    r.enter().unwrap();
    let temporary = r.allocate_string("temp".into()).unwrap();
    assert_eq!(r.renew(ancestor, 4).unwrap(), ancestor);
    assert!(r.get_string(temporary).is_err());
    assert_eq!(r.live_values(), 1);
    r.leave(0, 2).unwrap();
    assert_eq!(r.get_string(ancestor).unwrap(), "outer");
    r.leave(ancestor, 4).unwrap();
    assert_eq!(r.finish(ancestor, 4).unwrap(), "outer\n");
}
#[test]
fn direct_scalar_renewals_release_all_owned_handles() {
    let mut r = runtime();
    r.enter().unwrap();
    let temp = r.allocate(BigInt::from(42)).unwrap();
    assert_eq!(r.renew(1, 1).unwrap(), 1);
    assert!(r.get(temp).is_err());
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.frame_count(), 2);
    assert_eq!(r.renew(0, 2).unwrap(), 0);
}
#[test]
fn invalid_renewals_preserve_frame_and_values() {
    let mut r = runtime();
    let state = r.allocate(BigInt::from(42)).unwrap();
    for (value, kind) in [(0, 0), (2, 1), (1, 2), (state, 4), (0, 255)] {
        assert!(r.renew(value, kind).is_err());
        assert_eq!(r.frame_count(), 1);
        assert_eq!(r.live_values(), 1);
        assert_eq!(r.get(state).unwrap().to_string(), "42");
    }
    let mut empty = Runtime::default();
    assert_eq!(empty.renew(0, 2), Err(RuntimeError::MissingFrame));
}
#[test]
fn step_exhaustion_preserves_iteration_state() {
    let mut r = Runtime::new(Limits {
        steps: Some(2),
        ..Limits::default()
    });
    r.enter().unwrap();
    let state = r.allocate(BigInt::from(42)).unwrap();
    assert!(matches!(
        r.renew(state, 0),
        Err(RuntimeError::Limit(rava_runtime::ResourceLimit {
            resource: "execution step",
            ..
        }))
    ));
    assert_eq!(r.get(state).unwrap().to_string(), "42");
    assert_eq!(r.frame_count(), 1);
}
#[test]
fn number_and_string_states_keep_exact_values_after_renewal() {
    let mut r = runtime();
    r.enter().unwrap();
    let number = r
        .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(10)))
        .unwrap();
    let string = r.allocate_string("🙂".into()).unwrap();
    r.renew(number, 3).unwrap();
    assert!(r.get_string(string).is_err());
    assert_eq!(r.get_number(number).unwrap().to_string(), "1/10");
    let text = r.allocate_string("é\0🙂".into()).unwrap();
    r.renew(text, 4).unwrap();
    assert!(r.get_number(number).is_err());
    assert_eq!(r.get_string(text).unwrap(), "é\0🙂");
}
#[test]
fn nested_early_return_promotes_only_the_result() {
    let mut r = runtime();
    let outer = r.allocate_string("outer".into()).unwrap();
    r.enter().unwrap();
    let middle = r.allocate_string("middle".into()).unwrap();
    r.enter().unwrap();
    let result = r.allocate_string("result".into()).unwrap();
    for _ in 0..3 {
        r.leave(result, 4).unwrap();
    }
    assert!(r.get_string(outer).is_err());
    assert!(r.get_string(middle).is_err());
    assert_eq!(r.finish(result, 4).unwrap(), "result\n");
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn tail_transfer_unwinds_multiple_scopes_and_keeps_all_arguments() {
    let mut r = runtime();
    let first = r.allocate(BigInt::from(40)).unwrap();
    r.enter().unwrap();
    let second = r.allocate(BigInt::from(2)).unwrap();
    r.enter().unwrap();
    let temporary = r.allocate_string("temporary".into()).unwrap();
    r.tail_begin().unwrap();
    r.tail_keep(first).unwrap();
    r.tail_keep(second).unwrap();
    for _ in 0..3 {
        r.tail_exit().unwrap();
    }
    assert_eq!(r.frame_count(), 0);
    r.enter().unwrap();
    assert!(r.get_string(temporary).is_err());
    assert_eq!(r.live_values(), 2);
    let answer = r.add(first, second).unwrap();
    r.leave(answer, 0).unwrap();
    assert_eq!(r.finish(answer, 0).unwrap(), "42\n");
    assert_eq!(r.charged_bytes(), 0);
}
