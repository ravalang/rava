//! Runtime storage and frame-transfer regressions for compiled programs.
use num_bigint::BigInt;
use rava_runtime::{Handle, Limits, Runtime, RuntimeError};

fn small() -> Runtime {
    let mut runtime = Runtime::new(Limits {
        values: 16,
        frames: 4,
        bits: 1024,
        steps: None,
    });
    runtime.enter().unwrap();
    runtime
}

#[test]
fn arithmetic_matches_small_integer_oracle_and_preserves_operands() {
    let mut seed = 20260919_u64;
    for _ in 0..4096 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let left = ((seed >> 32) % 2000001) as i128 - 1000000;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let right = ((seed >> 32) % 2000001) as i128 - 1000000;
        let mut runtime = small();
        let a = runtime.allocate(BigInt::from(left)).unwrap();
        let b = runtime.allocate(BigInt::from(right)).unwrap();
        let sum = runtime.add(a, b).unwrap();
        let difference = runtime.subtract(a, b).unwrap();
        let product = runtime.multiply(a, b).unwrap();
        let negated = runtime.negate(a).unwrap();
        assert_eq!(*runtime.get(sum).unwrap(), BigInt::from(left + right));
        assert_eq!(
            *runtime.get(difference).unwrap(),
            BigInt::from(left - right)
        );
        assert_eq!(*runtime.get(product).unwrap(), BigInt::from(left * right));
        assert_eq!(*runtime.get(negated).unwrap(), BigInt::from(-left));
        assert_eq!(*runtime.get(a).unwrap(), BigInt::from(left));
        assert_eq!(*runtime.get(b).unwrap(), BigInt::from(right));
        assert_eq!(
            runtime.compare(a, b).unwrap(),
            if left < right {
                -1
            } else if left > right {
                1
            } else {
                0
            }
        );
        runtime.leave(sum, 0).unwrap();
        assert_eq!(runtime.live_values(), 1);
        assert_eq!(
            runtime.finish(sum, 0).unwrap(),
            format!("{}\n", left + right)
        );
        assert_eq!(runtime.live_values(), 0);
    }
}

#[test]
fn returned_values_survive_nested_frames() {
    let mut r = small();
    let original = r.allocate(BigInt::from(40)).unwrap();
    r.enter().unwrap();
    let extra = r.allocate(BigInt::from(2)).unwrap();
    r.enter().unwrap();
    let result = r.add(original, extra).unwrap();
    let result = r.leave(result, 0).unwrap();
    assert!(r.get(result).is_ok());
    let result = r.leave(result, 0).unwrap();
    assert!(r.get(extra).is_err());
    assert!(r.get(original).is_ok());
    assert_eq!(*r.get(result).unwrap(), BigInt::from(42));
    r.leave(result, 0).unwrap();
    assert!(r.get(original).is_err());
    assert_eq!(r.finish(result, 0).unwrap(), "42\n");
    assert_eq!(r.live_values(), 0);
}

#[test]
fn returned_borrow_stays_with_its_owner() {
    let mut r = small();
    let original = r.allocate(BigInt::from(42)).unwrap();
    for _ in 0..10000 {
        r.enter().unwrap();
        let temporary = r.allocate(BigInt::from(7)).unwrap();
        r.leave(original, 0).unwrap();
        assert_eq!(r.live_values(), 1);
        assert!(r.get(temporary).is_err());
        assert_eq!(*r.get(original).unwrap(), BigInt::from(42));
    }
    r.leave(original, 0).unwrap();
    assert_eq!(r.finish(original, 0).unwrap(), "42\n");
}

#[test]
fn tail_transfer_handles_owned_and_ancestor_values() {
    let mut r = small();
    let ancestor = r.allocate(BigInt::from(7)).unwrap();
    r.enter().unwrap();
    let mut carried = r.allocate(BigInt::from(3)).unwrap();
    for _ in 0..10000 {
        let next = r.add(carried, ancestor).unwrap();
        r.tail_begin().unwrap();
        r.tail_keep(ancestor).unwrap();
        r.tail_keep(next).unwrap();
        r.tail_keep(next).unwrap();
        r.tail_exit().unwrap();
        assert!(r.get(carried).is_err());
        r.enter().unwrap();
        carried = next;
        assert_eq!(r.frame_count(), 2);
        assert_eq!(r.live_values(), 2);
    }
    assert_eq!(*r.get(carried).unwrap(), BigInt::from(70003));
    r.leave(carried, 0).unwrap();
    r.leave(carried, 0).unwrap();
    assert_eq!(r.finish(carried, 0).unwrap(), "70003\n");
}

#[test]
fn recycled_slots_reject_every_stale_generation() {
    let mut r = small();
    let mut stale: Vec<Handle> = Vec::new();
    for n in 0..2048 {
        let value = r.allocate(BigInt::from(n)).unwrap();
        assert!(
            stale
                .iter()
                .all(|old| *old != value && r.get(*old).is_err())
        );
        stale.push(value);
        r.leave(0, 2).unwrap();
        r.enter().unwrap();
    }
    assert_eq!(r.live_values(), 0);
    r.leave(0, 2).unwrap();
    assert_eq!(r.finish(0, 2).unwrap(), "");
}

#[test]
fn failed_allocations_preserve_live_values() {
    let mut r = Runtime::new(Limits {
        values: 1,
        frames: 1,
        bits: 8,
        steps: None,
    });
    r.enter().unwrap();
    let saved = r.allocate(BigInt::from(255)).unwrap();
    assert_eq!(
        r.allocate(BigInt::from(1)),
        Err(RuntimeError::budget("live managed values", 1, Some(2)))
    );
    assert_eq!(
        r.allocate(BigInt::from(256)),
        Err(RuntimeError::budget("integer bit length", 8, Some(9)))
    );
    assert_eq!(*r.get(saved).unwrap(), BigInt::from(255));
    assert_eq!(r.live_values(), 1);
    r.leave(saved, 0).unwrap();
    assert_eq!(r.finish(saved, 0).unwrap(), "255\n");
}

#[test]
fn rejected_result_kind_preserves_allocation_frame() {
    let mut r = small();
    let saved = r.allocate(BigInt::from(42)).unwrap();
    for (value, kind) in [(2, 1), (1, 2), (saved, 3), (0, u32::MAX)] {
        assert_eq!(r.leave(value, kind), Err(RuntimeError::InvalidKind));
        assert_eq!(r.frame_count(), 1);
        assert_eq!(*r.get(saved).unwrap(), BigInt::from(42));
    }
    r.leave(saved, 0).unwrap();
    assert_eq!(r.finish(saved, 0).unwrap(), "42\n");
}

#[test]
fn arbitrary_handle_values_are_checked() {
    let mut r = small();
    for handle in [0, 1, u64::MAX, 1 << 32, 0xffff_ffff] {
        assert!(r.get(handle).is_err());
        assert!(r.negate(handle).is_err());
        assert!(r.tail_keep(handle).is_err());
    }
    assert_eq!(r.live_values(), 0);
}

#[test]
fn bit_boundaries_cover_sign_zero_and_multiplication() {
    for bits in 1..32 {
        let mut r = Runtime::new(Limits {
            values: 16,
            frames: 1,
            bits,
            steps: None,
        });
        r.enter().unwrap();
        let largest = (1_i128 << bits) - 1;
        let a = r.allocate(BigInt::from(largest)).unwrap();
        let z = r.allocate(BigInt::from(0)).unwrap();
        let one = r.allocate(BigInt::from(1)).unwrap();
        let negative = r.negate(a).unwrap();
        let copy = r.multiply(a, one).unwrap();
        let zero = r.multiply(a, z).unwrap();
        assert_eq!(*r.get(copy).unwrap(), BigInt::from(largest));
        assert_eq!(*r.get(negative).unwrap(), BigInt::from(-largest));
        assert_eq!(*r.get(zero).unwrap(), BigInt::from(0));
        assert!(matches!(
            r.add(a, one),
            Err(RuntimeError::Limit(rava_runtime::ResourceLimit {
                resource: "integer bit length",
                ..
            }))
        ));
    }
}

#[test]
fn finish_requires_settled_frames() {
    let mut r = small();
    let value = r.allocate(BigInt::from(42)).unwrap();
    assert!(r.finish(value, 0).is_err());
    assert_eq!(r.frame_count(), 1);
    r.leave(value, 0).unwrap();
    assert_eq!(r.finish(value, 0).unwrap(), "42\n");
    assert!(r.finish(value, 0).is_err());
}
