//! Direct checks for functional runtime roles, shared lists and captured values.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE, Runtime, RuntimeError, VARIANT_KIND_BASE,
};
const R: u32 = RECORD_KIND_BASE;
const V: u32 = VARIANT_KIND_BASE;
fn schema(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)]) {
    r.schema_begin(kind, fields.len()).unwrap();
    for ch in name.chars() {
        r.schema_name(kind, None, ch as u32).unwrap();
    }
    for (i, (name, ty)) in fields.iter().enumerate() {
        r.schema_field(kind, i, *ty).unwrap();
        for ch in name.chars() {
            r.schema_name(kind, Some(i), ch as u32).unwrap();
        }
    }
}
fn variant(r: &mut Runtime, kind: u32, name: &str, cases: &[(&str, u32)]) {
    r.variant_schema_begin(kind, cases.len()).unwrap();
    for ch in name.chars() {
        r.variant_schema_name(kind, None, ch as u32).unwrap();
    }
    for (i, (name, ty)) in cases.iter().enumerate() {
        r.variant_schema_case(kind, i, *ty).unwrap();
        for ch in name.chars() {
            r.variant_schema_name(kind, Some(i), ch as u32).unwrap();
        }
    }
}
fn role(r: &mut Runtime, kind: u32, role: u32, label: &str) {
    r.type_role(kind, role).unwrap();
    for ch in label.chars() {
        r.type_label(kind, ch as u32).unwrap();
    }
}
fn product(r: &mut Runtime, kind: u32, values: &[(u64, u32)]) -> Handle {
    let h = r.start_record(kind).unwrap();
    for (i, (v, k)) in values.iter().enumerate() {
        r.record_set(h, i, *v, *k).unwrap();
    }
    r.seal_record(h).unwrap()
}
fn integer(r: &mut Runtime, n: i64) -> Handle {
    r.allocate(BigInt::from(n)).unwrap()
}
fn list_runtime() -> Runtime {
    let mut r = Runtime::default();
    schema(&mut r, R, "Link", &[("left", 0), ("right", V)]);
    variant(&mut r, V, "Sequence", &[("Empty", NO_PAYLOAD), ("Cons", R)]);
    role(&mut r, R, 3, "Pair of Int and (List of Int)");
    role(&mut r, V, 4, "List of Int");
    r.enter().unwrap();
    r
}
fn cons(r: &mut Runtime, head: Handle, tail: Handle) -> Handle {
    let link = product(r, R, &[(head, 0), (tail, V)]);
    r.new_variant(V, 1, link, R).unwrap()
}
fn tail(r: &mut Runtime, list: Handle) -> Handle {
    let link = r.variant_payload(list, V, 1, R).unwrap();
    r.project_record(link, R, 1, V).unwrap()
}

#[test]
fn missing_role_labels_can_be_completed_before_schema_freeze() {
    let mut r = Runtime::default();
    variant(
        &mut r,
        V,
        "Optional",
        &[("Present", 0), ("Absent", NO_PAYLOAD)],
    );
    r.type_role(V, 1).unwrap();
    assert!(r.enter().is_err());
    assert_eq!(r.frame_count(), 0);
    for c in "Option of Int".chars() {
        r.type_label(V, c as u32).unwrap();
    }
    r.enter().unwrap();
    let value = integer(&mut r, 42);
    let optional = r.new_variant(V, 0, value, 0).unwrap();
    r.leave(optional, V).unwrap();
    assert_eq!(r.finish(optional, V).unwrap(), "present(42)\n");
}
#[test]
fn role_registration_checks_identity_duplicates_and_character_content() {
    let mut r = Runtime::default();
    schema(&mut r, R, "NumberValue", &[("value", 0)]);
    assert!(r.type_role(0, 6).is_err());
    assert!(r.type_role(R + 1, 6).is_err());
    assert!(r.type_role(R, 255).is_err());
    assert!(r.type_label(R, 'x' as u32).is_err());
    r.type_role(R, 6).unwrap();
    assert!(r.type_role(R, 6).is_err());
    assert!(r.type_label(R, 0xd800).is_err());
    assert!(r.type_label(R, '\n' as u32).is_err());
    for c in "Nat".chars() {
        r.type_label(R, c as u32).unwrap();
    }
    r.enter().unwrap();
    assert!(r.type_label(R, 'X' as u32).is_err());
    assert!(r.type_role(R + 1, 0).is_err());
}
#[test]
fn functional_roles_reject_structural_mismatches() {
    for mode in 0..5 {
        let mut r = Runtime::default();
        match mode {
            0 => {
                variant(
                    &mut r,
                    V,
                    "Wrong",
                    &[("Absent", NO_PAYLOAD), ("Present", 0)],
                );
                role(&mut r, V, 1, "Option of Int");
            }
            1 => {
                variant(
                    &mut r,
                    V,
                    "Wrong",
                    &[("Perfect", 0), ("Imperfect", NO_PAYLOAD)],
                );
                role(&mut r, V, 2, "Outcome");
            }
            2 => {
                schema(&mut r, R, "Wrong", &[("head", 0), ("tail", 0)]);
                role(&mut r, R, 3, "Pair");
            }
            3 => {
                variant(&mut r, V, "Wrong", &[("Empty", NO_PAYLOAD), ("Cons", 0)]);
                role(&mut r, V, 4, "List");
            }
            _ => {
                variant(
                    &mut r,
                    V,
                    "Wrong",
                    &[("Invalid", NO_PAYLOAD), ("Closure", 0)],
                );
                role(&mut r, V, 5, "Function");
            }
        }
        assert!(r.enter().is_err());
        assert_eq!(r.frame_count(), 0);
    }
}
#[test]
fn malformed_list_tail_is_rejected_at_initialization() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Link", &[("left", 0), ("right", 0)]);
    variant(&mut r, V, "Sequence", &[("Empty", NO_PAYLOAD), ("Cons", R)]);
    role(&mut r, R, 3, "Pair");
    role(&mut r, V, 4, "List of Int");
    assert!(r.enter().is_err());
}
#[test]
fn option_outcome_and_pair_render_by_their_functional_role() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Product", &[("left", V), ("right", V + 1)]);
    variant(
        &mut r,
        V,
        "Maybe",
        &[("Present", 3), ("Absent", NO_PAYLOAD)],
    );
    variant(
        &mut r,
        V + 1,
        "ResultValue",
        &[("Perfect", 0), ("Imperfect", 4)],
    );
    role(&mut r, R, 3, "Pair of Option and Outcome");
    role(&mut r, V, 1, "Option of Number");
    role(&mut r, V + 1, 2, "Outcome of Int because String");
    r.enter().unwrap();
    let number = r
        .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(3)))
        .unwrap();
    let text = r.allocate_string("recoverable".into()).unwrap();
    let optional = r.new_variant(V, 0, number, 3).unwrap();
    let outcome = r.new_variant(V + 1, 1, text, 4).unwrap();
    let pair = product(&mut r, R, &[(optional, V), (outcome, V + 1)]);
    r.leave(pair, R).unwrap();
    assert_eq!(
        r.finish(pair, R).unwrap(),
        "(present(1/3), imperfect(\"recoverable\"))\n"
    );
    assert_eq!(r.live_values(), 0);
}
#[test]
fn natural_and_position_invariants_are_checked_when_values_seal() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Natural", &[("value", 0)]);
    schema(&mut r, R + 1, "Offset", &[("value", R)]);
    schema(&mut r, R + 2, "Ordinal", &[("value", R)]);
    role(&mut r, R, 6, "Nat");
    role(&mut r, R + 1, 7, "Index");
    role(&mut r, R + 2, 8, "Position");
    r.enter().unwrap();
    let negative = integer(&mut r, -1);
    let invalid = r.start_record(R).unwrap();
    r.record_set(invalid, 0, negative, 0).unwrap();
    assert!(r.seal_record(invalid).is_err());
    assert_eq!(r.get(negative).unwrap(), &BigInt::from(-1));
    let zero = integer(&mut r, 0);
    let nat_zero = product(&mut r, R, &[(zero, 0)]);
    let index = product(&mut r, R + 1, &[(nat_zero, R)]);
    let invalid_position = r.start_record(R + 2).unwrap();
    r.record_set(invalid_position, 0, nat_zero, R).unwrap();
    assert!(r.seal_record(invalid_position).is_err());
    r.renew(index, R + 1).unwrap();
    r.leave(index, R + 1).unwrap();
    assert_eq!(r.finish(index, R + 1).unwrap(), "index(0)\n");
}
#[test]
fn positive_positions_retain_their_checked_natural_layer() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Natural", &[("value", 0)]);
    schema(&mut r, R + 1, "Ordinal", &[("value", R)]);
    role(&mut r, R, 6, "Nat");
    role(&mut r, R + 1, 8, "Position");
    r.enter().unwrap();
    let n = integer(&mut r, 1);
    let nat = product(&mut r, R, &[(n, 0)]);
    let position = product(&mut r, R + 1, &[(nat, R)]);
    r.leave(position, R + 1).unwrap();
    assert_eq!(r.finish(position, R + 1).unwrap(), "position(1)\n");
}
#[test]
fn list_tails_preserve_shared_storage_and_release_unused_prefixes() {
    let mut r = list_runtime();
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let mut root = empty;
    for i in (0..2000).rev() {
        let n = integer(&mut r, i);
        root = cons(&mut r, n, root);
    }
    let mut cursor = root;
    for _ in 0..1999 {
        cursor = tail(&mut r, cursor);
    }
    assert_eq!(r.live_values(), 6001);
    r.renew(cursor, V).unwrap();
    assert_eq!(r.live_values(), 4);
    assert!(r.variant_kind(root).is_err());
    r.leave(cursor, V).unwrap();
    assert_eq!(r.finish(cursor, V).unwrap(), "[1999]\n");
    assert_eq!(r.live_values(), 0);
}
#[test]
fn list_comparison_respects_order_and_shared_tail_values() {
    let mut r = list_runtime();
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let a = integer(&mut r, 1);
    let b = integer(&mut r, 2);
    let end = cons(&mut r, b, empty);
    let first = cons(&mut r, a, end);
    let second = cons(&mut r, a, end);
    assert!(r.record_equal(first, second).unwrap());
    let opposite_tail = cons(&mut r, a, empty);
    let opposite = cons(&mut r, b, opposite_tail);
    assert!(!r.record_equal(first, opposite).unwrap());
    r.leave(second, V).unwrap();
    assert_eq!(r.finish(second, V).unwrap(), "[1, 2]\n");
}
#[test]
fn closure_values_keep_the_environment_alive_but_disable_equality() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Environment", &[("captured", 0)]);
    variant(
        &mut r,
        V,
        "Callable",
        &[("Invalid", NO_PAYLOAD), ("Closure", R)],
    );
    variant(
        &mut r,
        V + 1,
        "Maybe",
        &[("Present", V), ("Absent", NO_PAYLOAD)],
    );
    role(&mut r, V, 5, "Function(value of Int) ret (Int) requires []");
    role(&mut r, V + 1, 1, "Option of Function");
    r.enter().unwrap();
    let value = integer(&mut r, 42);
    let env = product(&mut r, R, &[(value, 0)]);
    let callback = r.new_variant(V, 1, env, R).unwrap();
    let optional = r.new_variant(V + 1, 0, callback, V).unwrap();
    assert!(r.record_equal(callback, callback).is_err());
    assert!(r.record_equal(optional, optional).is_err());
    r.leave(optional, V + 1).unwrap();
    assert_eq!(r.live_values(), 4);
    assert_eq!(r.get(value).unwrap(), &BigInt::from(42));
    assert_eq!(r.finish(optional, V + 1).unwrap(), "present(<function>)\n");
    assert_eq!(r.live_values(), 0);
}
#[test]
fn returning_captured_value_reclaims_its_function_and_environment() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Environment", &[("captured", 4)]);
    variant(
        &mut r,
        V,
        "Callable",
        &[("Invalid", NO_PAYLOAD), ("Closure", R)],
    );
    role(&mut r, V, 5, "Function");
    r.enter().unwrap();
    let text = r.allocate_string("retained".into()).unwrap();
    let env = product(&mut r, R, &[(text, 4)]);
    let callback = r.new_variant(V, 1, env, R).unwrap();
    r.leave(text, 4).unwrap();
    assert_eq!(r.live_values(), 1);
    assert!(r.variant_kind(callback).is_err());
    assert_eq!(r.finish(text, 4).unwrap(), "retained\n");
}
#[test]
fn repeated_closure_allocation_has_bounded_live_roots() {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 16,
            frames: 2,
            bits: 128,
            steps: None,
        },
        4096,
    );
    schema(&mut r, R, "Environment", &[("captured", 0)]);
    variant(
        &mut r,
        V,
        "Callable",
        &[("Invalid", NO_PAYLOAD), ("Closure", R)],
    );
    role(&mut r, V, 5, "Function");
    r.enter().unwrap();
    let mut last = 0;
    for i in 0..10000 {
        let number = integer(&mut r, i);
        let env = product(&mut r, R, &[(number, 0)]);
        let callback = r.new_variant(V, 1, env, R).unwrap();
        r.renew(callback, V).unwrap();
        assert_eq!(r.live_values(), 3);
        last = callback;
    }
    r.leave(last, V).unwrap();
    assert_eq!(r.finish(last, V).unwrap(), "<function>\n");
    assert_eq!(r.charged_bytes(), 0);
}
#[test]
fn exact_division_keeps_rational_precision_and_failed_inputs() {
    let mut r = Runtime::default();
    r.enter().unwrap();
    let one = integer(&mut r, 1);
    let three = integer(&mut r, 3);
    let zero = integer(&mut r, 0);
    let value = r.exact_divide(one, three, 0).unwrap();
    assert_eq!(
        r.get_number(value).unwrap(),
        &BigRational::new(BigInt::from(1), BigInt::from(3))
    );
    let count = r.live_values();
    assert!(r.exact_divide(one, zero, 0).is_err());
    assert_eq!(r.live_values(), count);
    assert_eq!(r.get(one).unwrap(), &BigInt::from(1));
    assert!(r.exact_divide(one, three, 4).is_err());
    let one_tenth = r
        .allocate_number(BigRational::new(BigInt::from(1), BigInt::from(10)))
        .unwrap();
    let three_tenths = r
        .allocate_number(BigRational::new(BigInt::from(3), BigInt::from(10)))
        .unwrap();
    let quotient = r.exact_divide(one_tenth, three_tenths, 3).unwrap();
    assert_eq!(
        r.get_number(quotient).unwrap(),
        &BigRational::new(BigInt::from(1), BigInt::from(3))
    );
    r.leave(quotient, 3).unwrap();
    assert_eq!(r.finish(quotient, 3).unwrap(), "1/3\n");
}
#[test]
fn a_failed_output_budget_preserves_its_live_functional_graph() {
    let mut r = list_runtime();
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let mut root = empty;
    let head = integer(&mut r, 42);
    for _ in 0..33000 {
        root = cons(&mut r, head, root);
    }
    r.leave(root, V).unwrap();
    let before = r.live_values();
    let error = r.finish(root, V).unwrap_err();
    assert!(matches!(error, RuntimeError::Limit(_)));
    assert_eq!(r.live_values(), before);
    assert_eq!(r.variant_kind(root).unwrap(), V);
}

#[test]
fn closure_environment_cycles_are_rejected_before_publication() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Environment", &[("callback", V)]);
    variant(
        &mut r,
        V,
        "Callable",
        &[("Invalid", NO_PAYLOAD), ("Closure", R)],
    );
    role(&mut r, V, 5, "Function");
    r.enter().unwrap();
    let environment = r.start_record(R).unwrap();
    let charge = r.charged_bytes();
    assert!(r.new_variant(V, 1, environment, R).is_err());
    assert_eq!(r.charged_bytes(), charge);
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    r.record_set(environment, 0, empty, V).unwrap();
    r.seal_record(environment).unwrap();
    let callback = r.new_variant(V, 1, environment, R).unwrap();
    assert!(r.record_set(environment, 0, callback, V).is_err());
    assert_eq!(r.project_record(environment, R, 0, V).unwrap(), empty);
    r.leave(callback, V).unwrap();
    assert_eq!(r.finish(callback, V).unwrap(), "<function>\n");
    assert_eq!(r.live_values(), 0);
    assert_eq!(r.charged_bytes(), 0);
}

#[test]
fn mutual_closure_environment_edges_keep_completed_values_immutable() {
    let mut r = Runtime::default();
    schema(&mut r, R, "Environment", &[("callback", V)]);
    variant(
        &mut r,
        V,
        "Callable",
        &[("Invalid", NO_PAYLOAD), ("Closure", R)],
    );
    role(&mut r, V, 5, "Function");
    r.enter().unwrap();
    let left = r.start_record(R).unwrap();
    let right = r.start_record(R).unwrap();
    assert!(r.new_variant(V, 1, left, R).is_err());
    assert!(r.new_variant(V, 1, right, R).is_err());
    let empty = r.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    for environment in [left, right] {
        r.record_set(environment, 0, empty, V).unwrap();
        r.seal_record(environment).unwrap();
    }
    let first = r.new_variant(V, 1, left, R).unwrap();
    let second = r.new_variant(V, 1, right, R).unwrap();
    assert!(r.record_set(left, 0, second, V).is_err());
    assert!(r.record_set(right, 0, first, V).is_err());
    r.renew(first, V).unwrap();
    assert!(r.variant_kind(second).is_err());
    assert_eq!(r.live_values(), 3);
    r.leave(first, V).unwrap();
    assert_eq!(r.finish(first, V).unwrap(), "<function>\n");
    assert_eq!(r.charged_bytes(), 0);
}
