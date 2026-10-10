use num_bigint::BigInt;
use num_rational::BigRational;
use rava_runtime::{Handle, Limits, RECORD_KIND_BASE, Runtime, RuntimeError};
const LEAF: u32 = RECORD_KIND_BASE;
const PAIR: u32 = LEAF + 1;
const NUMBER: u32 = LEAF + 2;

fn schema(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)]) {
    r.schema_begin(kind, fields.len()).unwrap();
    for c in name.chars() {
        r.schema_name(kind, None, c as u32).unwrap();
    }
    for (i, (name, ty)) in fields.iter().enumerate() {
        r.schema_field(kind, i, *ty).unwrap();
        for c in name.chars() {
            r.schema_name(kind, Some(i), c as u32).unwrap();
        }
    }
}
fn configured() -> Runtime {
    let mut r = Runtime::default();
    schema(&mut r, LEAF, "Leaf", &[("amount", 0), ("label", 4)]);
    schema(&mut r, PAIR, "Pair", &[("left", LEAF), ("right", LEAF)]);
    schema(
        &mut r,
        NUMBER,
        "Exact",
        &[("number", 3), ("flag", 1), ("unit", 2)],
    );
    r.seal_schemas().unwrap();
    r.enter().unwrap();
    r
}
fn make(r: &mut Runtime, kind: u32, values: &[(u64, u32)]) -> Handle {
    let handle = r.start_record(kind).unwrap();
    for (index, (value, ty)) in values.iter().enumerate() {
        r.record_set(handle, index, *value, *ty).unwrap();
    }
    r.seal_record(handle).unwrap()
}
fn leaf(r: &mut Runtime, amount: i64, name: &str) -> Handle {
    let integer = r.allocate(BigInt::from(amount)).unwrap();
    let text = r.allocate_string(name.into()).unwrap();
    make(r, LEAF, &[(integer, 0), (text, 4)])
}

#[test]
fn complete_records_render_in_layout_order() {
    let mut r = configured();
    let value = leaf(&mut r, 42, "Olá\n\0\"🙂");
    assert_eq!(r.record_kind(value).unwrap(), LEAF);
    r.leave(value, LEAF).unwrap();
    assert_eq!(r.live_values(), 3);
    assert_eq!(
        r.finish(value, LEAF).unwrap(),
        "Leaf { amount: 42, label: \"Olá\\n\\u{0}\\\"🙂\" }\n"
    );
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn field_errors_preserve_the_builder() {
    let mut r = configured();
    let n = r.allocate(BigInt::from(42)).unwrap();
    let text = r.allocate_string("saved".into()).unwrap();
    let record = r.start_record(LEAF).unwrap();
    assert!(r.seal_record(record).is_err());
    assert!(r.record_set(record, 0, text, 4).is_err());
    assert!(r.record_set(record, 2, n, 0).is_err());
    r.record_set(record, 0, n, 0).unwrap();
    assert!(r.record_set(record, 0, n, 0).is_err());
    r.record_set(record, 1, text, 4).unwrap();
    r.seal_record(record).unwrap();
    assert!(r.record_set(record, 0, n, 0).is_err());
    assert!(r.seal_record(record).is_err());
    assert_eq!(r.project_record(record, LEAF, 0, 0).unwrap(), n);
    assert!(r.project_record(record, PAIR, 0, 0).is_err());
    assert!(r.project_record(record, LEAF, 1, 0).is_err());
    assert!(r.project_record(record, LEAF, usize::MAX, 4).is_err());
}
#[test]
fn builders_are_sealed_and_frame_local() {
    let mut r = configured();
    let builder = r.start_record(LEAF).unwrap();
    let parent = r.start_record(PAIR).unwrap();
    assert!(r.record_set(parent, 0, builder, LEAF).is_err());
    assert!(r.leave(builder, LEAF).is_err());
    assert!(r.tail_keep(builder).is_err());
    assert!(r.project_record(builder, LEAF, 0, 0).is_err());
    r.enter().unwrap();
    let n = r.allocate(BigInt::from(1)).unwrap();
    assert!(r.record_set(builder, 0, n, 0).is_err());
    assert!(r.seal_record(builder).is_err());
    r.leave(0, 2).unwrap();
    assert_eq!(r.frame_count(), 1);
}
#[test]
fn returned_records_keep_shared_children_once() {
    let mut r = configured();
    r.enter().unwrap();
    let child = leaf(&mut r, 42, "child");
    let pair = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
    let garbage = r.allocate_string("unused".into()).unwrap();
    r.leave(pair, PAIR).unwrap();
    assert!(r.get_string(garbage).is_err());
    assert_eq!(r.live_values(), 4);
    assert_eq!(r.project_record(pair, PAIR, 0, LEAF).unwrap(), child);
    r.leave(pair, PAIR).unwrap();
    assert_eq!(
        r.finish(pair, PAIR).unwrap(),
        "Pair { left: Leaf { amount: 42, label: \"child\" }, right: Leaf { amount: 42, label: \"child\" } }\n"
    );
    assert_eq!(r.live_values(), 0);
}
#[test]
fn projection_can_escape_without_retaining_its_container() {
    let mut r = configured();
    r.enter().unwrap();
    let record = leaf(&mut r, 42, "leaf");
    let value = r.project_record(record, LEAF, 0, 0).unwrap();
    r.leave(value, 0).unwrap();
    assert!(r.record_kind(record).is_err());
    assert_eq!(r.live_values(), 1);
    r.leave(value, 0).unwrap();
    assert_eq!(r.finish(value, 0).unwrap(), "42\n");
}
#[test]
fn loop_renewal_keeps_shared_labels_and_reclaims_previous_records() {
    let mut r = configured();
    let label = r.allocate_string("persistent".into()).unwrap();
    r.enter().unwrap();
    let first = r.allocate(BigInt::from(0)).unwrap();
    let mut state = make(&mut r, LEAF, &[(first, 0), (label, 4)]);
    for i in 1..=10_000 {
        let amount = r.allocate(BigInt::from(i)).unwrap();
        let next = make(&mut r, LEAF, &[(amount, 0), (label, 4)]);
        r.renew(next, LEAF).unwrap();
        assert!(r.record_kind(state).is_err());
        assert_eq!(r.get_string(label).unwrap(), "persistent");
        assert_eq!(r.live_values(), 3);
        state = next;
    }
    r.leave(state, LEAF).unwrap();
    r.leave(state, LEAF).unwrap();
    assert!(r.finish(state, LEAF).unwrap().contains("10000"));
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn tail_transfer_keeps_graphs_through_nested_scope_unwind() {
    let mut r = configured();
    let ancestor = leaf(&mut r, 1, "ancestor");
    r.enter().unwrap();
    r.enter().unwrap();
    let child = leaf(&mut r, 42, "child");
    let pair = make(&mut r, PAIR, &[(ancestor, LEAF), (child, LEAF)]);
    r.tail_begin().unwrap();
    r.tail_keep(pair).unwrap();
    r.tail_keep(child).unwrap();
    r.tail_exit().unwrap();
    r.tail_exit().unwrap();
    r.enter().unwrap();
    assert_eq!(r.project_record(pair, PAIR, 0, LEAF).unwrap(), ancestor);
    assert_eq!(r.project_record(pair, PAIR, 1, LEAF).unwrap(), child);
    r.leave(pair, PAIR).unwrap();
    r.leave(pair, PAIR).unwrap();
    let text = r.finish(pair, PAIR).unwrap();
    assert!(text.contains("ancestor") && text.contains("child"));
    assert_eq!(r.live_values(), 0);
}
#[test]
fn structural_equality_uses_exact_values() {
    let mut r = configured();
    let a = leaf(&mut r, 42, "é");
    let b = leaf(&mut r, 42, "é");
    let c = leaf(&mut r, 43, "é");
    let d = leaf(&mut r, 42, "e\u{301}");
    assert!(r.record_equal(a, b).unwrap());
    assert!(!r.record_equal(a, c).unwrap());
    assert!(!r.record_equal(a, d).unwrap());
    let x = r
        .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(2)))
        .unwrap();
    let y = r
        .allocate_number(BigRational::new(BigInt::from(50), BigInt::from(100)))
        .unwrap();
    let x = make(&mut r, NUMBER, &[(x, 3), (1, 1), (0, 2)]);
    let y = make(&mut r, NUMBER, &[(y, 3), (1, 1), (0, 2)]);
    assert!(r.record_equal(x, y).unwrap());
    assert!(r.record_equal(a, x).is_err());
}
#[test]
fn graph_traversal_failure_preserves_frames_and_values() {
    let mut r = Runtime::new(Limits {
        steps: Some(5),
        ..Limits::default()
    });
    schema(&mut r, LEAF, "Boxed", &[("value", 0)]);
    r.enter().unwrap();
    let value = r.allocate(BigInt::from(42)).unwrap();
    let node = make(&mut r, LEAF, &[(value, 0)]);
    let charged = r.charged_bytes();
    assert_eq!(
        r.renew(node, LEAF),
        Err(RuntimeError::budget("execution step", 5, Some(6)))
    );
    assert_eq!(r.frame_count(), 1);
    assert_eq!(r.live_values(), 2);
    assert_eq!(r.charged_bytes(), charged);
    assert_eq!(*r.get(value).unwrap(), BigInt::from(42));
    assert_eq!(r.record_kind(node).unwrap(), LEAF);
}
#[test]
fn invalid_schemas_are_reported_before_application_execution() {
    let mut r = Runtime::default();
    assert!(r.schema_begin(LEAF + 1, 1).is_err());
    assert!(r.schema_begin(LEAF, 129).is_err());
    r.schema_begin(LEAF, 1).unwrap();
    assert!(r.enter().is_err());
    for c in "Forward".chars() {
        r.schema_name(LEAF, None, c as u32).unwrap();
    }
    r.schema_field(LEAF, 0, PAIR).unwrap();
    for c in "child".chars() {
        r.schema_name(LEAF, Some(0), c as u32).unwrap();
    }
    assert!(r.seal_schemas().is_err());
    schema(&mut r, PAIR, "Leaf", &[("value", 0)]);
    r.seal_schemas().unwrap();
    r.enter().unwrap();
    assert!(r.schema_name(LEAF, None, 'X' as u32).is_err());
    assert!(r.schema_field(LEAF, 0, 0).is_err());
}
#[test]
fn deep_shared_graphs_use_iterative_traversal() {
    let mut r = Runtime::default();
    schema(&mut r, LEAF, "Level0", &[("left", 0), ("right", 0)]);
    for index in 1..512 {
        schema(
            &mut r,
            LEAF + index,
            &format!("Level{index}"),
            &[("left", LEAF + index - 1), ("right", LEAF + index - 1)],
        );
    }
    r.enter().unwrap();
    let zero = r.allocate(BigInt::from(0)).unwrap();
    let mut a = make(&mut r, LEAF, &[(zero, 0), (zero, 0)]);
    let mut b = make(&mut r, LEAF, &[(zero, 0), (zero, 0)]);
    for index in 1..512 {
        a = make(
            &mut r,
            LEAF + index,
            &[(a, LEAF + index - 1), (a, LEAF + index - 1)],
        );
        b = make(
            &mut r,
            LEAF + index,
            &[(b, LEAF + index - 1), (b, LEAF + index - 1)],
        );
    }
    assert!(r.record_equal(a, b).unwrap());
    r.renew(a, LEAF + 511).unwrap();
    assert!(r.record_kind(b).is_err());
    assert_eq!(r.live_values(), 513);
    r.leave(a, LEAF + 511).unwrap();
    assert!(matches!(
        r.finish(a, LEAF + 511),
        Err(RuntimeError::Limit(_))
    ));
}
#[test]
fn record_kind_and_builder_errors_do_not_panic() {
    let mut r = configured();
    for kind in [0, 1, 2, 3, 4, 5, 255, 258, 1024, u32::MAX] {
        for value in [0, 1, u64::MAX, 1u64 << 32] {
            let observed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                r.project_record(value, kind, usize::MAX, 0)
            }));
            assert!(observed.is_ok());
            assert!(observed.unwrap().is_err());
        }
    }
}
