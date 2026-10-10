//! Direct immutable-carrier, ordering and failed-allocation kernel checks.
use num_bigint::BigInt;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE, Runtime, RuntimeError, VARIANT_KIND_BASE,
};
use std::collections::BTreeMap;

struct World {
    r: Runtime,
    next_record: u32,
    next_variant: u32,
    fields: BTreeMap<u32, Vec<u32>>,
    lists: BTreeMap<u32, (u32, u32)>,
    element: BTreeMap<u32, u32>,
}
impl World {
    fn new(values: usize, heap: usize) -> Self {
        Self {
            r: Runtime::with_heap_budget(
                Limits {
                    values,
                    frames: 8,
                    bits: 4096,
                    steps: None,
                },
                heap,
            ),
            next_record: RECORD_KIND_BASE,
            next_variant: VARIANT_KIND_BASE,
            fields: BTreeMap::new(),
            lists: BTreeMap::new(),
            element: BTreeMap::new(),
        }
    }
    fn role(&mut self, kind: u32, role: u32, label: &str) {
        self.r.type_role(kind, role).unwrap();
        for ch in label.chars() {
            self.r.type_label(kind, ch as u32).unwrap();
        }
    }
    fn record(&mut self, role: u32, label: &str, fields: &[(&str, u32)]) -> u32 {
        let kind = self.next_record;
        self.next_record += 1;
        self.r.schema_begin(kind, fields.len()).unwrap();
        for ch in format!("{label}{kind}").chars() {
            self.r.schema_name(kind, None, ch as u32).unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            self.r.schema_field(kind, i, *ty).unwrap();
            for ch in name.chars() {
                self.r.schema_name(kind, Some(i), ch as u32).unwrap();
            }
        }
        self.fields
            .insert(kind, fields.iter().map(|(_, ty)| *ty).collect());
        self.role(kind, role, label);
        kind
    }
    fn variant(&mut self, role: u32, label: &str, cases: &[(&str, u32)]) -> u32 {
        let kind = self.next_variant;
        self.next_variant += 1;
        self.variant_at(kind, role, label, cases);
        kind
    }
    fn variant_at(&mut self, kind: u32, role: u32, label: &str, cases: &[(&str, u32)]) {
        self.r.variant_schema_begin(kind, cases.len()).unwrap();
        for ch in format!("{label}{kind}").chars() {
            self.r.variant_schema_name(kind, None, ch as u32).unwrap();
        }
        for (i, (name, ty)) in cases.iter().enumerate() {
            self.r.variant_schema_case(kind, i, *ty).unwrap();
            for ch in name.chars() {
                self.r
                    .variant_schema_name(kind, Some(i), ch as u32)
                    .unwrap();
            }
        }
        self.role(kind, role, label);
    }
    fn list(&mut self, element: u32) -> u32 {
        if let Some((kind, _)) = self.lists.get(&element) {
            return *kind;
        }
        let kind = self.next_variant;
        self.next_variant += 1;
        let pair = self.record(3, "Pair", &[("left", element), ("right", kind)]);
        self.variant_at(kind, 4, "List", &[("Empty", NO_PAYLOAD), ("Cons", pair)]);
        self.lists.insert(element, (kind, pair));
        self.element.insert(kind, element);
        kind
    }
    fn set(&mut self, element: u32) -> u32 {
        let list = self.list(element);
        self.record(9, "Set", &[("values", list)])
    }
    fn dictionary(&mut self, key: u32, value: u32) -> (u32, u32, u32) {
        let pair = self.record(3, "Entry", &[("left", key), ("right", value)]);
        let list = self.list(pair);
        let dict = self.record(10, "Dictionary", &[("entries", list)]);
        (dict, list, pair)
    }
    fn value(&mut self, kind: u32, fields: &[u64]) -> Handle {
        let handle = self.r.start_record(kind).unwrap();
        for (i, value) in fields.iter().enumerate() {
            self.r
                .record_set(handle, i, *value, self.fields[&kind][i])
                .unwrap();
        }
        self.r.seal_record(handle).unwrap()
    }
    fn list_value(&mut self, kind: u32, values: &[u64]) -> Handle {
        let element = self.element[&kind];
        let pair = self.lists[&element].1;
        let mut tail = self.r.new_variant(kind, 0, 0, NO_PAYLOAD).unwrap();
        for value in values.iter().rev() {
            let link = self.value(pair, &[*value, tail]);
            tail = self.r.new_variant(kind, 1, link, pair).unwrap();
        }
        tail
    }
    fn integers(&mut self, kind: u32, values: &[i64]) -> Handle {
        let values = values
            .iter()
            .map(|v| self.r.allocate(BigInt::from(*v)).unwrap())
            .collect::<Vec<_>>();
        self.list_value(kind, &values)
    }
    fn read(&mut self, mut list: u64, kind: u32) -> Vec<u64> {
        let element = self.element[&kind];
        let link_kind = self.lists[&element].1;
        let mut values = vec![];
        while !self.r.is_variant_case(list, kind, 0).unwrap() {
            let link = self.r.variant_payload(list, kind, 1, link_kind).unwrap();
            values.push(self.r.project_record(link, link_kind, 0, element).unwrap());
            list = self.r.project_record(link, link_kind, 1, kind).unwrap();
            assert!(values.len() < 100_000);
        }
        values
    }
    fn read_ints(&mut self, list: u64, kind: u32) -> Vec<BigInt> {
        self.read(list, kind)
            .into_iter()
            .map(|h| self.r.get(h).unwrap().clone())
            .collect()
    }
    fn int(&mut self, value: i64) -> Handle {
        self.r.allocate(BigInt::from(value)).unwrap()
    }
}
fn expected(values: &[i64]) -> Vec<BigInt> {
    values.iter().map(|v| BigInt::from(*v)).collect()
}

#[test]
fn set_construction_ordered_view_size_and_membership_share_values() {
    let mut w = World::new(1000, 1 << 20);
    let list = w.list(0);
    let set = w.set(0);
    let nat = w.record(6, "Nat", &[("value", 0)]);
    w.r.enter().unwrap();
    let input = w.integers(list, &[3, 1, 3, 2]);
    let unique = w.r.collection(1, &[(input, list)], set).unwrap();
    let ordered = w.r.collection(10, &[(unique, set)], list).unwrap();
    assert_eq!(w.read_ints(ordered, list), expected(&[1, 2, 3]));
    let size = w.r.collection(8, &[(unique, set)], nat).unwrap();
    let n = w.r.project_record(size, nat, 0, 0).unwrap();
    assert_eq!(w.r.get(n).unwrap(), &BigInt::from(3));
    let three = w.int(3);
    assert_eq!(
        w.r.collection(7, &[(three, 0), (unique, set)], 1).unwrap(),
        1
    );
    let missing = w.int(4);
    assert_eq!(
        w.r.collection(7, &[(missing, 0), (unique, set)], 1)
            .unwrap(),
        0
    );
    w.r.leave(ordered, list).unwrap();
    assert_eq!(w.r.finish(ordered, list).unwrap(), "[1, 2, 3]\n");
    assert_eq!(w.r.live_values(), 0);
}

#[test]
fn set_algebra_and_equality_are_independent_of_insertion_order() {
    let mut w = World::new(1000, 1 << 20);
    let list = w.list(0);
    let set = w.set(0);
    w.r.enter().unwrap();
    let a = w.integers(list, &[2, 1]);
    let b = w.integers(list, &[1, 2]);
    let c = w.integers(list, &[3, 2]);
    let a = w.r.collection(1, &[(a, list)], set).unwrap();
    let b = w.r.collection(1, &[(b, list)], set).unwrap();
    let c = w.r.collection(1, &[(c, list)], set).unwrap();
    assert!(w.r.record_equal(a, b).unwrap());
    assert!(!w.r.record_equal(a, c).unwrap());
    for (operation, values) in [(4, vec![1, 2, 3]), (5, vec![2]), (6, vec![1])] {
        let result =
            w.r.collection(operation, &[(a, set), (c, set)], set)
                .unwrap();
        let ordered = w.r.collection(10, &[(result, set)], list).unwrap();
        assert_eq!(w.read_ints(ordered, list), expected(&values));
    }
}

#[test]
fn dictionary_literal_last_value_and_checked_first_duplicate() {
    let mut w = World::new(1000, 1 << 20);
    let (dict, list, pair) = w.dictionary(0, 0);
    let issue = w.record(17, "DuplicateKey", &[("key", 0)]);
    let outcome = w.variant(2, "Outcome", &[("Perfect", dict), ("Imperfect", issue)]);
    let optional = w.variant(1, "Option", &[("Present", 0), ("Absent", NO_PAYLOAD)]);
    w.r.enter().unwrap();
    let mut pairs = vec![];
    for (key, value) in [(2, 20), (1, 10), (2, 42), (1, 100)] {
        let key = w.int(key);
        let value = w.int(value);
        pairs.push(w.value(pair, &[key, value]));
    }
    let input = w.list_value(list, &pairs);
    let result = w.r.collection(2, &[(input, list)], dict).unwrap();
    let key = w.int(2);
    let found =
        w.r.collection(12, &[(key, 0), (result, dict)], optional)
            .unwrap();
    let value = w.r.variant_payload(found, optional, 0, 0).unwrap();
    assert_eq!(w.r.get(value).unwrap(), &BigInt::from(42));
    let rejected = w.r.collection(3, &[(input, list)], outcome).unwrap();
    let duplicate = w.r.variant_payload(rejected, outcome, 1, issue).unwrap();
    let duplicate_key = w.r.project_record(duplicate, issue, 0, 0).unwrap();
    assert_eq!(w.r.get(duplicate_key).unwrap(), &BigInt::from(2));
    assert_eq!(w.read(input, list).len(), 4);
}

#[test]
fn decorated_sort_is_stable_and_unique_keeps_the_first_row() {
    let mut w = World::new(1000, 1 << 20);
    let pair = w.record(3, "Decorated", &[("left", 0), ("right", 0)]);
    let decorated = w.list(pair);
    let values = w.list(0);
    w.r.enter().unwrap();
    let mut rows = vec![];
    for (key, value) in [(2, 20), (1, 10), (2, 21), (1, 11), (2, 22)] {
        let key = w.int(key);
        let value = w.int(value);
        rows.push(w.value(pair, &[key, value]));
    }
    let input = w.list_value(decorated, &rows);
    for (operation, wanted) in [
        (13, vec![10, 11, 20, 21, 22]),
        (14, vec![20, 21, 22, 10, 11]),
        (16, vec![20, 10]),
    ] {
        let result =
            w.r.collection(operation, &[(input, decorated)], values)
                .unwrap();
        assert_eq!(w.read_ints(result, values), expected(&wanted));
    }
}

#[test]
fn grouping_retains_first_key_order_and_each_group_order() {
    let mut w = World::new(1000, 1 << 20);
    let pair = w.record(3, "Decorated", &[("left", 0), ("right", 0)]);
    let decorated = w.list(pair);
    let items = w.list(0);
    let group = w.record(11, "Group", &[("key", 0), ("items", items)]);
    let groups = w.list(group);
    w.r.enter().unwrap();
    let mut rows = vec![];
    for (key, value) in [(2, 20), (1, 10), (2, 21), (1, 11), (2, 22)] {
        let key = w.int(key);
        let value = w.int(value);
        rows.push(w.value(pair, &[key, value]));
    }
    let input = w.list_value(decorated, &rows);
    let result = w.r.collection(15, &[(input, decorated)], groups).unwrap();
    let groups = w.read(result, groups);
    assert_eq!(groups.len(), 2);
    for (value, key, expected_values) in [
        (groups[0], 2, vec![20, 21, 22]),
        (groups[1], 1, vec![10, 11]),
    ] {
        let actual_key = w.r.project_record(value, group, 0, 0).unwrap();
        assert_eq!(w.r.get(actual_key).unwrap(), &BigInt::from(key));
        let list = w.r.project_record(value, group, 1, items).unwrap();
        assert_eq!(w.read_ints(list, items), expected(&expected_values));
    }
}

#[test]
fn nested_unordered_sets_deduplicate_structurally_equal_carriers() {
    let mut w = World::new(1000, 1 << 20);
    let ints = w.list(0);
    let inner = w.set(0);
    let inner_list = w.list(inner);
    let outer = w.set(inner);
    let nat = w.record(6, "Nat", &[("value", 0)]);
    w.r.enter().unwrap();
    let a = w.integers(ints, &[1, 2]);
    let b = w.integers(ints, &[2, 1]);
    let a = w.r.collection(1, &[(a, ints)], inner).unwrap();
    let b = w.r.collection(1, &[(b, ints)], inner).unwrap();
    let input = w.list_value(inner_list, &[a, b]);
    let set = w.r.collection(1, &[(input, inner_list)], outer).unwrap();
    let size = w.r.collection(8, &[(set, outer)], nat).unwrap();
    let value = w.r.project_record(size, nat, 0, 0).unwrap();
    assert_eq!(w.r.get(value).unwrap(), &BigInt::from(1));
}

#[test]
fn limiting_keeps_list_shape_and_can_reuse_a_complete_input() {
    let mut w = World::new(1000, 1 << 20);
    let list = w.list(0);
    let nat = w.record(6, "Nat", &[("value", 0)]);
    w.r.enter().unwrap();
    let input = w.integers(list, &[3, 2, 1]);
    let zero = w.int(0);
    let zero = w.value(nat, &[zero]);
    let empty =
        w.r.collection(17, &[(input, list), (zero, nat)], list)
            .unwrap();
    assert!(w.read(empty, list).is_empty());
    let one = w.int(1);
    let one = w.value(nat, &[one]);
    let first =
        w.r.collection(17, &[(input, list), (one, nat)], list)
            .unwrap();
    assert_eq!(w.read_ints(first, list), expected(&[3]));
    let huge = w.r.allocate(BigInt::from(1) << 300).unwrap();
    let huge = w.value(nat, &[huge]);
    let all =
        w.r.collection(17, &[(input, list), (huge, nat)], list)
            .unwrap();
    assert_eq!(all, input);
    assert_eq!(w.read_ints(all, list), expected(&[3, 2, 1]));
}

#[test]
fn partial_output_allocation_failure_rolls_back_owned_values() {
    let mut w = World::new(17, 1 << 20);
    let list = w.list(0);
    let set = w.set(0);
    let nat = w.record(6, "Nat", &[("value", 0)]);
    w.r.enter().unwrap();
    let input = w.integers(list, &[3, 2, 1]);
    let before = w.r.live_values();
    let bytes = w.r.charged_bytes();
    assert_eq!(before, 10);
    for _ in 0..3 {
        assert!(matches!(
            w.r.collection(1, &[(input, list)], set),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(w.r.live_values(), before);
        assert_eq!(w.r.charged_bytes(), bytes);
        assert_eq!(w.read_ints(input, list), expected(&[3, 2, 1]));
    }
    let size = w.r.collection(8, &[(input, list)], nat).unwrap();
    let value = w.r.project_record(size, nat, 0, 0).unwrap();
    assert_eq!(w.r.get(value).unwrap(), &BigInt::from(3));
}

#[test]
fn invalid_operation_or_kind_preserves_inputs() {
    let mut w = World::new(1000, 1 << 20);
    let list = w.list(0);
    let set = w.set(0);
    w.r.enter().unwrap();
    let input = w.integers(list, &[1, 2]);
    let before = w.r.live_values();
    let bytes = w.r.charged_bytes();
    assert!(w.r.collection(999, &[(input, list)], set).is_err());
    assert!(w.r.collection(1, &[(input, list)], 0).is_err());
    assert!(w.r.collection(10, &[(input, list)], list).is_err());
    assert!(w.r.collection(1, &[(input, 0)], set).is_err());
    assert_eq!(w.r.live_values(), before);
    assert_eq!(w.r.charged_bytes(), bytes);
    assert_eq!(w.read_ints(input, list), expected(&[1, 2]));
}

#[test]
fn empty_and_singleton_collections_validate_equality_constraints() {
    for count in [0, 1] {
        let mut w = World::new(1000, 1 << 20);
        let function = w.variant(
            5,
            "Function",
            &[("Invalid", NO_PAYLOAD), ("Closure", NO_PAYLOAD)],
        );
        let list = w.list(function);
        let set = w.set(function);
        if w.r.enter().is_err() {
            continue;
        }
        let function_value = w.r.new_variant(function, 1, 0, NO_PAYLOAD).unwrap();
        let input = w.list_value(list, &vec![function_value; count]);
        let before = w.r.live_values();
        assert!(
            w.r.collection(1, &[(input, list)], set).is_err(),
            "Set construction with {count} function values must reject unavailable equality"
        );
        assert_eq!(w.r.live_values(), before);
    }
}

#[test]
fn repeated_structural_comparisons_reuse_temporary_memory() {
    let mut w = World::new(2000, 256 * 1024);
    let boxed = w.record(0, "Box", &[("value", 0)]);
    let list = w.list(boxed);
    let set = w.set(boxed);
    let nat = w.record(6, "Nat", &[("value", 0)]);
    w.r.enter().unwrap();
    let mut values = vec![];
    for number in 0..80 {
        let value = w.int(number);
        values.push(w.value(boxed, &[value]));
    }
    let input = w.list_value(list, &values);
    let result = w.r.collection(1, &[(input, list)], set);
    // Each completed equality traversal releases its own scratch structures;
    // the live input, output and current comparison fit this storage budget.
    assert!(
        result.is_ok(),
        "temporary memory should follow live comparisons: {result:?}"
    );
    let result = result.unwrap();
    let size = w.r.collection(8, &[(result, set)], nat).unwrap();
    let count = w.r.project_record(size, nat, 0, 0).unwrap();
    assert_eq!(w.r.get(count).unwrap(), &BigInt::from(80));
}
