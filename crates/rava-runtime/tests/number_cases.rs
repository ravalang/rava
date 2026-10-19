//! Independent exact-rational and ownership checks for native Number values.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_runtime::{Limits, Runtime, RuntimeError};

fn runtime() -> Runtime {
    let mut r = Runtime::new(Limits {
        values: 32,
        frames: 4,
        bits: 1024,
        steps: None,
    });
    r.enter().unwrap();
    r
}
fn rational(numerator: i128, denominator: i128) -> BigRational {
    BigRational::new(BigInt::from(numerator), BigInt::from(denominator))
}
fn reduced(numerator: i128, denominator: i128) -> (i128, i128) {
    let (mut a, mut b) = (numerator.abs(), denominator.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (numerator / a, denominator / a)
}
fn check(value: &BigRational, numerator: i128, denominator: i128) {
    let (n, d) = reduced(numerator, denominator);
    assert_eq!(*value.numer(), BigInt::from(n));
    assert_eq!(*value.denom(), BigInt::from(d));
}

#[test]
fn exact_number_operations_match_cross_product_oracle() {
    let mut seed = 20260919_u64;
    for _ in 0..4096 {
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as i128
        };
        let (a, b, c, d) = (
            next() % 2001 - 1000,
            next() % 1000 + 1,
            next() % 2001 - 1000,
            next() % 1000 + 1,
        );
        let mut r = runtime();
        let left = r.allocate_number(rational(a, b)).unwrap();
        let right = r.allocate_number(rational(c, d)).unwrap();
        let sum = r.number_add(left, right).unwrap();
        let difference = r.number_subtract(left, right).unwrap();
        let product = r.number_multiply(left, right).unwrap();
        let negative = r.number_negate(left).unwrap();
        check(r.get_number(sum).unwrap(), a * d + c * b, b * d);
        check(r.get_number(difference).unwrap(), a * d - c * b, b * d);
        check(r.get_number(product).unwrap(), a * c, b * d);
        check(r.get_number(negative).unwrap(), -a, b);
        check(r.get_number(left).unwrap(), a, b);
        check(r.get_number(right).unwrap(), c, d);
        assert_eq!(
            r.number_compare(left, right).unwrap(),
            if a * d < c * b {
                -1
            } else if a * d > c * b {
                1
            } else {
                0
            }
        );
        r.leave(sum, 3).unwrap();
        assert_eq!(r.live_values(), 1);
        let (n, d) = reduced(a * d + c * b, b * d);
        assert_eq!(r.finish(sum, 3).unwrap(), format!("{}\n", shown(n, d)));
        assert_eq!(r.live_values(), 0);
        assert_eq!(r.charged_bytes(), 0);
    }
}

#[test]
fn numeric_handle_kinds_remain_distinct() {
    let mut r = runtime();
    let integer = r.allocate(BigInt::from(42)).unwrap();
    let number = r.as_number(integer).unwrap();
    assert!(matches!(r.get(number), Err(RuntimeError::InvalidKind)));
    assert!(matches!(
        r.get_number(integer),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(
        r.as_number(number),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(
        r.add(integer, number),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(
        r.number_add(number, integer),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(r.leave(number, 0), Err(RuntimeError::InvalidKind)));
    assert_eq!(r.frame_count(), 1);
    check(r.get_number(number).unwrap(), 42, 1);
    r.leave(number, 3).unwrap();
    assert_eq!(r.finish(number, 3).unwrap(), "42\n");
}

#[test]
fn number_return_preserves_parent_values_and_reclaims_temporaries() {
    let mut r = runtime();
    let parent = r.allocate_number(rational(1, 10)).unwrap();
    r.enter().unwrap();
    let child = r.allocate_number(rational(1, 5)).unwrap();
    let result = r.number_add(parent, child).unwrap();
    r.leave(result, 3).unwrap();
    assert!(r.get_number(child).is_err());
    assert!(r.get_number(parent).is_ok());
    assert_eq!(r.live_values(), 2);
    check(r.get_number(result).unwrap(), 3, 10);
    r.leave(result, 3).unwrap();
    assert!(r.get_number(parent).is_err());
    assert_eq!(r.finish(result, 3).unwrap(), "0.3\n");
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn repeated_number_tail_transfer_keeps_storage_bounded() {
    let mut r = runtime();
    let mut total = r.allocate_number(rational(0, 1)).unwrap();
    for _ in 0..10000 {
        let tenth = r.allocate_number(rational(1, 10)).unwrap();
        let next = r.number_add(total, tenth).unwrap();
        r.tail_begin().unwrap();
        r.tail_keep(next).unwrap();
        r.tail_exit().unwrap();
        assert!(r.get_number(total).is_err());
        assert!(r.get_number(tenth).is_err());
        r.enter().unwrap();
        total = next;
        assert_eq!(r.frame_count(), 1);
        assert_eq!(r.live_values(), 1);
        assert!(r.charged_bytes() < 160);
    }
    r.leave(total, 3).unwrap();
    assert_eq!(r.finish(total, 3).unwrap(), "1000\n");
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn number_bit_and_heap_limits_preserve_previous_values() {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 16,
            frames: 1,
            bits: 8,
            steps: None,
        },
        260,
    );
    r.enter().unwrap();
    let half = r.allocate_number(rational(1, 2)).unwrap();
    let other = r.allocate_number(rational(3, 4)).unwrap();
    assert_eq!(
        r.number_add(half, other),
        Err(RuntimeError::budget("managed value bytes", 260, Some(390)))
    );
    check(r.get_number(half).unwrap(), 1, 2);
    check(r.get_number(other).unwrap(), 3, 4);
    assert_eq!(r.charged_bytes(), 260);
    r.leave(half, 3).unwrap();
    assert_eq!(r.charged_bytes(), 130);
    assert_eq!(r.finish(half, 3).unwrap(), "0.5\n");
    assert_eq!(r.charged_bytes(), 0);
    let mut r = runtime();
    let value = r.allocate_number(rational(255, 256)).unwrap();
    check(r.get_number(value).unwrap(), 255, 256);
    let mut limited = Runtime::new(Limits {
        values: 16,
        frames: 1,
        bits: 8,
        steps: None,
    });
    limited.enter().unwrap();
    assert!(matches!(
        limited.allocate_number(rational(255, 256)),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!(limited.live_values(), 0);
}

#[test]
fn reduction_precedes_stored_number_limits() {
    let mut r = Runtime::new(Limits {
        values: 16,
        frames: 1,
        bits: 8,
        steps: None,
    });
    r.enter().unwrap();
    let raw = BigRational::new_raw(BigInt::from(2560), BigInt::from(5120));
    let half = r.allocate_number(raw).unwrap();
    check(r.get_number(half).unwrap(), 1, 2);
    for denominator in [0, -1] {
        let raw = BigRational::new_raw(BigInt::from(1), BigInt::from(denominator));
        assert_eq!(r.allocate_number(raw), Err(RuntimeError::InvalidKind));
    }
    let zero = r.allocate(BigInt::from(0)).unwrap();
    let one = r.allocate(BigInt::from(1)).unwrap();
    assert_eq!(r.number_new(one, zero), Err(RuntimeError::InvalidKind));
    assert_eq!(r.live_values(), 3);
}

#[test]
fn literal_builders_require_sealing_before_number_construction() {
    let mut r = runtime();
    let numerator = r.start_integer().unwrap();
    let denominator = r.start_integer().unwrap();
    r.digit(numerator, 10, 1).unwrap();
    r.digit(denominator, 10, 2).unwrap();
    assert!(r.number_new(numerator, denominator).is_err());
    assert!(r.as_number(numerator).is_err());
    assert!(r.tail_keep(numerator).is_err());
    r.seal_integer(numerator).unwrap();
    r.seal_integer(denominator).unwrap();
    let half = r.number_new(numerator, denominator).unwrap();
    check(r.get_number(half).unwrap(), 1, 2);
    assert!(r.digit(numerator, 10, 9).is_err());
    assert_eq!(*r.get(numerator).unwrap(), BigInt::from(1));
}

/// How Rava shows the reduced fraction `n/d`: its exact decimal when some power of ten is a
/// multiple of `d`, otherwise the fraction. Found by searching powers of ten, independently of the
/// runtime's factoring.
fn shown(n: i128, d: i128) -> String {
    for places in 0..=30u32 {
        let scale = 10i128.pow(places);
        if scale % d == 0 {
            let digits = (n.abs() * (scale / d)).to_string();
            let sign = if n < 0 { "-" } else { "" };
            if places == 0 {
                return format!("{sign}{digits}");
            }
            let digits = format!("{digits:0>width$}", width = places as usize + 1);
            let point = digits.len() - places as usize;
            return format!("{sign}{}.{}", &digits[..point], &digits[point..]);
        }
    }
    format!("{n}/{d}")
}
