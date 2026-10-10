//! Independent schema, shared-graph and allocation-lifecycle checks.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_runtime::{Handle, Limits, RECORD_KIND_BASE, Runtime, RuntimeError};

const LEAF: u32 = RECORD_KIND_BASE;
const PAIR: u32 = RECORD_KIND_BASE + 1;
const COUNTED: u32 = RECORD_KIND_BASE + 2;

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
    schema(&mut r, LEAF, "Leaf", &[("value", 0)]);
    schema(&mut r, PAIR, "Branch", &[("left", LEAF), ("right", LEAF)]);
    schema(
        &mut r,
        COUNTED,
        "Counted",
        &[("count", 0), ("branch", PAIR)],
    );
    r.enter().unwrap();
    r
}
fn make(r: &mut Runtime, kind: u32, fields: &[(u64, u32)]) -> Handle {
    let node = r.start_record(kind).unwrap();
    for (i, (value, kind)) in fields.iter().enumerate() {
        r.record_set(node, i, *value, *kind).unwrap();
    }
    r.seal_record(node).unwrap()
}
fn leaf(r: &mut Runtime, value: i64) -> Handle {
    let n = r.allocate(BigInt::from(value)).unwrap();
    make(r, LEAF, &[(n, 0)])
}
fn integer_field(r: &mut Runtime, node: Handle) -> i64 {
    let value = r.project_record(node, LEAF, 0, 0).unwrap();
    r.get(value).unwrap().to_string().parse().unwrap()
}

#[test]
fn schemas_freeze_on_first_frame_and_after_explicit_sealing() {
    let mut r = setup();
    assert!(r.schema_begin(COUNTED + 1, 1).is_err());
    assert!(r.schema_name(LEAF, None, 'X' as u32).is_err());
    assert!(r.schema_field(LEAF, 0, 4).is_err());
    let mut empty = Runtime::default();
    empty.seal_schemas().unwrap();
    assert!(empty.schema_begin(LEAF, 1).is_err());
}
#[test]
fn incomplete_and_invalid_schemas_block_frame_entry() {
    let mut r = Runtime::default();
    r.schema_begin(LEAF, 1).unwrap();
    assert!(r.enter().is_err());
    assert_eq!(r.frame_count(), 0);
    for c in "Leaf".chars() {
        r.schema_name(LEAF, None, c as u32).unwrap();
    }
    for c in "value".chars() {
        r.schema_name(LEAF, Some(0), c as u32).unwrap();
    }
    r.schema_field(LEAF, 0, 0).unwrap();
    r.enter().unwrap();
    assert_eq!(r.frame_count(), 1);
    let mut invalid = Runtime::default();
    schema(&mut invalid, LEAF, "Leaf", &[("value", LEAF + 1)]);
    assert!(invalid.enter().is_err());
    assert_eq!(invalid.frame_count(), 0);
}
#[test]
fn schemas_allow_recursive_signatures_and_reject_duplicate_names() {
    let mut r = Runtime::default();
    schema(&mut r, LEAF, "Left", &[("next", PAIR)]);
    schema(&mut r, PAIR, "Right", &[("next", LEAF)]);
    r.enter().unwrap();
    r.leave(0, 2).unwrap();
    assert_eq!(r.finish(0, 2).unwrap(), "");
    let mut duplicate = Runtime::default();
    schema(&mut duplicate, LEAF, "Same", &[("a", 0)]);
    schema(&mut duplicate, PAIR, "Same", &[("b", 4)]);
    assert!(duplicate.enter().is_err());
    let mut fields = Runtime::default();
    schema(&mut fields, LEAF, "Fields", &[("same", 0), ("same", 4)]);
    assert!(fields.enter().is_err());
}
#[test]
fn malformed_schema_arguments_leave_valid_initialization_available() {
    let mut r = Runtime::default();
    assert!(r.schema_begin(LEAF + 1, 1).is_err());
    assert!(r.schema_begin(LEAF, 0).is_err());
    assert!(r.schema_begin(LEAF, 129).is_err());
    r.schema_begin(LEAF, 1).unwrap();
    for c in "Leaf".chars() {
        r.schema_name(LEAF, None, c as u32).unwrap();
    }
    assert!(r.schema_name(LEAF, None, 0xd800).is_err());
    assert!(r.schema_name(LEAF, Some(1), 'x' as u32).is_err());
    assert!(r.schema_field(LEAF, 0, 255).is_err());
    assert!(r.schema_field(LEAF, 1, 0).is_err());
    r.schema_field(LEAF, 0, 0).unwrap();
    assert!(r.schema_field(LEAF, 0, 4).is_err());
    for c in "value".chars() {
        r.schema_name(LEAF, Some(0), c as u32).unwrap();
    }
    r.enter().unwrap();
    let node = leaf(&mut r, 42);
    assert_eq!(integer_field(&mut r, node), 42);
}
#[test]
fn incomplete_and_escaped_builders_preserve_fields() {
    let mut r = setup();
    let value = r.allocate(BigInt::from(42)).unwrap();
    let builder = r.start_record(LEAF).unwrap();
    let charge = r.charged_bytes();
    assert!(r.seal_record(builder).is_err());
    assert_eq!(r.charged_bytes(), charge);
    assert!(r.project_record(builder, LEAF, 0, 0).is_err());
    assert!(r.leave(builder, LEAF).is_err());
    assert_eq!(r.frame_count(), 1);
    r.enter().unwrap();
    assert!(r.record_set(builder, 0, value, 0).is_err());
    assert!(r.seal_record(builder).is_err());
    r.leave(0, 2).unwrap();
    r.record_set(builder, 0, value, 0).unwrap();
    r.seal_record(builder).unwrap();
    assert_eq!(integer_field(&mut r, builder), 42);
    assert!(r.record_set(builder, 0, value, 0).is_err());
    assert_eq!(integer_field(&mut r, builder), 42);
}
#[test]
fn invalid_field_assignments_are_transactional() {
    let mut r = setup();
    let n = r.allocate(BigInt::from(42)).unwrap();
    let text = r.allocate_string("saved".into()).unwrap();
    let builder = r.start_record(LEAF).unwrap();
    let charge = r.charged_bytes();
    for (field, value, kind) in [
        (0, text, 4),
        (0, text, 0),
        (1, n, 0),
        (usize::MAX, n, 0),
        (0, 0, 255),
        (0, u64::MAX, 0),
    ] {
        assert!(r.record_set(builder, field, value, kind).is_err());
        assert_eq!(r.charged_bytes(), charge);
        assert_eq!(r.get_string(text).unwrap(), "saved");
    }
    r.record_set(builder, 0, n, 0).unwrap();
    assert!(r.record_set(builder, 0, n, 0).is_err());
    r.seal_record(builder).unwrap();
    assert_eq!(integer_field(&mut r, builder), 42);
}
#[test]
fn scalar_and_nominal_projection_kinds_are_checked() {
    let mut r = setup();
    let child = leaf(&mut r, 42);
    let parent = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
    for (owner, field, kind) in [
        (LEAF, 0, LEAF),
        (PAIR, 2, LEAF),
        (PAIR, 0, 0),
        (PAIR, 0, PAIR),
        (u32::MAX, 0, LEAF),
    ] {
        assert!(r.project_record(parent, owner, field, kind).is_err());
    }
    let selected = r.project_record(parent, PAIR, 1, LEAF).unwrap();
    assert_eq!(selected, child);
    assert_eq!(integer_field(&mut r, selected), 42);
    let scalar = r.project_record(child, LEAF, 0, 0).unwrap();
    assert_eq!(r.record_kind(scalar), Err(RuntimeError::InvalidKind));
}
#[test]
fn returning_shared_graph_preserves_all_children_once() {
    let mut r = setup();
    r.enter().unwrap();
    let child = leaf(&mut r, 42);
    let parent = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
    let garbage = leaf(&mut r, 99);
    r.leave(parent, PAIR).unwrap();
    assert!(r.record_kind(garbage).is_err());
    assert_eq!(r.live_values(), 3);
    assert_eq!(integer_field(&mut r, child), 42);
    r.leave(parent, PAIR).unwrap();
    assert_eq!(
        r.finish(parent, PAIR).unwrap(),
        "Branch { left: Leaf { value: 42 }, right: Leaf { value: 42 } }\n"
    );
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn returning_a_projected_child_reclaims_parent_and_sibling() {
    let mut r = setup();
    r.enter().unwrap();
    let kept = leaf(&mut r, 42);
    let other = leaf(&mut r, 1);
    let parent = make(&mut r, PAIR, &[(other, LEAF), (kept, LEAF)]);
    let projected = r.project_record(parent, PAIR, 1, LEAF).unwrap();
    r.leave(projected, LEAF).unwrap();
    assert_eq!(r.live_values(), 2);
    assert!(r.record_kind(parent).is_err());
    assert!(r.record_kind(other).is_err());
    assert_eq!(integer_field(&mut r, kept), 42);
    r.leave(projected, LEAF).unwrap();
    assert_eq!(r.finish(projected, LEAF).unwrap(), "Leaf { value: 42 }\n");
}
#[test]
fn ancestor_record_and_shared_child_survive_nested_scope() {
    let mut r = setup();
    let child = leaf(&mut r, 42);
    let original = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
    r.enter().unwrap();
    let sibling = leaf(&mut r, 1);
    let newer = make(&mut r, PAIR, &[(sibling, LEAF), (child, LEAF)]);
    r.leave(newer, PAIR).unwrap();
    assert!(r.record_equal(original, original).unwrap());
    assert!(!r.record_equal(original, newer).unwrap());
    r.leave(child, LEAF).unwrap();
    assert_eq!(r.finish(child, LEAF).unwrap(), "Leaf { value: 42 }\n");
}
#[test]
fn record_state_renewal_keeps_shared_graph_storage_bounded() {
    let mut r = setup();
    let child = leaf(&mut r, 42);
    r.enter().unwrap();
    let mut previous = None;
    for n in 0..10000 {
        let count = r.allocate(BigInt::from(n)).unwrap();
        let branch = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
        let state = make(&mut r, COUNTED, &[(count, 0), (branch, PAIR)]);
        r.renew(state, COUNTED).unwrap();
        if let Some(old) = previous {
            assert!(r.record_kind(old).is_err());
        }
        assert_eq!(r.live_values(), 5);
        assert_eq!(r.frame_count(), 2);
        assert_eq!(integer_field(&mut r, child), 42);
        previous = Some(state);
    }
    r.leave(child, LEAF).unwrap();
    assert_eq!(r.live_values(), 2);
    r.leave(child, LEAF).unwrap();
    assert_eq!(r.finish(child, LEAF).unwrap(), "Leaf { value: 42 }\n");
}
#[test]
fn tail_transfer_retains_descendants_across_multiple_scope_exits() {
    let mut r = setup();
    let child = leaf(&mut r, 42);
    r.enter().unwrap();
    let branch = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
    r.enter().unwrap();
    let count = r.allocate(BigInt::from(1)).unwrap();
    let parent = make(&mut r, COUNTED, &[(count, 0), (branch, PAIR)]);
    r.tail_begin().unwrap();
    r.tail_keep(parent).unwrap();
    r.tail_keep(child).unwrap();
    for _ in 0..3 {
        r.tail_exit().unwrap();
    }
    r.enter().unwrap();
    let selected = r.project_record(parent, COUNTED, 1, PAIR).unwrap();
    assert_eq!(selected, branch);
    assert_eq!(integer_field(&mut r, child), 42);
    r.leave(child, LEAF).unwrap();
    assert_eq!(r.finish(child, LEAF).unwrap(), "Leaf { value: 42 }\n");
}
#[test]
fn equality_compares_exact_values_and_separate_allocations() {
    let mut r = Runtime::default();
    schema(
        &mut r,
        LEAF,
        "Value",
        &[("number", 3), ("text", 4), ("flag", 1), ("marker", 2)],
    );
    r.enter().unwrap();
    let a = r
        .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(2)))
        .unwrap();
    let b = r
        .allocate_number(BigRational::new(BigInt::from(50), BigInt::from(100)))
        .unwrap();
    let x = r.allocate_string("e\u{301}".into()).unwrap();
    let y = r.allocate_string("e\u{301}".into()).unwrap();
    let z = r.allocate_string("é".into()).unwrap();
    let first = make(&mut r, LEAF, &[(a, 3), (x, 4), (1, 1), (0, 2)]);
    let second = make(&mut r, LEAF, &[(b, 3), (y, 4), (1, 1), (0, 2)]);
    let third = make(&mut r, LEAF, &[(b, 3), (z, 4), (1, 1), (0, 2)]);
    assert!(r.record_equal(first, second).unwrap());
    assert!(!r.record_equal(first, third).unwrap());
    assert!(r.record_equal(first, first).unwrap());
}
#[test]
fn equality_handles_wide_shared_graphs_without_expanding_paths() {
    let mut r = Runtime::default();
    schema(&mut r, LEAF, "Leaf", &[("value", 0)]);
    for index in 1..40 {
        schema(
            &mut r,
            LEAF + index,
            &format!("Node{index}"),
            &[("left", LEAF + index - 1), ("right", LEAF + index - 1)],
        );
    }
    r.enter().unwrap();
    let mut a = leaf(&mut r, 42);
    let mut b = leaf(&mut r, 42);
    for index in 1..40 {
        let kind = LEAF + index;
        a = make(&mut r, kind, &[(a, kind - 1), (a, kind - 1)]);
        b = make(&mut r, kind, &[(b, kind - 1), (b, kind - 1)]);
    }
    assert!(r.record_equal(a, b).unwrap());
    assert_eq!(r.live_values(), 82);
    r.leave(a, LEAF + 39).unwrap();
    assert_eq!(r.live_values(), 41);
    assert!(r.finish(a, LEAF + 39).is_err());
    assert_eq!(r.live_values(), 41);
    // Rendering is separately bounded for a graph with exponentially many printed paths.
}
#[test]
fn record_allocation_limit_preserves_existing_graph() {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 3,
            frames: 4,
            bits: 128,
            steps: None,
        },
        16384,
    );
    schema(&mut r, LEAF, "Leaf", &[("value", 0)]);
    r.enter().unwrap();
    let node = leaf(&mut r, 42);
    let spare = r.allocate(BigInt::from(1)).unwrap();
    let charge = r.charged_bytes();
    assert!(r.start_record(LEAF).is_err());
    assert_eq!(r.live_values(), 3);
    assert_eq!(r.charged_bytes(), charge);
    assert_eq!(integer_field(&mut r, node), 42);
    r.renew(node, LEAF).unwrap();
    assert!(r.get(spare).is_err());
    assert_eq!(r.live_values(), 2);
}
#[test]
fn cyclic_builder_edges_are_rejected_before_publication() {
    let mut r = Runtime::default();
    schema(&mut r, LEAF, "Node", &[("next", LEAF)]);
    r.enter().unwrap();
    let a = r.start_record(LEAF).unwrap();
    let b = r.start_record(LEAF).unwrap();
    assert!(r.record_set(a, 0, a, LEAF).is_err());
    assert!(r.record_set(a, 0, b, LEAF).is_err());
    assert!(r.seal_record(a).is_err());
    r.leave(0, 2).unwrap();
    assert_eq!(r.finish(0, 2).unwrap(), "");
    assert_eq!(r.live_values(), 0);
}

#[test]
fn interrupted_graph_traversal_preserves_the_entire_scope() {
    let mut r = Runtime::new(Limits {
        values: 64,
        frames: 4,
        bits: 128,
        steps: Some(200),
    });
    schema(&mut r, LEAF, "Leaf", &[("value", 0)]);
    schema(&mut r, PAIR, "Branch", &[("left", LEAF), ("right", LEAF)]);
    r.enter().unwrap();
    let child = leaf(&mut r, 42);
    let root = make(&mut r, PAIR, &[(child, LEAF), (child, LEAF)]);
    let count = r.live_values();
    let charge = r.charged_bytes();
    let mut completed = 0;
    loop {
        match r.renew(root, PAIR) {
            Ok(_) => completed += 1,
            Err(error) => {
                assert_eq!(
                    error,
                    RuntimeError::budget("execution step", 200, Some(201))
                );
                break;
            }
        }
    }
    assert!(completed > 0);
    assert_eq!(r.frame_count(), 1);
    assert_eq!(r.live_values(), count);
    assert_eq!(r.charged_bytes(), charge);
    assert_eq!(r.record_kind(root).unwrap(), PAIR);
    assert_eq!(r.record_kind(child).unwrap(), LEAF);
    assert!(r.leave(root, PAIR).is_err());
    assert_eq!(r.frame_count(), 1);
    assert_eq!(r.live_values(), count);
    assert_eq!(r.charged_bytes(), charge);
}

#[test]
fn thousand_level_records_use_iterative_retention_and_rendering() {
    let mut r = Runtime::default();
    schema(&mut r, LEAF, "Leaf", &[("value", 0)]);
    for index in 1..1000 {
        schema(
            &mut r,
            LEAF + index,
            &format!("Node{index}"),
            &[("child", LEAF + index - 1)],
        );
    }
    r.enter().unwrap();
    let mut a = leaf(&mut r, 42);
    let mut b = leaf(&mut r, 42);
    for index in 1..1000 {
        a = make(&mut r, LEAF + index, &[(a, LEAF + index - 1)]);
        b = make(&mut r, LEAF + index, &[(b, LEAF + index - 1)]);
    }
    assert_eq!(r.live_values(), 2002);
    assert!(r.record_equal(a, b).unwrap());
    r.leave(a, LEAF + 999).unwrap();
    assert_eq!(r.live_values(), 1001);
    let rendered = r.finish(a, LEAF + 999).unwrap();
    assert!(rendered.starts_with("Node999 { child: Node998"));
    assert!(rendered.contains("Leaf { value: 42 }"));
    assert_eq!(rendered.matches("child:").count(), 999);
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.charged_bytes(), 0);
}
