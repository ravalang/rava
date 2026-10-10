//! The closed String bridge preserves declared results, owned values and rollback.
use num_bigint::BigInt;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE as R, Runtime, RuntimeError,
    VARIANT_KIND_BASE as V,
};

const NAT: u32 = R;
const INDEX: u32 = R + 1;
const SCALAR: u32 = R + 2;
const GRAPHEME: u32 = R + 3;
const REVERSED: u32 = R + 4;
const OUTSIDE: u32 = R + 5;
const SEARCH_OUTSIDE: u32 = R + 6;
const LINK: u32 = R + 7;
const OPTIONAL_STRING: u32 = V;
const RANGE_ISSUE: u32 = V + 1;
const SLICE_RESULT: u32 = V + 2;
const STRING_LIST: u32 = V + 3;
const OPTIONAL_RANGE: u32 = V + 4;
const SEARCH_ISSUE: u32 = V + 5;
const SEARCH_RESULT: u32 = V + 6;
const FORM: u32 = V + 7;

fn record_schema(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)], role: u32) {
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
    metadata(r, kind, role, name);
}
fn variant_schema(r: &mut Runtime, kind: u32, name: &str, cases: &[(&str, u32)], role: u32) {
    r.variant_schema_begin(kind, cases.len()).unwrap();
    for c in name.chars() {
        r.variant_schema_name(kind, None, c as u32).unwrap();
    }
    for (i, (name, ty)) in cases.iter().enumerate() {
        r.variant_schema_case(kind, i, *ty).unwrap();
        for c in name.chars() {
            r.variant_schema_name(kind, Some(i), c as u32).unwrap();
        }
    }
    metadata(r, kind, role, name);
}
fn metadata(r: &mut Runtime, kind: u32, role: u32, name: &str) {
    r.type_role(kind, role).unwrap();
    if let Some(name) = name.strip_prefix("Rava.String.") {
        r.type_nominal(
            kind,
            rava_core::NominalIdentity {
                declaration: rava_source::identity::SymbolKey {
                    module: rava_source::identity::ModuleIdentity::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain: "Rava.String".into(),
                    },
                    kind: if kind >= V {
                        rava_source::identity::SymbolKind::Variant
                    } else {
                        rava_source::identity::SymbolKind::Record
                    },
                    name: vec![name.into()],
                },
                arguments: vec![],
                public: true,
            },
        )
        .unwrap();
    }
    for c in name.chars() {
        r.type_label(kind, c as u32).unwrap();
    }
}
fn fixture(heap: usize, steps: Option<u64>) -> Runtime {
    let mut r = Runtime::with_heap_budget(
        Limits {
            values: 100_000,
            frames: 8,
            bits: 4096,
            steps,
        },
        heap,
    );
    record_schema(&mut r, NAT, "Nat", &[("value", 0)], 6);
    record_schema(&mut r, INDEX, "Index", &[("value", NAT)], 7);
    for (kind, name) in [
        (SCALAR, "ScalarRange"),
        (GRAPHEME, "GraphemeRange"),
        (REVERSED, "ReversedStringRange"),
    ] {
        record_schema(
            &mut r,
            kind,
            &format!("Rava.String.{name}"),
            &[("start", INDEX), ("until", INDEX)],
            0,
        );
    }
    record_schema(
        &mut r,
        OUTSIDE,
        "Rava.String.OutsideStringRange",
        &[("start", INDEX), ("until", INDEX), ("length", NAT)],
        0,
    );
    record_schema(
        &mut r,
        SEARCH_OUTSIDE,
        "Rava.String.OutsideStringSearch",
        &[("start", INDEX), ("length", NAT)],
        0,
    );
    record_schema(
        &mut r,
        LINK,
        "StringLink",
        &[("left", 4), ("right", STRING_LIST)],
        3,
    );
    variant_schema(
        &mut r,
        OPTIONAL_STRING,
        "OptionString",
        &[("Present", 4), ("Absent", NO_PAYLOAD)],
        1,
    );
    variant_schema(
        &mut r,
        RANGE_ISSUE,
        "Rava.String.StringRangeIssue",
        &[("ReversedRange", REVERSED), ("OutsideString", OUTSIDE)],
        0,
    );
    variant_schema(
        &mut r,
        SLICE_RESULT,
        "SliceResult",
        &[("Perfect", 4), ("Imperfect", RANGE_ISSUE)],
        2,
    );
    variant_schema(
        &mut r,
        STRING_LIST,
        "StringList",
        &[("Empty", NO_PAYLOAD), ("Cons", LINK)],
        4,
    );
    variant_schema(
        &mut r,
        OPTIONAL_RANGE,
        "OptionRange",
        &[("Present", SCALAR), ("Absent", NO_PAYLOAD)],
        1,
    );
    variant_schema(
        &mut r,
        SEARCH_ISSUE,
        "Rava.String.StringSearchIssue",
        &[("SearchStartOutsideString", SEARCH_OUTSIDE)],
        0,
    );
    variant_schema(
        &mut r,
        SEARCH_RESULT,
        "SearchResult",
        &[("Perfect", OPTIONAL_RANGE), ("Imperfect", SEARCH_ISSUE)],
        2,
    );
    variant_schema(
        &mut r,
        FORM,
        "Rava.String.NormalizationForm",
        &[
            ("NFC", NO_PAYLOAD),
            ("NFD", NO_PAYLOAD),
            ("NFKC", NO_PAYLOAD),
            ("NFKD", NO_PAYLOAD),
        ],
        0,
    );
    r.enter().unwrap();
    r
}
fn runtime() -> Runtime {
    fixture(64 * 1024 * 1024, None)
}
fn record(r: &mut Runtime, kind: u32, fields: &[(Handle, u32)]) -> Handle {
    let value = r.start_record(kind).unwrap();
    for (i, (field, kind)) in fields.iter().enumerate() {
        r.record_set(value, i, *field, *kind).unwrap();
    }
    r.seal_record(value).unwrap()
}
fn index(r: &mut Runtime, value: impl Into<BigInt>) -> Handle {
    let value = r.allocate(value.into()).unwrap();
    let nat = record(r, NAT, &[(value, 0)]);
    record(r, INDEX, &[(nat, NAT)])
}
fn range(r: &mut Runtime, kind: u32, start: impl Into<BigInt>, until: impl Into<BigInt>) -> Handle {
    let start = index(r, start);
    let until = index(r, until);
    record(r, kind, &[(start, INDEX), (until, INDEX)])
}
fn natural(r: &mut Runtime, value: Handle) -> BigInt {
    let value = r.project_record(value, NAT, 0, 0).unwrap();
    r.get(value).unwrap().clone()
}
fn coordinate(r: &mut Runtime, value: Handle) -> BigInt {
    let value = r.project_record(value, INDEX, 0, NAT).unwrap();
    natural(r, value)
}
fn option_string(r: &mut Runtime, value: Handle) -> Option<String> {
    if r.is_variant_case(value, OPTIONAL_STRING, 1).unwrap() {
        None
    } else {
        let value = r.variant_payload(value, OPTIONAL_STRING, 0, 4).unwrap();
        Some(r.get_string(value).unwrap().to_owned())
    }
}
fn string_list(r: &mut Runtime, mut value: Handle) -> Vec<String> {
    let mut result = vec![];
    while r.is_variant_case(value, STRING_LIST, 1).unwrap() {
        let pair = r.variant_payload(value, STRING_LIST, 1, LINK).unwrap();
        let head = r.project_record(pair, LINK, 0, 4).unwrap();
        result.push(r.get_string(head).unwrap().to_owned());
        value = r.project_record(pair, LINK, 1, STRING_LIST).unwrap();
    }
    result
}
fn search(r: &mut Runtime, source: Handle, needle: Handle, start: Handle) -> Handle {
    r.collection(
        128,
        &[(source, 4), (needle, 4), (start, INDEX)],
        SEARCH_RESULT,
    )
    .unwrap()
}
fn search_range(r: &mut Runtime, value: Handle) -> Option<(BigInt, BigInt)> {
    let option = r
        .variant_payload(value, SEARCH_RESULT, 0, OPTIONAL_RANGE)
        .unwrap();
    if r.is_variant_case(option, OPTIONAL_RANGE, 1).unwrap() {
        return None;
    }
    let value = r
        .variant_payload(option, OPTIONAL_RANGE, 0, SCALAR)
        .unwrap();
    let start = r.project_record(value, SCALAR, 0, INDEX).unwrap();
    let until = r.project_record(value, SCALAR, 1, INDEX).unwrap();
    Some((coordinate(r, start), coordinate(r, until)))
}

#[test]
fn counts_and_selections_use_the_declared_units_and_owned_results() {
    for (source, counts) in [("", [0, 0, 0]), ("e\u{301}\r\n🇦🇴", [13, 6, 3])] {
        let mut r = runtime();
        let input = r.allocate_string(source.into()).unwrap();
        for (code, expected) in (117..=119).zip(counts) {
            let count = r.collection(code, &[(input, 4)], NAT).unwrap();
            assert_eq!(natural(&mut r, count), BigInt::from(expected));
        }
        for (code, pieces) in [
            (
                120,
                if source.is_empty() {
                    vec![]
                } else {
                    vec!["e", "\u{301}", "\r", "\n", "🇦", "🇴"]
                },
            ),
            (
                121,
                if source.is_empty() {
                    vec![]
                } else {
                    vec!["e\u{301}", "\r\n", "🇦🇴"]
                },
            ),
        ] {
            for (i, expected) in pieces.iter().enumerate() {
                let at = index(&mut r, i);
                let output = r
                    .collection(code, &[(input, 4), (at, INDEX)], OPTIONAL_STRING)
                    .unwrap();
                assert_eq!(option_string(&mut r, output).as_deref(), Some(*expected));
            }
            for at in [BigInt::from(pieces.len()), BigInt::from(1u8) << 2048] {
                let at = index(&mut r, at);
                let output = r
                    .collection(code, &[(input, 4), (at, INDEX)], OPTIONAL_STRING)
                    .unwrap();
                assert_eq!(option_string(&mut r, output), None);
            }
        }
        assert_eq!(r.get_string(input).unwrap(), source);
    }
    let mut r = runtime();
    let input = r
        .allocate_string(format!("e{}", "\u{301}".repeat(20_000)))
        .unwrap();
    let at = index(&mut r, 0);
    let output = r
        .collection(120, &[(input, 4), (at, INDEX)], OPTIONAL_STRING)
        .unwrap();
    r.leave(output, OPTIONAL_STRING).unwrap();
    assert_eq!(r.live_values(), 2);
    assert_eq!(r.charged_bytes(), 290); // Option header and one owned scalar String.
}

#[test]
fn slices_validate_order_before_bounds_and_preserve_huge_indexes() {
    for (code, kind, length, expected) in
        [(122, SCALAR, 2, "\u{301}"), (123, GRAPHEME, 1, "e\u{301}")]
    {
        let mut r = runtime();
        let input = r.allocate_string("e\u{301}".into()).unwrap();
        let bounds = range(&mut r, kind, if code == 122 { 1 } else { 0 }, length);
        let result = r
            .collection(code, &[(input, 4), (bounds, kind)], SLICE_RESULT)
            .unwrap();
        let value = r.variant_payload(result, SLICE_RESULT, 0, 4).unwrap();
        assert_eq!(r.get_string(value).unwrap(), expected);
        let equal = range(&mut r, kind, length, length);
        let result = r
            .collection(code, &[(input, 4), (equal, kind)], SLICE_RESULT)
            .unwrap();
        let value = r.variant_payload(result, SLICE_RESULT, 0, 4).unwrap();
        assert_eq!(r.get_string(value).unwrap(), "");
        let huge: BigInt = BigInt::from(1u8) << 2048usize;
        for (start, until, case, payload) in [
            (huge.clone(), BigInt::from(length + 1), 0, REVERSED),
            (huge.clone(), huge.clone(), 1, OUTSIDE),
            (BigInt::from(0), BigInt::from(length + 1), 1, OUTSIDE),
        ] {
            let bounds = range(&mut r, kind, start.clone(), until.clone());
            let result = r
                .collection(code, &[(input, 4), (bounds, kind)], SLICE_RESULT)
                .unwrap();
            let issue = r
                .variant_payload(result, SLICE_RESULT, 1, RANGE_ISSUE)
                .unwrap();
            let value = r
                .variant_payload(issue, RANGE_ISSUE, case, payload)
                .unwrap();
            let actual_start = r.project_record(value, payload, 0, INDEX).unwrap();
            let actual_until = r.project_record(value, payload, 1, INDEX).unwrap();
            assert_eq!(coordinate(&mut r, actual_start), start);
            assert_eq!(coordinate(&mut r, actual_until), until);
            if case == 1 {
                let actual_length = r.project_record(value, payload, 2, NAT).unwrap();
                assert_eq!(natural(&mut r, actual_length), BigInt::from(length));
            }
        }
    }
}

#[test]
fn segment_lists_reconstruct_values_and_words_apply_the_property_policy() {
    for source in [
        "",
        "\0\u{ffff}\u{10ffff}",
        "e\u{301}\r\n🇦🇴👩\u{200d}👩",
        "क्\u{301}क",
        "\u{301}",
        " hello, world! ",
    ] {
        for code in 124..=126 {
            let mut r = runtime();
            let input = r.allocate_string(source.into()).unwrap();
            let value = r.collection(code, &[(input, 4)], STRING_LIST).unwrap();
            let pieces = string_list(&mut r, value);
            assert!(pieces.iter().all(|s| !s.is_empty()));
            assert_eq!(pieces.concat(), source);
            assert_eq!(r.get_string(input).unwrap(), source);
        }
    }
    for (source, expected) in [
        ("", vec![]),
        (" !.,\u{301}", vec![]),
        ("² Ⅳ 2 café", vec!["Ⅳ", "2", "café"]),
    ] {
        let mut r = runtime();
        let input = r.allocate_string(source.into()).unwrap();
        let result = r.collection(127, &[(input, 4)], STRING_LIST).unwrap();
        assert_eq!(string_list(&mut r, result), expected);
    }
}

#[test]
fn exact_search_returns_reusable_scalar_coordinates_and_declared_failures() {
    for (source, pattern, start, expected) in [
        ("banana", "ana", 0, Some((1, 4))),
        ("banana", "ana", 2, Some((3, 6))),
        ("e\u{301}", "\u{301}", 0, Some((1, 2))),
        ("é", "e\u{301}", 0, None),
        ("abc", "", 3, Some((3, 3))),
        ("", "", 0, Some((0, 0))),
        ("", "a", 0, None),
        ("abc", "a", 3, None),
        ("\0a\u{ffff}", "\0", 0, Some((0, 1))),
    ] {
        let mut r = runtime();
        let input = r.allocate_string(source.into()).unwrap();
        let needle = r.allocate_string(pattern.into()).unwrap();
        let at = index(&mut r, start);
        let result = search(&mut r, input, needle, at);
        let actual = search_range(&mut r, result);
        assert_eq!(
            actual,
            expected.map(|(a, b)| (BigInt::from(a), BigInt::from(b)))
        );
        if let Some((start, until)) = actual {
            let bounds = range(&mut r, SCALAR, start, until);
            let result = r
                .collection(122, &[(input, 4), (bounds, SCALAR)], SLICE_RESULT)
                .unwrap();
            let value = r.variant_payload(result, SLICE_RESULT, 0, 4).unwrap();
            assert_eq!(r.get_string(value).unwrap(), pattern);
        }
        for invalid in [
            BigInt::from(source.chars().count() + 1),
            BigInt::from(1u8) << 2048,
        ] {
            let at = index(&mut r, invalid.clone());
            let result = search(&mut r, input, needle, at);
            let issue = r
                .variant_payload(result, SEARCH_RESULT, 1, SEARCH_ISSUE)
                .unwrap();
            let payload = r
                .variant_payload(issue, SEARCH_ISSUE, 0, SEARCH_OUTSIDE)
                .unwrap();
            let actual = r.project_record(payload, SEARCH_OUTSIDE, 0, INDEX).unwrap();
            assert_eq!(coordinate(&mut r, actual), invalid);
            let length = r.project_record(payload, SEARCH_OUTSIDE, 1, NAT).unwrap();
            assert_eq!(
                natural(&mut r, length),
                BigInt::from(source.chars().count())
            );
        }
    }
}

#[test]
fn explicit_normalization_and_default_casing_preserve_original_values() {
    for source in ["", "éﬃ"] {
        let mut r = runtime();
        let input = r.allocate_string(source.into()).unwrap();
        for (form, expected) in ["éﬃ", "e\u{301}ﬃ", "éffi", "e\u{301}ffi"]
            .iter()
            .enumerate()
        {
            let selected = r.new_variant(FORM, form, 0, NO_PAYLOAD).unwrap();
            let output = r
                .collection(129, &[(input, 4), (selected, FORM)], 4)
                .unwrap();
            assert_eq!(
                r.get_string(output).unwrap(),
                if source.is_empty() { "" } else { expected }
            );
            let again = r
                .collection(129, &[(output, 4), (selected, FORM)], 4)
                .unwrap();
            assert_eq!(r.get_string(again).unwrap(), r.get_string(output).unwrap());
        }
        assert_eq!(r.get_string(input).unwrap(), source);
    }
    for source in ["", "Straße ΟΣ İ"] {
        let mut r = runtime();
        let input = r.allocate_string(source.into()).unwrap();
        for (code, expected) in [
            (130, "STRASSE ΟΣ İ"),
            (131, "straße ος i\u{307}"),
            (132, "strasse οσ i\u{307}"),
        ] {
            let output = r.collection(code, &[(input, 4)], 4).unwrap();
            assert_eq!(
                r.get_string(output).unwrap(),
                if source.is_empty() { "" } else { expected }
            );
        }
        assert_eq!(r.get_string(input).unwrap(), source);
    }
}

#[test]
fn failed_list_construction_charges_headers_and_rolls_back_partial_values() {
    // The 130-byte input and 130-byte output fit; a nonempty List also needs
    // its Empty, Cons and pair headers, plus range/handle scratch.
    for code in 124..=127 {
        let mut r = fixture(800, None);
        let input = r.allocate_string("a".into()).unwrap();
        let charge = r.charged_bytes();
        let live = r.live_values();
        assert!(matches!(
            r.collection(code, &[(input, 4)], STRING_LIST),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(r.charged_bytes(), charge);
        assert_eq!(r.live_values(), live);
        assert_eq!(r.get_string(input).unwrap(), "a");
    }
}

#[test]
fn work_scratch_and_expansion_faults_leave_inputs_and_heap_unchanged() {
    for code in [118, 119, 124, 125, 126, 127, 130, 131, 132] {
        let mut r = fixture(64 * 1024 * 1024, Some(64));
        let source = format!("a{}", "\u{301}".repeat(4096));
        let input = r.allocate_string(source.clone()).unwrap();
        let out = if code < 120 {
            NAT
        } else if code < 128 {
            STRING_LIST
        } else {
            4
        };
        let charge = r.charged_bytes();
        assert!(matches!(
            r.collection(code, &[(input, 4)], out),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(r.live_values(), 1);
        assert_eq!(r.charged_bytes(), charge);
        assert_eq!(r.get_string(input).unwrap(), source);
    }
    for code in [130, 132] {
        let mut r = runtime();
        let source = "ΐ".repeat(175_000);
        let input = r.allocate_string(source.clone()).unwrap();
        let charge = r.charged_bytes();
        assert_eq!(
            r.collection(code, &[(input, 4)], 4),
            Err(RuntimeError::budget(
                "String bytes",
                1_048_576,
                Some(1_048_578)
            ))
        );
        assert_eq!(r.live_values(), 1);
        assert_eq!(r.charged_bytes(), charge);
        assert_eq!(r.get_string(input).unwrap(), source);
    }
    let mut r = fixture(300, None);
    let input = r.allocate_string("ΟΣΟΣΟΣΟΣΟΣ".into()).unwrap();
    let charge = r.charged_bytes();
    assert!(matches!(
        r.collection(131, &[(input, 4)], 4),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!(r.live_values(), 1);
    assert_eq!(r.charged_bytes(), charge);
}

#[test]
fn empty_slices_accept_only_zero_bounds_with_reversal_precedence() {
    for (code, kind) in [(122, SCALAR), (123, GRAPHEME)] {
        let mut r = runtime();
        let input = r.allocate_string(String::new()).unwrap();
        let bounds = range(&mut r, kind, 0, 0);
        let result = r
            .collection(code, &[(input, 4), (bounds, kind)], SLICE_RESULT)
            .unwrap();
        let value = r.variant_payload(result, SLICE_RESULT, 0, 4).unwrap();
        assert_eq!(r.get_string(value).unwrap(), "");
        for (start, until, expected) in [(1, 0, 0), (0, 1, 1), (1, 1, 1)] {
            let bounds = range(&mut r, kind, start, until);
            let result = r
                .collection(code, &[(input, 4), (bounds, kind)], SLICE_RESULT)
                .unwrap();
            let issue = r
                .variant_payload(result, SLICE_RESULT, 1, RANGE_ISSUE)
                .unwrap();
            assert!(r.is_variant_case(issue, RANGE_ISSUE, expected).unwrap());
        }
    }
}

#[test]
fn coordinate_and_normalization_faults_restore_allocations() {
    for code in [120, 121, 122, 123, 128, 129] {
        let mut r = fixture(64 * 1024 * 1024, Some(64));
        let source = format!("a{}", "\u{301}".repeat(4096));
        let input = r.allocate_string(source.clone()).unwrap();
        let (args, out) = match code {
            120 | 121 => {
                let at = index(&mut r, 0);
                (vec![(input, 4), (at, INDEX)], OPTIONAL_STRING)
            }
            122 | 123 => {
                let kind = if code == 122 { SCALAR } else { GRAPHEME };
                let bounds = range(&mut r, kind, 0, 1);
                (vec![(input, 4), (bounds, kind)], SLICE_RESULT)
            }
            128 => {
                let needle = r.allocate_string("a".into()).unwrap();
                let at = index(&mut r, 0);
                (vec![(input, 4), (needle, 4), (at, INDEX)], SEARCH_RESULT)
            }
            _ => {
                let form = r.new_variant(FORM, 1, 0, NO_PAYLOAD).unwrap();
                (vec![(input, 4), (form, FORM)], 4)
            }
        };
        let charge = r.charged_bytes();
        let live = r.live_values();
        assert!(matches!(
            r.collection(code, &args, out),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(r.charged_bytes(), charge);
        assert_eq!(r.live_values(), live);
        assert_eq!(r.get_string(input).unwrap(), source);
    }
    // A constant-time byte count still allocates the existing Nat carrier.
    let mut r = fixture(300, None);
    let input = r.allocate_string(String::new()).unwrap();
    let charge = r.charged_bytes();
    assert!(matches!(
        r.collection(117, &[(input, 4)], NAT),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!(r.charged_bytes(), charge);
    assert_eq!(r.live_values(), 1);
    assert_eq!(r.get_string(input).unwrap(), "");
}

#[test]
fn reversed_range_result_does_not_traverse_the_input() {
    for (code, kind) in [(122, SCALAR), (123, GRAPHEME)] {
        let mut r = fixture(64 * 1024 * 1024, Some(64));
        let input = r.allocate_string("a".repeat(4096)).unwrap();
        let huge: BigInt = BigInt::from(1u8) << 2048usize;
        let bounds = range(&mut r, kind, huge, 4097);
        let result = r
            .collection(code, &[(input, 4), (bounds, kind)], SLICE_RESULT)
            .unwrap();
        let issue = r
            .variant_payload(result, SLICE_RESULT, 1, RANGE_ISSUE)
            .unwrap();
        assert!(r.is_variant_case(issue, RANGE_ISSUE, 0).unwrap());
    }
}
