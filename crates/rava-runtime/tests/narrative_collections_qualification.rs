//! Independent collection-kernel checks for ordering, cardinality and allocation failure.
use num_bigint::BigInt;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE as R, Runtime, RuntimeError,
    VARIANT_KIND_BASE as V,
};

const IL: u32 = V;
const SL: u32 = V + 1;
const PAIRS: u32 = V + 2;
const OPTIONAL: u32 = V + 3;
const CHECKED: u32 = V + 4;
const GROUPS: u32 = V + 5;
const SET_LIST: u32 = V + 6;
const SET_PAIRS: u32 = V + 7;
const SET: u32 = R + 2;
const PAIR: u32 = R + 3;
const DICT: u32 = R + 5;
const NAT: u32 = R + 6;
const DUPLICATE: u32 = R + 7;
const GROUP: u32 = R + 8;
const STRING_SET: u32 = R + 10;
const NESTED_SET: u32 = R + 12;
const SET_KEY_PAIR: u32 = R + 13;
const SET_KEY_DICT: u32 = R + 15;

fn record(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)], role: u32) {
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
    role_name(r, kind, role, name);
}
fn variant(r: &mut Runtime, kind: u32, name: &str, cases: &[(&str, u32)], role: u32) {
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
    role_name(r, kind, role, name);
}
fn role_name(r: &mut Runtime, kind: u32, role: u32, name: &str) {
    r.type_role(kind, role).unwrap();
    for ch in name.chars() {
        r.type_label(kind, ch as u32).unwrap();
    }
}
fn list_schema(r: &mut Runtime, list: u32, link: u32, element: u32, name: &str) {
    record(
        r,
        link,
        &format!("{name}Link"),
        &[("left", element), ("right", list)],
        3,
    );
    variant(r, list, name, &[("Empty", NO_PAYLOAD), ("Cons", link)], 4);
}
fn fixture(mut r: Runtime) -> Runtime {
    list_schema(&mut r, IL, R, 0, "IntList");
    list_schema(&mut r, SL, R + 1, 4, "StringList");
    record(&mut r, SET, "IntSet", &[("values", IL)], 9);
    record(
        &mut r,
        PAIR,
        "IntStringPair",
        &[("left", 0), ("right", 4)],
        3,
    );
    list_schema(&mut r, PAIRS, R + 4, PAIR, "PairList");
    record(&mut r, DICT, "Dictionary", &[("entries", PAIRS)], 10);
    record(&mut r, NAT, "Nat", &[("value", 0)], 6);
    record(&mut r, DUPLICATE, "DuplicateKey", &[("key", 0)], 17);
    variant(
        &mut r,
        OPTIONAL,
        "OptionString",
        &[("Present", 4), ("Absent", NO_PAYLOAD)],
        1,
    );
    variant(
        &mut r,
        CHECKED,
        "CheckedDictionary",
        &[("Perfect", DICT), ("Imperfect", DUPLICATE)],
        2,
    );
    record(&mut r, GROUP, "Group", &[("key", 0), ("items", SL)], 11);
    list_schema(&mut r, GROUPS, R + 9, GROUP, "GroupList");
    record(&mut r, STRING_SET, "StringSet", &[("values", SL)], 9);
    list_schema(&mut r, SET_LIST, R + 11, SET, "SetList");
    record(&mut r, NESTED_SET, "NestedSet", &[("values", SET_LIST)], 9);
    record(
        &mut r,
        SET_KEY_PAIR,
        "SetKeyPair",
        &[("left", SET), ("right", 4)],
        3,
    );
    list_schema(&mut r, SET_PAIRS, R + 14, SET_KEY_PAIR, "SetKeyPairList");
    record(
        &mut r,
        SET_KEY_DICT,
        "SetKeyDictionary",
        &[("entries", SET_PAIRS)],
        10,
    );
    r.enter().unwrap();
    r
}
fn product(r: &mut Runtime, kind: u32, fields: &[(u64, u32)]) -> Handle {
    let value = r.start_record(kind).unwrap();
    for (i, (field, ty)) in fields.iter().enumerate() {
        r.record_set(value, i, *field, *ty).unwrap();
    }
    r.seal_record(value).unwrap()
}
fn list(r: &mut Runtime, kind: u32, link: u32, element: u32, values: &[u64]) -> Handle {
    let mut tail = r.new_variant(kind, 0, 0, NO_PAYLOAD).unwrap();
    for head in values.iter().rev() {
        let pair = product(r, link, &[(*head, element), (tail, kind)]);
        tail = r.new_variant(kind, 1, pair, link).unwrap();
    }
    tail
}
fn values(r: &mut Runtime, mut value: Handle, kind: u32, link: u32, element: u32) -> Vec<u64> {
    let mut result = Vec::new();
    while r.is_variant_case(value, kind, 1).unwrap() {
        let node = r.variant_payload(value, kind, 1, link).unwrap();
        result.push(r.project_record(node, link, 0, element).unwrap());
        value = r.project_record(node, link, 1, kind).unwrap();
    }
    result
}
fn ints(r: &mut Runtime, numbers: &[i64]) -> Handle {
    let numbers: Vec<_> = numbers
        .iter()
        .map(|n| r.allocate(BigInt::from(*n)).unwrap())
        .collect();
    list(r, IL, R, 0, &numbers)
}
fn integer_values(r: &mut Runtime, input: Handle) -> Vec<BigInt> {
    values(r, input, IL, R, 0)
        .into_iter()
        .map(|n| r.get(n).unwrap().clone())
        .collect()
}
fn string_values(r: &mut Runtime, input: Handle) -> Vec<String> {
    values(r, input, SL, R + 1, 4)
        .into_iter()
        .map(|n| r.get_string(n).unwrap().to_owned())
        .collect()
}
fn pairs(r: &mut Runtime, input: &[(i64, &str)]) -> Handle {
    let mut entries = Vec::new();
    for (key, text) in input {
        let key = r.allocate(BigInt::from(*key)).unwrap();
        let text = r.allocate_string((*text).into()).unwrap();
        entries.push(product(r, PAIR, &[(key, 0), (text, 4)]));
    }
    list(r, PAIRS, R + 4, PAIR, &entries)
}
fn set(r: &mut Runtime, input: &[i64]) -> Handle {
    let input = ints(r, input);
    r.collection(1, &[(input, IL)], SET).unwrap()
}
fn ordered_set(r: &mut Runtime, input: Handle) -> Vec<BigInt> {
    let result = r.collection(10, &[(input, SET)], IL).unwrap();
    integer_values(r, result)
}
fn expected(input: &[i64]) -> Vec<BigInt> {
    input.iter().copied().map(BigInt::from).collect()
}

#[test]
fn unique_set_values_preserve_source_data_and_sort_explicitly() {
    let mut r = fixture(Runtime::default());
    let input = ints(&mut r, &[3, 1, 1, 2]);
    let result = r.collection(1, &[(input, IL)], SET).unwrap();
    assert_eq!(integer_values(&mut r, input), expected(&[3, 1, 1, 2]));
    assert_eq!(ordered_set(&mut r, result), expected(&[1, 2, 3]));
    let count = r.collection(8, &[(result, SET)], NAT).unwrap();
    let raw = r.project_record(count, NAT, 0, 0).unwrap();
    assert_eq!(r.get(raw).unwrap(), &BigInt::from(3));
}
#[test]
fn all_binary_set_operations_follow_membership_semantics() {
    let mut r = fixture(Runtime::default());
    for mask_a in 0u8..16 {
        for mask_b in 0u8..16 {
            r.enter().unwrap();
            let a: Vec<_> = (0..4)
                .filter(|i| mask_a & (1 << i) != 0)
                .map(i64::from)
                .collect();
            let b: Vec<_> = (0..4)
                .filter(|i| mask_b & (1 << i) != 0)
                .map(i64::from)
                .collect();
            let left = set(&mut r, &a);
            let right = set(&mut r, &b);
            for operation in 4..=6 {
                let result = r
                    .collection(operation, &[(left, SET), (right, SET)], SET)
                    .unwrap();
                let wanted: Vec<_> = (0..4)
                    .filter(|i| match operation {
                        4 => a.contains(i) || b.contains(i),
                        5 => a.contains(i) && b.contains(i),
                        _ => a.contains(i) && !b.contains(i),
                    })
                    .collect();
                assert_eq!(ordered_set(&mut r, result), expected(&wanted));
            }
            for i in 0..4 {
                let value = r.allocate(BigInt::from(i)).unwrap();
                assert_eq!(
                    r.collection(7, &[(value, 0), (left, SET)], 1).unwrap(),
                    u64::from(a.contains(&i))
                );
            }
            r.leave(0, 2).unwrap();
        }
    }
    assert_eq!(r.live_values(), 0);
}
#[test]
fn dictionary_overwrites_and_checked_dictionary_identifies_first_duplicate() {
    let mut r = fixture(Runtime::default());
    let input = pairs(
        &mut r,
        &[(2, "first"), (1, "one"), (2, "last"), (1, "again")],
    );
    let table = r.collection(2, &[(input, PAIRS)], DICT).unwrap();
    let key = r.allocate(BigInt::from(2)).unwrap();
    let found = r
        .collection(12, &[(key, 0), (table, DICT)], OPTIONAL)
        .unwrap();
    let text = r.variant_payload(found, OPTIONAL, 0, 4).unwrap();
    assert_eq!(r.get_string(text).unwrap(), "last");
    let duplicate = r.collection(3, &[(input, PAIRS)], CHECKED).unwrap();
    let issue = r.variant_payload(duplicate, CHECKED, 1, DUPLICATE).unwrap();
    let repeated = r.project_record(issue, DUPLICATE, 0, 0).unwrap();
    assert_eq!(r.get(repeated).unwrap(), &BigInt::from(2));
    assert_eq!(values(&mut r, input, PAIRS, R + 4, PAIR).len(), 4);
}
#[test]
fn ordered_entries_sort_keys_and_keep_last_values() {
    let mut r = fixture(Runtime::default());
    let input = pairs(&mut r, &[(3, "three"), (1, "old"), (2, "two"), (1, "one")]);
    let table = r.collection(2, &[(input, PAIRS)], DICT).unwrap();
    let output = r.collection(11, &[(table, DICT)], PAIRS).unwrap();
    let output = values(&mut r, output, PAIRS, R + 4, PAIR);
    let observed: Vec<_> = output
        .into_iter()
        .map(|entry| {
            let key = r.project_record(entry, PAIR, 0, 0).unwrap();
            let text = r.project_record(entry, PAIR, 1, 4).unwrap();
            (
                r.get(key).unwrap().clone(),
                r.get_string(text).unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        observed,
        vec![
            (1.into(), "one".into()),
            (2.into(), "two".into()),
            (3.into(), "three".into())
        ]
    );
}
#[test]
fn sorting_is_stable_in_both_directions() {
    let mut r = fixture(Runtime::default());
    let input = pairs(
        &mut r,
        &[(2, "first"), (1, "second"), (2, "third"), (1, "fourth")],
    );
    let ascending = r.collection(13, &[(input, PAIRS)], SL).unwrap();
    let descending = r.collection(14, &[(input, PAIRS)], SL).unwrap();
    assert_eq!(
        string_values(&mut r, ascending),
        ["second", "fourth", "first", "third"]
    );
    assert_eq!(
        string_values(&mut r, descending),
        ["first", "third", "second", "fourth"]
    );
}
#[test]
fn grouping_uses_first_key_appearance_and_stable_items() {
    let mut r = fixture(Runtime::default());
    let input = pairs(
        &mut r,
        &[(2, "first"), (1, "second"), (2, "third"), (1, "fourth")],
    );
    let grouped = r.collection(15, &[(input, PAIRS)], GROUPS).unwrap();
    let groups = values(&mut r, grouped, GROUPS, R + 9, GROUP);
    let keys: Vec<_> = groups
        .iter()
        .map(|g| {
            let value = r.project_record(*g, GROUP, 0, 0).unwrap();
            r.get(value).unwrap().clone()
        })
        .collect();
    assert_eq!(keys, expected(&[2, 1]));
    let first = r.project_record(groups[0], GROUP, 1, SL).unwrap();
    assert_eq!(string_values(&mut r, first), ["first", "third"]);
    let second = r.project_record(groups[1], GROUP, 1, SL).unwrap();
    assert_eq!(string_values(&mut r, second), ["second", "fourth"]);
    let unique = r.collection(16, &[(input, PAIRS)], SL).unwrap();
    assert_eq!(string_values(&mut r, unique), ["first", "second"]);
}
#[test]
fn nested_set_keys_use_structural_unordered_equality() {
    let mut r = fixture(Runtime::default());
    let a = set(&mut r, &[1, 2]);
    let b = set(&mut r, &[2, 1]);
    let c = set(&mut r, &[3]);
    assert!(r.record_equal(a, b).unwrap());
    let input = list(&mut r, SET_LIST, R + 11, SET, &[a, b, c]);
    let nested = r.collection(1, &[(input, SET_LIST)], NESTED_SET).unwrap();
    let count = r.collection(8, &[(nested, NESTED_SET)], NAT).unwrap();
    let count = r.project_record(count, NAT, 0, 0).unwrap();
    assert_eq!(r.get(count).unwrap(), &BigInt::from(2));
    let old = r.allocate_string("old".into()).unwrap();
    let new = r.allocate_string("new".into()).unwrap();
    let first = product(&mut r, SET_KEY_PAIR, &[(a, SET), (old, 4)]);
    let second = product(&mut r, SET_KEY_PAIR, &[(b, SET), (new, 4)]);
    let pairs = list(&mut r, SET_PAIRS, R + 14, SET_KEY_PAIR, &[first, second]);
    let table = r
        .collection(2, &[(pairs, SET_PAIRS)], SET_KEY_DICT)
        .unwrap();
    let found = r
        .collection(12, &[(a, SET), (table, SET_KEY_DICT)], OPTIONAL)
        .unwrap();
    let text = r.variant_payload(found, OPTIONAL, 0, 4).unwrap();
    assert_eq!(r.get_string(text).unwrap(), "new");
}
#[test]
fn take_handles_empty_zero_and_arbitrary_precision_counts() {
    let mut r = fixture(Runtime::default());
    let input = ints(&mut r, &[3, 1, 2]);
    for (number, wanted) in [
        (BigInt::from(0), vec![]),
        (BigInt::from(1), vec![3]),
        (BigInt::from(3), vec![3, 1, 2]),
        (BigInt::from(10).pow(80), vec![3, 1, 2]),
    ] {
        let value = r.allocate(number).unwrap();
        let count = product(&mut r, NAT, &[(value, 0)]);
        let taken = r.collection(17, &[(input, IL), (count, NAT)], IL).unwrap();
        assert_eq!(integer_values(&mut r, taken), expected(&wanted));
        if wanted.len() == 3 {
            assert_eq!(taken, input);
        }
    }
}
#[test]
fn rejected_collection_calls_preserve_existing_values() {
    let mut r = fixture(Runtime::default());
    let input = ints(&mut r, &[1, 2, 3]);
    let baseline = (r.live_values(), r.charged_bytes());
    for (op, args, out) in [
        (0, vec![(input, IL)], SET),
        (18, vec![(input, IL)], SET),
        (1, vec![], SET),
        (1, vec![(input, IL)], STRING_SET),
        (15, vec![(input, IL)], GROUPS),
        (17, vec![(input, IL)], IL),
        (1, vec![(input, IL); 4], SET),
    ] {
        assert!(r.collection(op, &args, out).is_err());
        assert_eq!((r.live_values(), r.charged_bytes()), baseline);
        assert_eq!(integer_values(&mut r, input), expected(&[1, 2, 3]));
    }
}
#[test]
fn allocation_failure_reclaims_partial_results_and_temporary_charges() {
    let mut r = fixture(Runtime::with_heap_budget(
        Limits {
            values: 16,
            frames: 2,
            bits: 256,
            steps: None,
        },
        65536,
    ));
    let input = ints(&mut r, &[1, 2, 3]);
    let baseline = (r.live_values(), r.charged_bytes());
    for _ in 0..8 {
        assert!(matches!(
            r.collection(1, &[(input, IL)], SET),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!((r.live_values(), r.charged_bytes()), baseline);
    }
    let count = r.collection(8, &[(input, IL)], NAT).unwrap();
    let count = r.project_record(count, NAT, 0, 0).unwrap();
    assert_eq!(r.get(count).unwrap(), &BigInt::from(3));
}
#[test]
fn repeated_collection_work_reclaims_completed_iteration_storage() {
    let mut r = fixture(Runtime::with_heap_budget(
        Limits {
            values: 96,
            frames: 3,
            bits: 256,
            steps: None,
        },
        32768,
    ));
    let input = set(&mut r, &[3, 2, 1]);
    r.renew(input, SET).unwrap();
    let baseline = (r.live_values(), r.charged_bytes());
    for _ in 0..1000 {
        r.enter().unwrap();
        let sorted = r.collection(10, &[(input, SET)], IL).unwrap();
        assert_eq!(integer_values(&mut r, sorted), expected(&[1, 2, 3]));
        let duplicate = r.collection(1, &[(sorted, IL)], SET).unwrap();
        assert!(r.record_equal(input, duplicate).unwrap());
        r.leave(0, 2).unwrap();
        assert_eq!((r.live_values(), r.charged_bytes()), baseline);
    }
}
