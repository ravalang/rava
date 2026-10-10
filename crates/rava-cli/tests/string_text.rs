//! `Rava.String`'s text operations on both engines (Design 72 tests 2–5, 10,
//! 11 and 13). Expected values come from sources
//! independent of the kernels: Rust's `str` methods, whose `split`,
//! `split_once`, `replace` and `replacen` follow the same matching rule, the
//! empty needle included; the pinned `CaseFolding.txt`; and values written
//! out by hand.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use std::fs;
use strings::*;

/// The matching rule's corpus (Design 72 test 2): an empty needle, an empty
/// input, both, the needle equal to the input, overlapping candidates, a
/// needle inside a grapheme, composed against decomposed spellings both
/// ways, NUL inside both, and ordinary and case-sensitive cases.
const CORPUS: [(&str, &str); 12] = [
    ("abc", ""),
    ("", ","),
    ("", ""),
    ("abc", "abc"),
    ("aaa", "aa"),
    ("xyxyx", "xyx"),
    ("e\u{301}x", "\u{301}"),
    ("\u{e9}", "e\u{301}"),
    ("e\u{301}", "\u{e9}"),
    ("a\0b\0", "\0"),
    ("a,b,,c,", ","),
    ("Stra\u{df}e", "SS"),
];

/// A needle received at run time: the value with one trailing space added
/// by the caller and removed here.
const RECEIVED: &str = "def received(value of String) ret String =
  return call Strings.trim trailing whitespace(from: value)
";

#[test]
fn every_substring_operation_follows_one_matching_rule_on_both_engines() {
    let mut cases = Vec::new();
    let empty_needle = "imperfect with Strings.NeedleIssue.EmptyNeedle".to_string();
    for (text, needle) in CORPUS {
        let (t, n) = (literal(text), literal(needle));
        let received = format!("call received(value: {})", literal(&format!("{needle} ")));
        let label = |operation: &str| format!("{operation} {text:?} {needle:?}");
        let split = text.split(needle).collect::<Vec<_>>();
        let replaced = text.replace(needle, "-");
        let dash = literal("-");
        let mut add = |name: &str, expression: String| cases.push((label(name), expression));
        add(
            "split string",
            equal(
                call("split string", &[("of", &t), ("separator", &n)]),
                list(&split),
            ),
        );
        // The same needle received at run time gives the same result.
        add(
            "split string, needle received",
            equal(
                call("split string", &[("of", &t), ("separator", &received)]),
                list(&split),
            ),
        );
        add(
            "split string once",
            equal(
                call("split string once", &[("of", &t), ("separator", &n)]),
                text.split_once(needle)
                    .map_or("absent".into(), |(before, after)| {
                        format!("present with ({}, {})", literal(before), literal(after))
                    }),
            ),
        );
        add(
            "replace all",
            equal(
                call(
                    "replace all",
                    &[("in", &t), ("matching", &n), ("with", &dash)],
                ),
                literal(&replaced),
            ),
        );
        add(
            "replace all, needle received",
            equal(
                call(
                    "replace all",
                    &[("in", &t), ("matching", &received), ("with", &dash)],
                ),
                literal(&replaced),
            ),
        );
        add(
            "replace first",
            equal(
                call(
                    "replace first",
                    &[("in", &t), ("matching", &n), ("with", &literal("+"))],
                ),
                literal(&text.replacen(needle, "+", 1)),
            ),
        );
        add(
            "remove prefix",
            equal(
                call("remove prefix", &[("from", &t), ("prefix", &n)]),
                option(text.strip_prefix(needle)),
            ),
        );
        add(
            "remove suffix",
            equal(
                call("remove suffix", &[("from", &t), ("suffix", &n)]),
                option(text.strip_suffix(needle)),
            ),
        );
        add(
            "has prefix",
            equal(
                call("has prefix", &[("in", &t), ("prefix", &n)]),
                text.starts_with(needle).to_string(),
            ),
        );
        add(
            "has suffix",
            equal(
                call("has suffix", &[("in", &t), ("suffix", &n)]),
                text.ends_with(needle).to_string(),
            ),
        );
        add(
            "contains substring",
            equal(
                call("contains substring", &[("in", &t), ("matching", &n)]),
                text.contains(needle).to_string(),
            ),
        );
        // Joining the pieces with the same separator reproduces the input.
        add(
            "join strings of split string",
            equal(
                call(
                    "join strings",
                    &[
                        (
                            "in",
                            &call("split string", &[("of", &t), ("separator", &n)]),
                        ),
                        ("separator", &n),
                    ],
                ),
                t.clone(),
            ),
        );
        add(
            "checked split string",
            equal(
                call("checked split string", &[("of", &t), ("separator", &n)]),
                if needle.is_empty() {
                    empty_needle.clone()
                } else {
                    format!("perfect with {}", list(&split))
                },
            ),
        );
        add(
            "checked replace all",
            equal(
                call(
                    "checked replace all",
                    &[("in", &t), ("matching", &n), ("with", &dash)],
                ),
                if needle.is_empty() {
                    empty_needle.clone()
                } else {
                    format!("perfect with {}", literal(&replaced))
                },
            ),
        );
    }
    checks(&Fixture::new(), RECEIVED, &cases);
}

/// The 25 scalars of Unicode 16's `White_Space` (Design 72 decision 3).
fn white_space() -> Vec<char> {
    (0x9..=0xd)
        .chain([0x20, 0x85, 0xa0, 0x1680])
        .chain(0x2000..=0x200a)
        .chain([0x2028, 0x2029, 0x202f, 0x205f, 0x3000])
        .map(|code| char::from_u32(code).unwrap())
        .collect()
}

#[test]
fn whitespace_is_white_space_and_lines_end_at_three_terminators_on_both_engines() {
    let white = white_space();
    assert_eq!(white.len(), 25);
    // Rust's `char::is_whitespace` is the same property.
    assert!(white.iter().all(|c| c.is_whitespace()));
    let kept = ['\u{200b}', '\u{feff}', '\u{180e}'];
    assert!(!kept.iter().any(|c| c.is_whitespace()));
    let mut cases = Vec::new();
    let trims = |cases: &mut Vec<(String, String)>,
                 text: &str,
                 both: &str,
                 leading: &str,
                 trailing: &str| {
        for (operation, expected) in [
            ("trim whitespace", both),
            ("trim leading whitespace", leading),
            ("trim trailing whitespace", trailing),
        ] {
            cases.push((
                format!("{operation} {text:?}"),
                equal(
                    call(operation, &[("from", &literal(text))]),
                    literal(expected),
                ),
            ));
        }
    };
    for c in &white {
        trims(&mut cases, &c.to_string(), "", "", "");
        let text = format!("{c}a{c}b{c}");
        trims(
            &mut cases,
            &text,
            &format!("a{c}b"),
            &format!("a{c}b{c}"),
            &format!("{c}a{c}b"),
        );
    }
    for k in kept {
        let text = format!("{k}a{k}");
        trims(&mut cases, &text, &text, &text, &text);
    }
    let all = white.iter().collect::<String>();
    trims(&mut cases, &all, "", "", "");
    let lines: [(&str, &[&str]); 9] = [
        ("a\r\n\nb", &["a", "", "b"]),
        ("a\r", &["a"]),
        ("\n", &[""]),
        ("", &[]),
        ("a\n\n", &["a", ""]),
        ("a\r\nb", &["a", "b"]),
        ("a\r\rb", &["a", "", "b"]),
        ("a\nb", &["a", "b"]),
        // NEL, LS, PS, VT and FF stay inside a line.
        (
            "a\u{85}\u{2028}\u{2029}\u{b}\u{c}b\n",
            &["a\u{85}\u{2028}\u{2029}\u{b}\u{c}b"],
        ),
    ];
    for (text, expected) in lines {
        cases.push((
            format!("split lines {text:?}"),
            equal(
                call("split lines", &[("of", &literal(text))]),
                list(expected),
            ),
        ));
    }
    checks(&Fixture::new(), "", &cases);
}

#[test]
fn padding_and_reversing_keep_extended_graphemes_whole_on_both_engines() {
    let flag = "\u{1f1f5}\u{1f1f9}";
    let family = "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let conjunct = "\u{915}\u{94d}\u{937}";
    let text = format!("a{flag}b\r\n{conjunct}{family}");
    let reversed = format!("{family}{conjunct}\r\nb{flag}a");
    let t = literal(&text);
    let cases = vec![
        (
            "six clusters".to_string(),
            equal(call("grapheme count", &[("of", &t)]), "6".into()),
        ),
        (
            "reverse graphemes".to_string(),
            equal(call("reverse graphemes", &[("of", &t)]), literal(&reversed)),
        ),
        (
            "reverse graphemes twice".to_string(),
            equal(
                call(
                    "reverse graphemes",
                    &[("of", &call("reverse graphemes", &[("of", &t)]))],
                ),
                t.clone(),
            ),
        ),
        (
            "reverse graphemes empty".to_string(),
            equal(call("reverse graphemes", &[("of", "\"\"")]), "\"\"".into()),
        ),
        (
            "pad start cycles its filler".to_string(),
            equal(
                call(
                    "pad start",
                    &[("value", "\"\""), ("to", "3"), ("filler", "\"ab\"")],
                ),
                "\"aba\"".into(),
            ),
        ),
        (
            "pad end keeps a family whole".to_string(),
            equal(
                call(
                    "pad end",
                    &[
                        ("value", &literal(flag)),
                        ("to", "3"),
                        ("filler", &literal(&format!("{family}x"))),
                    ],
                ),
                literal(&format!("{flag}{family}x")),
            ),
        ),
        (
            "pad start stops at a cluster boundary".to_string(),
            equal(
                call(
                    "pad start",
                    &[
                        ("value", "\"x\""),
                        ("to", "4"),
                        ("filler", &literal(&format!("{conjunct}a"))),
                    ],
                ),
                literal(&format!("{conjunct}a{conjunct}x")),
            ),
        ),
        (
            "pad end keeps CR LF whole".to_string(),
            equal(
                call(
                    "pad end",
                    &[
                        ("value", "\"\\r\\n\""),
                        ("to", "2"),
                        ("filler", "\"\\r\\n\""),
                    ],
                ),
                "\"\\r\\n\\r\\n\"".into(),
            ),
        ),
        (
            "pad start with an empty filler".to_string(),
            equal(
                call(
                    "pad start",
                    &[("value", "\"abc\""), ("to", "9"), ("filler", "\"\"")],
                ),
                "\"abc\"".into(),
            ),
        ),
        (
            "pad end at its target".to_string(),
            equal(
                call(
                    "pad end",
                    &[("value", "\"abc\""), ("to", "3"), ("filler", "\".\"")],
                ),
                "\"abc\"".into(),
            ),
        ),
        (
            "pad end above its target".to_string(),
            equal(
                call(
                    "pad end",
                    &[("value", "\"abc\""), ("to", "2"), ("filler", "\".\"")],
                ),
                "\"abc\"".into(),
            ),
        ),
        (
            "pad end counts clusters, not scalars".to_string(),
            equal(
                call(
                    "pad end",
                    &[
                        ("value", &literal(conjunct)),
                        ("to", "2"),
                        ("filler", "\".\""),
                    ],
                ),
                literal(&format!("{conjunct}.")),
            ),
        ),
        (
            "repeat string".to_string(),
            equal(
                call(
                    "repeat string",
                    &[("value", &literal(flag)), ("times", "3")],
                ),
                literal(&flag.repeat(3)),
            ),
        ),
        (
            "repeat string zero times".to_string(),
            equal(
                call("repeat string", &[("value", "\"ab\""), ("times", "0")]),
                "\"\"".into(),
            ),
        ),
        (
            "repeat empty string".to_string(),
            equal(
                call(
                    "repeat string",
                    &[("value", "\"\""), ("times", "1180591620717411303424")],
                ),
                "\"\"".into(),
            ),
        ),
        (
            "join strings".to_string(),
            equal(
                call(
                    "join strings",
                    &[("in", "[\"a\", \"\", \"b\"]"), ("separator", "\", \"")],
                ),
                "\"a, , b\"".into(),
            ),
        ),
        (
            "join one string".to_string(),
            equal(
                call(
                    "join strings",
                    &[("in", "[\"a\"]"), ("separator", "\", \"")],
                ),
                "\"a\"".into(),
            ),
        ),
    ];
    checks(&Fixture::new(), "", &cases);
}

#[test]
fn case_insensitive_search_reports_original_scalar_ranges_on_both_engines() {
    let find = |text: &str, needle: &str, start: usize, expected: String| {
        (
            format!("find ignoring case {text:?} {needle:?} from {start}"),
            equal(
                call(
                    "find ignoring case",
                    &[
                        ("in", &literal(text)),
                        ("matching", &literal(needle)),
                        ("starting", &index(start)),
                    ],
                ),
                expected,
            ),
        )
    };
    let found = |start, until| format!("perfect with present with {}", range(start, until));
    let none = || "perfect with absent".to_string();
    let equal_case = |left: &str, right: &str, expected: bool| {
        (
            format!("equal ignoring case {left:?} {right:?}"),
            equal(
                call(
                    "equal ignoring case",
                    &[("left", &literal(left)), ("right", &literal(right))],
                ),
                expected.to_string(),
            ),
        )
    };
    let cases = vec![
        find("Stra\u{df}e", "strasse", 0, found(0, 6)),
        find("Stra\u{df}e", "STRASSE", 0, found(0, 6)),
        // The folded end of `stras` falls between the two `s` of `ß`.
        find("Stra\u{df}e", "stras", 0, none()),
        find("\u{df}", "SS", 0, found(0, 1)),
        find("\u{df}", "ss", 0, found(0, 1)),
        // U+01F0 folds to two scalars and is found only as a whole.
        find("x\u{1f0}y", "J\u{30c}", 0, found(1, 2)),
        find("\u{1f0}", "j", 0, none()),
        find("\u{1f0}", "\u{30c}", 0, none()),
        find("abcABC", "ABC", 1, found(3, 6)),
        find("abc", "", 2, found(2, 2)),
        find("abc", "x", 3, none()),
        find(
            "abc",
            "a",
            4,
            format!(
                "imperfect with Strings.StringSearchIssue.SearchStartOutsideString with Strings.OutsideStringSearch {{start: {}, length: 3}}",
                index(4)
            ),
        ),
        // No normalization: a composed and a decomposed spelling differ.
        find("\u{e9}", "E\u{301}", 0, none()),
        equal_case("\u{df}", "SS", true),
        equal_case("Stra\u{df}e", "STRASSE", true),
        equal_case("", "", true),
        equal_case("a", "b", false),
        equal_case("\u{e9}", "e\u{301}", false),
        equal_case("ab", "a", false),
    ];
    checks(&Fixture::new(), "", &cases);
}

/// Every whole-string pair of Unicode 16's `CaseFolding.txt`, statuses C and
/// F: a scalar and its full folding.
fn case_folding() -> Vec<(String, String)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../stdlib/unicode/16.0.0/CaseFolding.txt"
    );
    let scalar = |hex: &str| char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap();
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .filter_map(|line| {
            let fields = line.split(';').map(str::trim).collect::<Vec<_>>();
            matches!(fields[1], "C" | "F").then(|| {
                (
                    scalar(fields[0]).to_string(),
                    fields[2].split(' ').map(scalar).collect(),
                )
            })
        })
        .collect()
}

#[test]
fn case_folding_operations_agree_on_the_case_folding_corpus_on_both_engines() {
    let corpus = case_folding();
    assert!(corpus.len() > 1_400, "{}", corpus.len());
    // `equal ignoring case`, `find ignoring case` over the whole String and
    // the equality of two `fold string case` results agree on every pair.
    let definitions = "def agree(text of String, needle of String) ret Bool =
  let whole be (call Strings.find ignoring case(in: text, matching: needle, starting: call index(value: 0))) == (perfect with present with Strings.ScalarRange {start: call index(value: 0), until: call index(value: 1)})
  let folded be (call Strings.fold string case(from: text)) == (call Strings.fold string case(from: needle))
  return call Strings.equal ignoring case(left: text, right: needle) and whole and folded
";
    let cases = corpus
        .iter()
        .map(|(text, folded)| {
            (
                format!("{text:?} folds to {folded:?}"),
                format!(
                    "call agree(text: {}, needle: {})",
                    literal(text),
                    literal(folded)
                ),
            )
        })
        .collect::<Vec<_>>();
    checks(&Fixture::new(), definitions, &cases);
}

/// A String of `count` copies of `scalar`, built at run time.
fn repeated(scalar: &str, count: usize) -> String {
    call(
        "repeat string",
        &[("value", &literal(scalar)), ("times", &count.to_string())],
    )
}

#[test]
fn outputs_beyond_the_ceiling_stop_before_work_on_both_engines() {
    let fixture = Fixture::new();
    let program = |result: &str, expression: String| {
        format!(
            "domain App\nimport Rava.String as Strings\ndef main() ret {result} =\n  return {expression}\n"
        )
    };
    // 2^70 repetitions, an expansion past the ceiling, and padding to 2^40
    // graphemes each fault on `String bytes`.
    for expression in [
        call(
            "repeat string",
            &[("value", "\"ab\""), ("times", "1180591620717411303424")],
        ),
        call(
            "replace all",
            &[
                ("in", &repeated("a", 1_048_576)),
                ("matching", "\"a\""),
                ("with", "\"bb\""),
            ],
        ),
        call(
            "pad start",
            &[
                ("value", "\"abc\""),
                ("to", "1099511627776"),
                ("filler", "\" \""),
            ],
        ),
    ] {
        refused(
            fixture.both(&program("String", expression), Default::default(), &[]),
            "String bytes",
        );
    }
    // At the ceiling: a 1 MiB input whose needle does not occur, a join of
    // exactly 1,048,576 bytes, an input replaced by itself as `matching`
    // with a 1 MiB `with`, and two 1 MiB inputs of U+0130 compared ignoring
    // case, although each folding would be 1.5 MiB. An empty filler returns
    // the value whatever `to` is.
    let large = repeated("a", 1_048_576);
    let cases = vec![
        (
            "replace all with no match at the ceiling".to_string(),
            equal(
                call(
                    "utf8 byte count",
                    &[(
                        "of",
                        &call(
                            "replace all",
                            &[("in", &large), ("matching", "\"b\""), ("with", "\"c\"")],
                        ),
                    )],
                ),
                "1048576".into(),
            ),
        ),
        (
            "join strings of exactly the ceiling".to_string(),
            equal(
                call(
                    "utf8 byte count",
                    &[(
                        "of",
                        &call(
                            "join strings",
                            &[
                                (
                                    "in",
                                    &format!(
                                        "[{}, {}]",
                                        repeated("a", 524_288),
                                        repeated("b", 524_287)
                                    ),
                                ),
                                ("separator", "\"c\""),
                            ],
                        ),
                    )],
                ),
                "1048576".into(),
            ),
        ),
        (
            "replace all of the whole input at the ceiling".to_string(),
            equal(
                call(
                    "replace all",
                    &[
                        ("in", &large),
                        ("matching", &large),
                        ("with", &repeated("b", 1_048_576)),
                    ],
                ),
                repeated("b", 1_048_576),
            ),
        ),
        (
            "equal ignoring case past the folded ceiling".to_string(),
            call(
                "equal ignoring case",
                &[
                    ("left", &repeated("\u{130}", 524_288)),
                    ("right", &repeated("\u{130}", 524_288)),
                ],
            ),
        ),
        (
            "pad start with an empty filler and a huge target".to_string(),
            equal(
                call(
                    "pad start",
                    &[
                        ("value", "\"abc\""),
                        ("to", "1099511627776"),
                        ("filler", "\"\""),
                    ],
                ),
                "\"abc\"".into(),
            ),
        ),
    ];
    checks(&fixture, "", &cases);
    // The folding the comparison avoids would not fit.
    refused(
        fixture.both(
            &program(
                "String",
                call(
                    "fold string case",
                    &[("from", &repeated("\u{130}", 524_288))],
                ),
            ),
            Default::default(),
            &[],
        ),
        "String bytes",
    );
}

#[test]
fn text_kernels_count_steps_and_follow_the_string_ceiling_setting_on_both_engines() {
    let fixture = Fixture::new();
    let program = |expression: String| {
        format!(
            "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return {expression}\n"
        )
    };
    // A kernel's byte ticks count toward the execution-step budget.
    let replaced = program(call(
        "utf8 byte count",
        &[(
            "of",
            &call(
                "replace all",
                &[
                    ("in", &repeated("a", 65_536)),
                    ("matching", "\"a\""),
                    ("with", "\"b\""),
                ],
            ),
        )],
    ));
    let mut config = rava_reference::Config::default();
    config.runtime.steps = Some(100_000);
    refused(
        fixture.both(&replaced, config, &[("RAVA_MAX_STEPS", "100000")]),
        "execution step",
    );
    for result in fixture.both(&replaced, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "65536\n");
    }
    // With the ceiling set to 2 MiB, `join strings` builds a 2 MiB String.
    let joined = program(call(
        "utf8 byte count",
        &[(
            "of",
            &call(
                "join strings",
                &[
                    (
                        "in",
                        &format!(
                            "[{}, {}]",
                            repeated("a", 1_048_576),
                            repeated("b", 1_048_576)
                        ),
                    ),
                    ("separator", "\"\""),
                ],
            ),
        )],
    ));
    let mut config = rava_reference::Config::default();
    config.budgets.string_bytes = 2_097_152;
    for result in fixture.both(&joined, config, &[("RAVA_MAX_STRING_BYTES", "2097152")]) {
        assert_eq!(result.unwrap(), "2097152\n");
    }
    refused(
        fixture.both(&joined, Default::default(), &[]),
        "String bytes",
    );
}

#[test]
fn prefix_tests_allocate_nothing_beyond_their_answer() {
    let fixture = Fixture::new();
    // The peak managed bytes of a test on a 1 MiB input stay at those of
    // building the input and counting its bytes; removing the prefix copies
    // the remainder.
    let peak = |expression: String| {
        fixture
            .reference(
                &format!(
                    "domain App\nimport Rava.String as Strings\ndef main() ret Bool =\n  let text be {}\n  return {expression}\n",
                    repeated("a", 1_048_576)
                ),
                Default::default(),
            )
            .unwrap()
            .statistics
            .maximum_heap_bytes
    };
    let counted = peak(equal(
        call("utf8 byte count", &[("of", "text")]),
        "1048576".into(),
    ));
    for operation in ["has prefix", "has suffix"] {
        let label = operation.split(' ').nth(1).unwrap();
        let tested = peak(call(operation, &[("in", "text"), (label, "\"a\"")]));
        assert!(tested <= counted, "{operation}: {tested} > {counted}");
    }
    // Only the peak matters here; the comparison is false.
    let removed = peak(equal(
        call("remove prefix", &[("from", "text"), ("prefix", "\"a\"")]),
        "absent".into(),
    ));
    assert!(removed > counted + 1_000_000, "{removed} {counted}");
}

#[test]
fn splitting_a_long_string_at_every_scalar_faults_on_the_value_budget_on_both_engines() {
    // Design 72 test 12: 1,048,577 pieces cannot fit the value budget, so the
    // split faults before building any piece rather than completing slowly.
    let fixture = Fixture::new();
    let start = std::time::Instant::now();
    refused(
        fixture.both(
            "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call size(of: call Strings.split string(of: call Strings.repeat string(value: \"a\", times: 1048576), separator: \"\"))\n",
            Default::default(),
            &[],
        ),
        "live managed values",
    );
    assert!(start.elapsed().as_secs() < 120, "{:?}", start.elapsed());
}
