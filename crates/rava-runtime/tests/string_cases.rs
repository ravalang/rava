//! Unicode, ownership, and storage tests for native String values.
use num_bigint::BigInt;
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

#[test]
fn unicode_builder_preserves_scalar_sequence() {
    let mut r = runtime();
    let builder = r.start_string().unwrap();
    let text = "\0\u{7f}\u{80}\u{7ff}\u{800}\u{d7ff}\u{e000}\u{ffff}\u{10000}\u{10ffff}é🙂e\u{301}";
    for ch in text.chars() {
        r.string_push(builder, ch as u32).unwrap();
    }
    assert!(r.get_string(builder).is_err());
    assert!(r.tail_keep(builder).is_err());
    r.seal_string(builder).unwrap();
    assert_eq!(r.get_string(builder).unwrap(), text);
    assert!(r.string_push(builder, 'x' as u32).is_err());
    assert_eq!(r.get_string(builder).unwrap(), text);
    r.leave(builder, 4).unwrap();
    assert_eq!(r.finish(builder, 4).unwrap(), format!("{text}\n"));
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn invalid_scalars_leave_builder_unchanged() {
    let mut r = runtime();
    let value = r.start_string().unwrap();
    r.string_push(value, 'a' as u32).unwrap();
    let charge = r.charged_bytes();
    for invalid in [0xd800, 0xdfff, 0x110000, u32::MAX] {
        assert_eq!(
            r.string_push(value, invalid),
            Err(RuntimeError::InvalidKind)
        );
        assert_eq!(r.charged_bytes(), charge);
    }
    r.seal_string(value).unwrap();
    assert_eq!(r.get_string(value).unwrap(), "a");
}

#[test]
fn unicode_scalar_order_and_exact_sequence_equality() {
    let mut r = runtime();
    for (left, right, expected) in [
        ("\u{e000}", "\u{10000}", -1),
        ("é", "e\u{301}", 1),
        ("a\0", "aa", -1),
        ("", "", 0),
        ("🙂", "🙂", 0),
        ("aa", "a", 1),
    ] {
        let a = r.allocate_string(left.into()).unwrap();
        let b = r.allocate_string(right.into()).unwrap();
        assert_eq!(r.string_compare(a, b).unwrap(), expected);
    }
}

#[test]
fn concatenation_preserves_both_operands_and_nul() {
    let mut r = runtime();
    let left = r.allocate_string("é\0".into()).unwrap();
    let right = r.allocate_string("🙂".into()).unwrap();
    let result = r.concatenate(left, right).unwrap();
    assert_eq!(r.get_string(left).unwrap(), "é\0");
    assert_eq!(r.get_string(right).unwrap(), "🙂");
    assert_eq!(r.get_string(result).unwrap(), "é\0🙂");
    r.leave(result, 4).unwrap();
    assert_eq!(r.live_values(), 1);
    assert_eq!(r.finish(result, 4).unwrap(), "é\0🙂\n");
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn byte_limit_counts_utf8_bytes_and_preserves_inputs() {
    let mut r = runtime();
    let max = "🙂".repeat(1024 * 1024 / 4);
    let value = r.allocate_string(max.clone()).unwrap();
    let empty = r.allocate_string(String::new()).unwrap();
    let extra = r.allocate_string("é".into()).unwrap();
    let same = r.concatenate(value, empty).unwrap();
    assert_eq!(r.get_string(same).unwrap(), &max);
    assert_eq!(
        r.concatenate(value, extra),
        Err(RuntimeError::budget(
            "String bytes",
            1_048_576,
            Some(1_048_578)
        ))
    );
    assert_eq!(
        r.allocate_string(max + "x"),
        Err(RuntimeError::budget(
            "String bytes",
            1_048_576,
            Some(1_048_577)
        ))
    );
    assert_eq!(r.live_values(), 4);
    assert_eq!(r.get_string(value).unwrap().len(), 1024 * 1024);
}

#[test]
fn heap_budget_rejects_push_before_modifying_string() {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 8,
            frames: 2,
            bits: 1024,
            steps: None,
        },
        130,
    );
    r.enter().unwrap();
    let value = r.start_string().unwrap();
    r.string_push(value, 'a' as u32).unwrap();
    assert_eq!(
        r.string_push(value, '🙂' as u32),
        Err(RuntimeError::budget("managed value bytes", 130, Some(138)))
    );
    assert_eq!(r.charged_bytes(), 130);
    r.seal_string(value).unwrap();
    assert_eq!(r.get_string(value).unwrap(), "a");
    r.leave(value, 4).unwrap();
    assert_eq!(r.finish(value, 4).unwrap(), "a\n");
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn builders_remain_in_their_own_frame() {
    let mut r = runtime();
    let value = r.start_string().unwrap();
    r.string_push(value, 'x' as u32).unwrap();
    r.enter().unwrap();
    assert!(r.string_push(value, 'y' as u32).is_err());
    assert!(r.seal_string(value).is_err());
    r.leave(0, 2).unwrap();
    r.seal_string(value).unwrap();
    assert_eq!(r.get_string(value).unwrap(), "x");
}

#[test]
fn string_kind_is_checked_at_each_numeric_interface() {
    let mut r = runtime();
    let string = r.allocate_string("42".into()).unwrap();
    let integer = r.allocate(BigInt::from(42)).unwrap();
    assert!(matches!(r.get(string), Err(RuntimeError::InvalidKind)));
    assert!(matches!(
        r.get_number(string),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(
        r.get_string(integer),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(
        r.as_number(string),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(matches!(
        r.concatenate(integer, string),
        Err(RuntimeError::InvalidKind)
    ));
    assert!(r.leave(string, 0).is_err());
    assert_eq!(r.frame_count(), 1);
}

#[test]
fn string_return_and_tail_transfer_reclaim_frames() {
    let mut r = runtime();
    let ancestor = r.allocate_string("parent".into()).unwrap();
    r.enter().unwrap();
    let mut carried = r.allocate_string("child".into()).unwrap();
    for _ in 0..10000 {
        let next = r.concatenate(ancestor, ancestor).unwrap();
        r.tail_begin().unwrap();
        r.tail_keep(next).unwrap();
        r.tail_keep(ancestor).unwrap();
        r.tail_exit().unwrap();
        assert!(r.get_string(carried).is_err());
        r.enter().unwrap();
        carried = next;
        assert_eq!(r.live_values(), 2);
        assert_eq!(r.frame_count(), 2);
        assert!(r.charged_bytes() < 400);
    }
    r.leave(carried, 4).unwrap();
    r.leave(carried, 4).unwrap();
    assert_eq!(r.finish(carried, 4).unwrap(), "parentparent\n");
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn integer_seal_rejects_a_string_builder() {
    let mut r = runtime();
    let string = r.start_string().unwrap();
    assert!(r.seal_integer(string).is_err());
    r.string_push(string, 'a' as u32).unwrap();
    r.seal_string(string).unwrap();
    assert_eq!(r.get_string(string).unwrap(), "a");
}
