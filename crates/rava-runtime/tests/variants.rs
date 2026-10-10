//! Variant ABI contracts and mixed record/variant graph lifecycles.
use num_bigint::BigInt;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE, Runtime, RuntimeError, VARIANT_KIND_BASE,
};
const V: u32 = VARIANT_KIND_BASE;
fn schema(r: &mut Runtime, kind: u32, name: &str, cases: &[(&str, u32)]) {
    r.variant_schema_begin(kind, cases.len()).unwrap();
    for ch in name.chars() {
        r.variant_schema_name(kind, None, ch as u32).unwrap();
    }
    for (i, (name, payload)) in cases.iter().enumerate() {
        r.variant_schema_case(kind, i, *payload).unwrap();
        for ch in name.chars() {
            r.variant_schema_name(kind, Some(i), ch as u32).unwrap();
        }
    }
}
fn boxed_schema(r: &mut Runtime, field_kind: u32) {
    r.schema_begin(RECORD_KIND_BASE, 1).unwrap();
    for ch in "Box".chars() {
        r.schema_name(RECORD_KIND_BASE, None, ch as u32).unwrap();
    }
    r.schema_field(RECORD_KIND_BASE, 0, field_kind).unwrap();
    for ch in "value".chars() {
        r.schema_name(RECORD_KIND_BASE, Some(0), ch as u32).unwrap();
    }
}
fn box_value(r: &mut Runtime, value: Handle, kind: u32) -> Handle {
    let result = r.start_record(RECORD_KIND_BASE).unwrap();
    r.record_set(result, 0, value, kind).unwrap();
    r.seal_record(result).unwrap()
}
fn setup() -> Runtime {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 64,
            frames: 8,
            bits: 1024,
            steps: None,
        },
        16_384,
    );
    schema(
        &mut r,
        V,
        "Result",
        &[("Value", 0), ("Missing", NO_PAYLOAD), ("Failed", 4)],
    );
    r.enter().unwrap();
    r
}
fn number(r: &mut Runtime, n: i64) -> Handle {
    r.allocate(BigInt::from(n)).unwrap()
}
fn wrapped(r: &mut Runtime, n: i64) -> Handle {
    let n = number(r, n);
    r.new_variant(V, 0, n, 0).unwrap()
}

#[test]
fn case_and_payload_are_checked_at_access() {
    let mut r = setup();
    let value = wrapped(&mut r, 42);
    assert_eq!(r.variant_kind(value).unwrap(), V);
    assert!(r.is_variant_case(value, V, 0).unwrap());
    assert!(!r.is_variant_case(value, V, 1).unwrap());
    let payload = r.variant_payload(value, V, 0, 0).unwrap();
    assert_eq!(r.get(payload).unwrap().to_string(), "42");
    for (kind, case, payload_kind) in [
        (V, 1, 0),
        (V, 2, 4),
        (V + 1, 0, 0),
        (V, 0, 4),
        (V, usize::MAX, 0),
    ] {
        assert!(r.variant_payload(value, kind, case, payload_kind).is_err());
    }
    assert_eq!(r.variant_payload(value, V, 0, 0).unwrap(), payload);
}
#[test]
fn nullary_and_unit_payload_cases_are_distinct() {
    let mut r = Runtime::default();
    schema(&mut r, V, "Choice", &[("Empty", NO_PAYLOAD), ("Marker", 2)]);
    r.enter().unwrap();
    let a = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let b = r.new_variant(V, 1, 0, 2).unwrap();
    assert!(r.variant_payload(a, V, 0, NO_PAYLOAD).is_err());
    assert_eq!(r.variant_payload(b, V, 1, 2).unwrap(), 0);
    assert!(!r.record_equal(a, b).unwrap());
    r.leave(b, V).unwrap();
    assert_eq!(r.finish(b, V).unwrap(), "Choice.Marker(())\n");
}
#[test]
fn invalid_construction_preserves_existing_values_and_charges() {
    let mut r = setup();
    let n = number(&mut r, 42);
    let before = (r.live_values(), r.charged_bytes());
    for (kind, case, value, payload) in [
        (V, 0, n, 4),
        (V, 1, 1, NO_PAYLOAD),
        (V, 1, n, 0),
        (V, 99, n, 0),
        (V + 1, 0, n, 0),
        (V, 0, 0, 0),
        (V, 2, n, 4),
    ] {
        assert!(r.new_variant(kind, case, value, payload).is_err());
        assert_eq!((r.live_values(), r.charged_bytes()), before);
    }
    assert_eq!(r.get(n).unwrap().to_string(), "42");
}
#[test]
fn incomplete_and_duplicate_schemas_block_initialization() {
    let mut r = Runtime::default();
    r.variant_schema_begin(V, 1).unwrap();
    assert!(r.enter().is_err());
    assert_eq!(r.frame_count(), 0);
    for ch in "Result".chars() {
        r.variant_schema_name(V, None, ch as u32).unwrap();
    }
    for ch in "Missing".chars() {
        r.variant_schema_name(V, Some(0), ch as u32).unwrap();
    }
    assert!(r.enter().is_err());
    r.variant_schema_case(V, 0, NO_PAYLOAD).unwrap();
    r.enter().unwrap();
    assert!(r.variant_schema_case(V, 0, 0).is_err());
    assert!(r.variant_schema_begin(V + 1, 1).is_err());
    let mut duplicate = Runtime::default();
    schema(&mut duplicate, V, "Bad", &[("Same", 0), ("Same", 4)]);
    assert!(duplicate.enter().is_err());
}
#[test]
fn forward_record_and_variant_references_seal_together() {
    let mut r = Runtime::default();
    boxed_schema(&mut r, V);
    schema(
        &mut r,
        V,
        "Link",
        &[("More", RECORD_KIND_BASE), ("End", NO_PAYLOAD)],
    );
    r.enter().unwrap();
    let end = r.new_variant(V, 1, 0, NO_PAYLOAD).unwrap();
    let box_node = box_value(&mut r, end, V);
    let root = r.new_variant(V, 0, box_node, RECORD_KIND_BASE).unwrap();
    r.leave(root, V).unwrap();
    assert_eq!(r.live_values(), 3);
    assert_eq!(
        r.finish(root, V).unwrap(),
        "Link.More(Box { value: Link.End })\n"
    );
    assert_eq!(r.live_values(), 0);
}
#[test]
fn invalid_forward_schema_kind_is_diagnosed_before_frame_entry() {
    let mut r = Runtime::default();
    schema(&mut r, V, "Link", &[("More", V + 1)]);
    assert_eq!(r.enter(), Err(RuntimeError::InvalidKind));
    schema(&mut r, V + 1, "End", &[("Stop", NO_PAYLOAD)]);
    r.enter().unwrap();
    let mut mixed = Runtime::default();
    boxed_schema(&mut mixed, V);
    assert!(mixed.enter().is_err());
    schema(&mut mixed, V, "Found", &[("Empty", NO_PAYLOAD)]);
    mixed.enter().unwrap();
}
#[test]
fn runtime_nominal_names_are_unique_across_tables() {
    let mut r = Runtime::default();
    boxed_schema(&mut r, 0);
    schema(&mut r, V, "Box", &[("Empty", NO_PAYLOAD)]);
    assert!(r.enter().is_err());
    let mut r = Runtime::default();
    schema(&mut r, V, "Same", &[("First", NO_PAYLOAD)]);
    schema(&mut r, V + 1, "Same", &[("Second", NO_PAYLOAD)]);
    assert!(r.enter().is_err());
}
#[test]
fn enum_order_follows_declaration_indices() {
    let mut r = Runtime::default();
    schema(
        &mut r,
        V,
        "Order",
        &[
            ("Zulu", NO_PAYLOAD),
            ("Alpha", NO_PAYLOAD),
            ("Middle", NO_PAYLOAD),
        ],
    );
    r.enter().unwrap();
    let vals: Vec<_> = (0..3)
        .map(|i| r.new_variant(V, i, 0, NO_PAYLOAD).unwrap())
        .collect();
    for a in 0..3 {
        for b in 0..3 {
            assert_eq!(
                r.variant_compare(vals[a], vals[b]).unwrap(),
                (a as i32 - b as i32).signum()
            );
        }
    }
    let mut p = setup();
    let a = wrapped(&mut p, 1);
    assert_eq!(p.variant_compare(a, a), Err(RuntimeError::InvalidKind));
}
#[test]
fn structural_equality_checks_case_and_payload() {
    let mut r = setup();
    let a = wrapped(&mut r, 42);
    let b = wrapped(&mut r, 42);
    let c = wrapped(&mut r, 43);
    let d = r.new_variant(V, 1, 0, NO_PAYLOAD).unwrap();
    assert!(r.record_equal(a, b).unwrap());
    assert!(!r.record_equal(a, c).unwrap());
    assert!(!r.record_equal(a, d).unwrap());
    let text = r.allocate_string("ação🙂\n".into()).unwrap();
    let value = r.new_variant(V, 2, text, 4).unwrap();
    r.leave(value, V).unwrap();
    assert_eq!(
        r.finish(value, V).unwrap(),
        "Result.Failed(\"ação🙂\\n\")\n"
    );
}
#[test]
fn returned_payload_survives_while_variant_wrapper_is_reclaimed() {
    let mut r = setup();
    r.enter().unwrap();
    let value = wrapped(&mut r, 42);
    let payload = r.variant_payload(value, V, 0, 0).unwrap();
    r.leave(payload, 0).unwrap();
    assert_eq!(r.live_values(), 1);
    assert!(r.variant_kind(value).is_err());
    assert_eq!(r.get(payload).unwrap().to_string(), "42");
    r.leave(payload, 0).unwrap();
    assert_eq!(r.finish(payload, 0).unwrap(), "42\n");
}
#[test]
fn ancestor_payload_survives_repeated_case_replacement() {
    let mut r = setup();
    let payload = number(&mut r, 42);
    r.enter().unwrap();
    let mut old = None;
    for _ in 0..10000 {
        let node = r.new_variant(V, 0, payload, 0).unwrap();
        r.renew(node, V).unwrap();
        if let Some(previous) = old {
            assert!(r.variant_kind(previous).is_err());
        }
        assert_eq!(r.live_values(), 2);
        old = Some(node);
    }
    r.leave(payload, 0).unwrap();
    assert_eq!(r.live_values(), 1);
    r.leave(payload, 0).unwrap();
    assert_eq!(r.finish(payload, 0).unwrap(), "42\n");
}
#[test]
fn newly_allocated_payloads_have_bounded_renewal_storage() {
    let mut r = setup();
    for n in 0..10000 {
        let node = wrapped(&mut r, n);
        r.renew(node, V).unwrap();
        assert_eq!(r.live_values(), 2);
        assert!(r.charged_bytes() < 1024);
    }
}
#[test]
fn nested_graph_tail_transfer_retains_active_payloads() {
    let mut r = Runtime::default();
    boxed_schema(&mut r, V);
    schema(
        &mut r,
        V,
        "Node",
        &[("Next", RECORD_KIND_BASE), ("End", NO_PAYLOAD)],
    );
    r.enter().unwrap();
    let leaf = r.new_variant(V, 1, 0, NO_PAYLOAD).unwrap();
    r.enter().unwrap();
    let boxed = box_value(&mut r, leaf, V);
    r.enter().unwrap();
    let root = r.new_variant(V, 0, boxed, RECORD_KIND_BASE).unwrap();
    r.tail_begin().unwrap();
    r.tail_keep(root).unwrap();
    r.tail_keep(leaf).unwrap();
    for _ in 0..3 {
        r.tail_exit().unwrap();
    }
    r.enter().unwrap();
    assert_eq!(
        r.variant_payload(root, V, 0, RECORD_KIND_BASE).unwrap(),
        boxed
    );
    r.leave(root, V).unwrap();
    assert_eq!(
        r.finish(root, V).unwrap(),
        "Node.Next(Box { value: Node.End })\n"
    );
}
#[test]
fn deep_variant_chains_use_iterative_graph_operations() {
    let mut r = Runtime::default();
    schema(&mut r, V, "Chain", &[("Link", V), ("End", NO_PAYLOAD)]);
    r.enter().unwrap();
    let mut a = r.new_variant(V, 1, 0, NO_PAYLOAD).unwrap();
    let mut b = r.new_variant(V, 1, 0, NO_PAYLOAD).unwrap();
    for _ in 0..10000 {
        a = r.new_variant(V, 0, a, V).unwrap();
        b = r.new_variant(V, 0, b, V).unwrap();
    }
    assert!(r.record_equal(a, b).unwrap());
    r.leave(a, V).unwrap();
    assert_eq!(r.live_values(), 10001);
    let rendered = r.finish(a, V).unwrap();
    assert_eq!(rendered.matches("Chain.Link(").count(), 10000);
    assert_eq!(r.live_values(), 0);
}
#[test]
fn exhausted_budget_preserves_variant_graph() {
    let mut r = Runtime::new(Limits {
        values: 16,
        frames: 2,
        bits: 128,
        steps: Some(100),
    });
    schema(&mut r, V, "Value", &[("Value", 0)]);
    r.enter().unwrap();
    let n = number(&mut r, 42);
    let node = r.new_variant(V, 0, n, 0).unwrap();
    while r.renew(node, V).is_ok() {}
    assert_eq!(r.frame_count(), 1);
    assert_eq!(r.live_values(), 2);
    assert_eq!(r.variant_kind(node).unwrap(), V);
    assert_eq!(r.get(n).unwrap().to_string(), "42");
    assert!(r.leave(node, V).is_err());
    assert_eq!(r.frame_count(), 1);
}
#[test]
fn schema_dimensions_and_invalid_kinds_are_bounded() {
    let mut r = Runtime::default();
    for (kind, count) in [(V, 0), (V, 129), (V + 1, 1), (u32::MAX, 1)] {
        assert!(r.variant_schema_begin(kind, count).is_err());
    }
    r.variant_schema_begin(V, 1).unwrap();
    assert!(r.variant_schema_case(V, 0, 255).is_err());
    assert!(r.variant_schema_case(V, 1, NO_PAYLOAD).is_err());
    assert!(r.variant_schema_name(V, None, 0xd800).is_err());
    assert!(r.variant_schema_name(V, Some(usize::MAX), 65).is_err());
}
