//! Independent variant schemas, active payloads and mixed-graph lifetimes.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE, Runtime, RuntimeError, VARIANT_KIND_BASE,
};
const V: u32 = VARIANT_KIND_BASE;
const R: u32 = RECORD_KIND_BASE;
fn schema(runtime: &mut Runtime, kind: u32, name: &str, cases: &[(&str, u32)]) {
    runtime.variant_schema_begin(kind, cases.len()).unwrap();
    for c in name.chars() {
        runtime.variant_schema_name(kind, None, c as u32).unwrap();
    }
    for (i, (name, ty)) in cases.iter().enumerate() {
        runtime.variant_schema_case(kind, i, *ty).unwrap();
        for c in name.chars() {
            runtime
                .variant_schema_name(kind, Some(i), c as u32)
                .unwrap();
        }
    }
}
fn record_schema(runtime: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)]) {
    runtime.schema_begin(kind, fields.len()).unwrap();
    for c in name.chars() {
        runtime.schema_name(kind, None, c as u32).unwrap();
    }
    for (i, (name, ty)) in fields.iter().enumerate() {
        runtime.schema_field(kind, i, *ty).unwrap();
        for c in name.chars() {
            runtime.schema_name(kind, Some(i), c as u32).unwrap();
        }
    }
}
fn setup() -> Runtime {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 64,
            frames: 8,
            bits: 1024,
            steps: None,
        },
        16384,
    );
    record_schema(&mut r, R, "Pair", &[("left", V), ("right", V)]);
    schema(
        &mut r,
        V,
        "Choice",
        &[
            ("Empty", NO_PAYLOAD),
            ("Count", 0),
            ("Label", 4),
            ("Branch", R),
            ("Nested", V),
        ],
    );
    r.enter().unwrap();
    r
}
fn count(r: &mut Runtime, n: i64) -> Handle {
    let value = r.allocate(BigInt::from(n)).unwrap();
    r.new_variant(V, 1, value, 0).unwrap()
}
fn read_count(r: &mut Runtime, value: Handle) -> i64 {
    let payload = r.variant_payload(value, V, 1, 0).unwrap();
    r.get(payload).unwrap().to_string().parse().unwrap()
}
fn pair(r: &mut Runtime, a: Handle, b: Handle) -> Handle {
    let record = r.start_record(R).unwrap();
    r.record_set(record, 0, a, V).unwrap();
    r.record_set(record, 1, b, V).unwrap();
    r.seal_record(record).unwrap()
}
#[test]
fn incomplete_schemas_can_be_completed_after_validation_failure() {
    let mut r = Runtime::default();
    r.variant_schema_begin(V, 1).unwrap();
    assert!(r.enter().is_err());
    assert_eq!(r.frame_count(), 0);
    for c in "Ready".chars() {
        r.variant_schema_name(V, None, c as u32).unwrap();
    }
    for c in "Done".chars() {
        r.variant_schema_name(V, Some(0), c as u32).unwrap();
    }
    assert!(r.enter().is_err());
    r.variant_schema_case(V, 0, NO_PAYLOAD).unwrap();
    r.enter().unwrap();
    let value = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    r.leave(value, V).unwrap();
    assert_eq!(r.finish(value, V).unwrap(), "Ready.Done\n");
}
#[test]
fn variants_freeze_with_the_record_schema_table() {
    let mut r = setup();
    assert!(r.variant_schema_begin(V + 1, 1).is_err());
    assert!(r.variant_schema_name(V, None, 'X' as u32).is_err());
    assert!(r.variant_schema_case(V, 0, 0).is_err());
    assert!(r.schema_begin(R + 1, 1).is_err());
    r.leave(0, 2).unwrap();
    assert!(r.variant_schema_begin(V + 1, 1).is_err());
    assert_eq!(r.finish(0, 2).unwrap(), "");
}
#[test]
fn schema_indices_dimensions_and_kind_errors_preserve_state() {
    let mut r = Runtime::default();
    for (kind, n) in [(V + 1, 1), (V, 0), (V, 129), (u32::MAX, 1)] {
        assert!(r.variant_schema_begin(kind, n).is_err());
    }
    r.variant_schema_begin(V, 1).unwrap();
    for c in "Choice".chars() {
        r.variant_schema_name(V, None, c as u32).unwrap();
    }
    assert!(r.variant_schema_name(V, None, 0xd800).is_err());
    assert!(r.variant_schema_name(V, Some(1), 'C' as u32).is_err());
    for c in "Empty".chars() {
        r.variant_schema_name(V, Some(0), c as u32).unwrap();
    }
    assert!(r.variant_schema_case(V, 0, 255).is_err());
    assert!(r.variant_schema_case(V, 1, 0).is_err());
    r.variant_schema_case(V, 0, NO_PAYLOAD).unwrap();
    assert!(r.variant_schema_case(V, 0, 0).is_err());
    r.enter().unwrap();
    assert!(r.new_variant(V, 0, 0, NO_PAYLOAD).is_ok());
}
#[test]
fn schema_collisions_and_missing_payload_types_are_rejected() {
    let mut r = Runtime::default();
    schema(&mut r, V, "Duplicate", &[("One", NO_PAYLOAD)]);
    schema(&mut r, V + 1, "Duplicate", &[("Two", NO_PAYLOAD)]);
    assert!(r.enter().is_err());
    let mut r = Runtime::default();
    schema(&mut r, V, "Choice", &[("Same", NO_PAYLOAD), ("Same", 0)]);
    assert!(r.enter().is_err());
    let mut r = Runtime::default();
    schema(&mut r, V, "Choice", &[("Child", V + 1)]);
    assert!(r.enter().is_err());
    let mut r = Runtime::default();
    record_schema(&mut r, R, "Clash", &[("value", 0)]);
    schema(&mut r, V, "Clash", &[("One", NO_PAYLOAD)]);
    assert!(r.enter().is_err());
}
#[test]
fn invalid_construction_keeps_the_existing_values_and_charge() {
    let mut r = setup();
    let n = r.allocate(BigInt::from(42)).unwrap();
    let text = r.allocate_string("saved".into()).unwrap();
    let before = (r.live_values(), r.charged_bytes());
    for (kind, case, value, payload) in [
        (V, 99, n, 0),
        (V + 1, 1, n, 0),
        (V, 1, n, 4),
        (V, 1, text, 0),
        (V, 1, u64::MAX, 0),
        (V, 0, n, NO_PAYLOAD),
        (V, 0, 0, 0),
        (V, 1, 0, NO_PAYLOAD),
    ] {
        assert!(r.new_variant(kind, case, value, payload).is_err());
        assert_eq!((r.live_values(), r.charged_bytes()), before);
        assert_eq!(r.get(n).unwrap(), &BigInt::from(42));
        assert_eq!(r.get_string(text).unwrap(), "saved");
    }
    let good = r.new_variant(V, 1, n, 0).unwrap();
    assert_eq!(read_count(&mut r, good), 42);
}
#[test]
fn active_case_and_nominal_kind_are_checked_on_every_payload_access() {
    let mut r = setup();
    let value = count(&mut r, 42);
    for (kind, case, payload) in [
        (V, 0, NO_PAYLOAD),
        (V, 2, 4),
        (V, 1, 4),
        (V, 3, R),
        (V + 1, 1, 0),
        (V, usize::MAX, 0),
    ] {
        assert!(r.variant_payload(value, kind, case, payload).is_err());
    }
    assert!(r.is_variant_case(value, V, 1).unwrap());
    assert!(!r.is_variant_case(value, V, 0).unwrap());
    assert!(r.is_variant_case(value, V, 99).is_err());
    assert_eq!(read_count(&mut r, value), 42);
}
#[test]
fn unit_and_bool_payloads_are_values_and_nullary_has_no_payload() {
    let mut r = Runtime::default();
    schema(
        &mut r,
        V,
        "Signal",
        &[("Empty", NO_PAYLOAD), ("UnitValue", 2), ("Flag", 1)],
    );
    r.enter().unwrap();
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let unit = r.new_variant(V, 1, 0, 2).unwrap();
    let flag = r.new_variant(V, 2, 1, 1).unwrap();
    assert!(!r.record_equal(empty, unit).unwrap());
    assert_eq!(r.variant_payload(unit, V, 1, 2).unwrap(), 0);
    assert_eq!(r.variant_payload(flag, V, 2, 1).unwrap(), 1);
    assert!(r.variant_payload(empty, V, 0, NO_PAYLOAD).is_err());
    assert!(r.new_variant(V, 2, 2, 1).is_err());
    assert!(r.new_variant(V, 1, 1, 2).is_err());
    r.renew(flag, V).unwrap();
    assert_eq!(r.live_values(), 1);
    r.leave(flag, V).unwrap();
    assert_eq!(r.finish(flag, V).unwrap(), "Signal.Flag(true)\n");
}
#[test]
fn unfinished_scalar_and_record_builders_cannot_be_payloads() {
    let mut r = setup();
    let n = r.start_integer().unwrap();
    assert!(r.new_variant(V, 1, n, 0).is_err());
    r.seal_integer(n).unwrap();
    assert!(r.new_variant(V, 1, n, 0).is_ok());
    let record = r.start_record(R).unwrap();
    assert!(r.new_variant(V, 3, record, R).is_err());
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    r.record_set(record, 0, empty, V).unwrap();
    r.record_set(record, 1, empty, V).unwrap();
    r.seal_record(record).unwrap();
    assert!(r.new_variant(V, 3, record, R).is_ok());
}
#[test]
fn returning_a_variant_retains_shared_record_and_variant_descendants() {
    let mut r = setup();
    r.enter().unwrap();
    let child = count(&mut r, 42);
    let pair = pair(&mut r, child, child);
    let root = r.new_variant(V, 3, pair, R).unwrap();
    let garbage = count(&mut r, 99);
    r.leave(root, V).unwrap();
    assert!(r.variant_kind(garbage).is_err());
    assert_eq!(r.live_values(), 4);
    assert_eq!(read_count(&mut r, child), 42);
    r.leave(root, V).unwrap();
    assert_eq!(
        r.finish(root, V).unwrap(),
        "Choice.Branch(Pair { left: Choice.Count(42), right: Choice.Count(42) })\n"
    );
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn returning_a_payload_reclaims_its_variant_wrapper() {
    let mut r = setup();
    r.enter().unwrap();
    let child = count(&mut r, 42);
    let parent = r.new_variant(V, 4, child, V).unwrap();
    let extracted = r.variant_payload(parent, V, 4, V).unwrap();
    r.leave(extracted, V).unwrap();
    assert!(r.variant_kind(parent).is_err());
    assert_eq!(read_count(&mut r, child), 42);
    assert_eq!(r.live_values(), 2);
    r.leave(child, V).unwrap();
    assert_eq!(r.finish(child, V).unwrap(), "Choice.Count(42)\n");
}
#[test]
fn choosing_a_nullary_state_reclaims_previous_payload_graphs() {
    let mut r = setup();
    let previous = count(&mut r, 42);
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    r.renew(empty, V).unwrap();
    assert!(r.variant_kind(previous).is_err());
    assert_eq!(r.live_values(), 1);
    r.leave(empty, V).unwrap();
    assert_eq!(r.finish(empty, V).unwrap(), "Choice.Empty\n");
}
#[test]
fn state_can_change_cases_for_ten_thousand_bounded_iterations() {
    let mut r = setup();
    let mut previous = None;
    for i in 0..10000 {
        let current = match i % 3 {
            0 => r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap(),
            1 => count(&mut r, 42),
            _ => {
                let text = r.allocate_string("ação🙂".into()).unwrap();
                r.new_variant(V, 2, text, 4).unwrap()
            }
        };
        r.renew(current, V).unwrap();
        if let Some(old) = previous {
            assert!(r.variant_kind(old).is_err());
        }
        assert!(r.live_values() <= 2);
        assert_eq!(r.frame_count(), 1);
        previous = Some(current);
    }
    let last = previous.unwrap();
    r.leave(last, V).unwrap();
    assert_eq!(r.finish(last, V).unwrap(), "Choice.Empty\n");
    assert_eq!(r.live_values(), 0);
}
#[test]
fn tail_transfer_preserves_a_mixed_graph_through_nested_scopes() {
    let mut r = setup();
    let child = count(&mut r, 42);
    r.enter().unwrap();
    let pair = pair(&mut r, child, child);
    r.enter().unwrap();
    let root = r.new_variant(V, 3, pair, R).unwrap();
    r.tail_begin().unwrap();
    r.tail_keep(root).unwrap();
    r.tail_keep(child).unwrap();
    for _ in 0..3 {
        r.tail_exit().unwrap();
    }
    r.enter().unwrap();
    assert_eq!(read_count(&mut r, child), 42);
    let retained = r.variant_payload(root, V, 3, R).unwrap();
    assert_eq!(retained, pair);
    r.leave(child, V).unwrap();
    assert_eq!(r.finish(child, V).unwrap(), "Choice.Count(42)\n");
}
#[test]
fn scalar_payload_equality_uses_exact_values() {
    let mut r = Runtime::default();
    schema(&mut r, V, "Value", &[("Number", 3), ("Text", 4)]);
    r.enter().unwrap();
    let half = r
        .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(2)))
        .unwrap();
    let other = r
        .allocate_number(BigRational::new(BigInt::from(50), BigInt::from(100)))
        .unwrap();
    let first = r.new_variant(V, 0, half, 3).unwrap();
    let second = r.new_variant(V, 0, other, 3).unwrap();
    assert!(r.record_equal(first, second).unwrap());
    let text = r.allocate_string("é".into()).unwrap();
    let decomposed = r.allocate_string("e\u{301}".into()).unwrap();
    let a = r.new_variant(V, 1, text, 4).unwrap();
    let b = r.new_variant(V, 1, decomposed, 4).unwrap();
    assert!(!r.record_equal(a, b).unwrap());
    assert!(!r.record_equal(first, a).unwrap());
}
#[test]
fn nullary_order_follows_case_indices_and_checks_type() {
    let mut r = Runtime::default();
    schema(
        &mut r,
        V,
        "Color",
        &[
            ("Red", NO_PAYLOAD),
            ("Green", NO_PAYLOAD),
            ("Blue", NO_PAYLOAD),
        ],
    );
    schema(&mut r, V + 1, "Other", &[("Red", NO_PAYLOAD)]);
    r.enter().unwrap();
    let red = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let blue = r.new_variant(V, 2, 0, NO_PAYLOAD).unwrap();
    let other = r.new_variant(V + 1, 0, 0, NO_PAYLOAD).unwrap();
    assert_eq!(r.variant_compare(red, blue).unwrap(), -1);
    assert_eq!(r.variant_compare(blue, red).unwrap(), 1);
    assert_eq!(r.variant_compare(red, red).unwrap(), 0);
    assert!(r.variant_compare(red, other).is_err());
    assert!(r.record_equal(red, other).is_err());
    let mut r = setup();
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    assert!(r.variant_compare(empty, empty).is_err());
}
#[test]
fn equality_and_retention_share_work_for_repeated_paths() {
    let mut r = Runtime::default();
    record_schema(&mut r, R, "Pair", &[("left", V), ("right", V)]);
    schema(&mut r, V, "Tree", &[("Leaf", 0), ("Branch", R)]);
    r.enter().unwrap();
    let mut roots = Vec::new();
    for _ in 0..2 {
        let n = r.allocate(BigInt::from(42)).unwrap();
        let mut root = r.new_variant(V, 0, n, 0).unwrap();
        for _ in 0..40 {
            let p = pair(&mut r, root, root);
            root = r.new_variant(V, 1, p, R).unwrap();
        }
        roots.push(root);
    }
    assert_eq!(r.live_values(), 164);
    assert!(r.record_equal(roots[0], roots[1]).unwrap());
    r.leave(roots[0], V).unwrap();
    assert_eq!(r.live_values(), 82);
    assert!(r.finish(roots[0], V).is_err());
    assert_eq!(r.variant_kind(roots[0]).unwrap(), V);
}
#[test]
fn deep_recursive_payloads_use_iterative_traversals() {
    let mut r = Runtime::default();
    schema(&mut r, V, "Chain", &[("End", NO_PAYLOAD), ("Next", V)]);
    r.enter().unwrap();
    let mut roots = Vec::new();
    for _ in 0..2 {
        let mut root = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
        for _ in 0..2000 {
            root = r.new_variant(V, 1, root, V).unwrap();
        }
        roots.push(root);
    }
    assert!(r.record_equal(roots[0], roots[1]).unwrap());
    r.leave(roots[0], V).unwrap();
    assert_eq!(r.live_values(), 2001);
    let text = r.finish(roots[0], V).unwrap();
    assert_eq!(text.matches("Chain.Next(").count(), 2000);
    assert!(text.contains("Chain.End"));
    assert_eq!(r.live_values(), 0);
}
#[test]
fn failed_allocation_preserves_existing_payloads() {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 2,
            frames: 2,
            bits: 128,
            steps: None,
        },
        4096,
    );
    schema(&mut r, V, "Choice", &[("Value", 0), ("Empty", NO_PAYLOAD)]);
    r.enter().unwrap();
    let n = r.allocate(BigInt::from(42)).unwrap();
    let root = r.new_variant(V, 0, n, 0).unwrap();
    let charge = r.charged_bytes();
    assert!(r.new_variant(V, 1, 0, NO_PAYLOAD).is_err());
    assert_eq!(r.charged_bytes(), charge);
    assert_eq!(r.variant_payload(root, V, 0, 0).unwrap(), n);
}
#[test]
fn stale_variant_handles_remain_invalid_after_slot_reuse() {
    let mut r = setup();
    let old = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    r.renew(0, 2).unwrap();
    let new = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    assert_ne!(old, new);
    assert_eq!(r.variant_kind(old), Err(RuntimeError::InvalidHandle));
    assert!(r.is_variant_case(old, V, 0).is_err());
    assert!(r.new_variant(V, 4, old, V).is_err());
    assert_eq!(r.variant_kind(new).unwrap(), V);
}
