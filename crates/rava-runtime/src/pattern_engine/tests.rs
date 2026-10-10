use super::*;
fn with_work<T>(f: impl FnOnce(&mut Work<'_, '_>) -> T) -> T {
    let (mut used, mut steps) = (0, 0);
    let mut memory = Meter {
        steps: &mut steps,
        maximum_steps: None,
        available: 64 * 1024 * 1024,
        scratch: 0,
        string_bytes: 1024 * 1024,
        cancellation: None,
    };
    f(&mut Work {
        memory: &mut memory,
        used: &mut used,
        maximum: 16_777_216,
    })
}
#[test]
fn unicode_search_progression_and_templates() {
    with_work(|work| {
        let p = compile("a*", work).unwrap().unwrap();
        let mut search = p.searcher(work).unwrap();
        let mut at = 0;
        let mut found = Vec::new();
        while let Some(m) = search.find("baab", at, true, work).unwrap() {
            let next = next("baab", &m);
            found.push(m);
            let Some(n) = next else {
                break;
            };
            at = n;
        }
        assert_eq!(found, [0..0, 1..3, 3..3, 4..4]);
        let p = compile(r"(?<a>\b\w+\b)", work).unwrap().unwrap();
        let mut search = p.searcher(work).unwrap();
        assert_eq!(search.find("olá!", 0, true, work).unwrap(), Some(0..4));
        assert_eq!(search.slots(), [0, 4, 0, 4]);
        let replacement = Replacement::compile("${a}:$$:${01}", &p, work)
            .unwrap()
            .unwrap();
        assert_eq!(
            replacement.parts,
            [
                Part::Group(1),
                Part::Literal(4..5),
                Part::Literal(5..6),
                Part::Literal(7..8),
                Part::Group(1)
            ]
        );
    });
}
#[test]
fn strict_pattern_and_template_failures() {
    for (source, issue) in [
        (
            r"(a)\1",
            Issue::Unsupported {
                construct: 0,
                range: 3..5,
            },
        ),
        (
            r"(?-u:a)",
            Issue::Unsupported {
                construct: 2,
                range: 3..4,
            },
        ),
        (
            r"(?R)a",
            Issue::Unsupported {
                construct: 3,
                range: 2..3,
            },
        ),
        (
            r"(?<a.b>x)",
            Issue::Malformed {
                part: 4,
                range: 3..6,
            },
        ),
    ] {
        with_work(|work| assert_eq!(compile(source, work).unwrap().err(), Some(issue)));
    }
    with_work(|work| {
        let p = compile("", work).unwrap().unwrap();
        for (s, case) in [("$x", 0), ("${x", 1), ("${}", 2), ("${1}", 3)] {
            assert_eq!(
                Replacement::compile(s, &p, work)
                    .unwrap()
                    .err()
                    .unwrap()
                    .case,
                case
            );
        }
    });
}
#[test]
fn metered_pike_and_dfas_match_independent_pikevm() {
    use regex_automata::{nfa::thompson::pikevm::PikeVM, util::captures::Captures};
    let patterns = [
        "",
        "a*",
        "a??",
        "a|aa",
        "aa|a",
        "(a|aa)*b",
        "(a*)*b",
        "(?<x>a)?b",
        r"\b\w+\b",
        r"(?i)k|σ|ß",
        "(?m)^.*$",
        "a.*b|a",
        "(?<x>é)?(?<y>a*)",
        "^b",
        r"\bb",
    ];
    let inputs = [
        "",
        "a",
        "baab",
        "ababa",
        "éa é",
        "ábc",
        "can't",
        "K ς SS ẞ",
        "a\r\nb\rc\n",
        "aaab",
        "aaba\nb",
    ];
    let mut comparisons = 0;
    for source in patterns {
        for input in inputs {
            with_work(|work| {
                let p = compile(source, work).unwrap().unwrap();
                let nfa = p.forward.get_nfa();
                let vm = PikeVM::builder().build_from_nfa(nfa.clone()).unwrap();
                let mut cache = vm.create_cache();
                let mut caps = Captures::all(nfa.group_info().clone());
                let mut search = p.searcher(work).unwrap();
                for start in input.char_indices().map(|(i, _)| i).chain([input.len()]) {
                    vm.search(&mut cache, &Input::new(input).range(start..), &mut caps);
                    let expected = caps.get_match().map(|m| m.start()..m.end());
                    assert_eq!(
                        search.find(input, start, true, work).unwrap(),
                        expected,
                        "{source:?} {input:?} at {start}"
                    );
                    let expected_slots: Vec<_> = (0..p.groups())
                        .flat_map(|i| caps.get_group(i).map_or([NONE, NONE], |s| [s.start, s.end]))
                        .collect();
                    if expected.is_some() {
                        assert_eq!(search.slots(), expected_slots, "DFA {source:?} {input:?}");
                    }
                    assert_eq!(
                        search
                            .pike
                            .search(input.as_bytes(), start, input.len(), false, false, work)
                            .unwrap(),
                        expected,
                        "Pike {source:?} {input:?} at {start}"
                    );
                    if expected.is_some() {
                        assert_eq!(search.slots(), expected_slots, "Pike {source:?} {input:?}");
                    }
                    comparisons += 1;
                }
            });
        }
    }
    assert!(comparisons > 800);
}

#[test]
fn complete_search_scratch_is_admitted_before_any_arrays() {
    with_work(|work| {
        let p = compile("(?<letters>\\pL+)", work).unwrap().unwrap();
        let old = work.memory.scratch;
        let scratch = p.search_scratch();
        work.memory.available = old + scratch - 1;
        assert!(matches!(p.searcher(work), Err(RuntimeError::Limit(_))));
        assert_eq!(work.memory.scratch, old);
        work.memory.available += 1;
        let _search = p.searcher(work).unwrap();
        assert_eq!(work.memory.scratch, old + scratch);
    });
}
#[test]
fn work_refusal_cancellation_and_syntax_limits() {
    with_work(|work| {
        work.maximum = 3;
        assert!(matches!(compile("abcd", work), Err(RuntimeError::Limit(_))));
        assert_eq!(*work.used, 0);
        assert_eq!(work.memory.scratch, 0);
    });
    for (s, predicate) in [
        ("a".repeat(65_537), 0),
        ("()".repeat(33), 1),
        ("\\d".repeat(513), 2),
        (format!("{}a{}", "(?:".repeat(65), ")".repeat(65)), 3),
    ] {
        with_work(|work| {
            let error = compile(&s, work).unwrap().err().unwrap();
            assert!(
                match predicate {
                    0 => matches!(error, Issue::TooLong { requested: 65_537 }),
                    1 => matches!(error, Issue::TooManyGroups { at: 64 }),
                    2 => matches!(error, Issue::TooLarge { bound: 2 }),
                    _ => matches!(error, Issue::TooDeep { .. }),
                },
                "{error:?}"
            );
        });
    }
    let cancellation = rava_host::transport::Cancellation::default();
    cancellation.cancel();
    let (mut steps, mut used) = (0, 0);
    let mut memory = Meter {
        steps: &mut steps,
        maximum_steps: None,
        available: 64 * 1024 * 1024,
        scratch: 0,
        string_bytes: 1_048_576,
        cancellation: Some(&cancellation),
    };
    let mut work = Work {
        memory: &mut memory,
        used: &mut used,
        maximum: 16_777_216,
    };
    assert!(matches!(
        compile("a", &mut work),
        Err(RuntimeError::TaskCancelled)
    ));
}

#[test]
fn eliminated_groups_keep_source_names_and_numbers() {
    for (source, names) in [
        ("(?<gone>a){0}", vec![None, Some("gone")]),
        (
            "(?<gone>a){0}(?<live>b)",
            vec![None, Some("gone"), Some("live")],
        ),
    ] {
        with_work(|work| {
            let p = compile(source, work).unwrap().unwrap();
            assert_eq!(
                p.names.iter().map(|n| n.as_deref()).collect::<Vec<_>>(),
                names
            );
            let replacement = Replacement::compile("${gone}", &p, work).unwrap().unwrap();
            assert_eq!(replacement.parts, [Part::Group(1)]);
            let mut search = p.searcher(work).unwrap();
            assert!(search.find("b", 0, true, work).unwrap().is_some());
            if search.slots().len() > 2 {
                assert_eq!(search.slots()[2..4], [NONE, NONE]);
            }
            if p.groups() == 3 {
                assert_eq!(search.slots()[4..6], [0, 1]);
            }
        });
    }
}

#[test]
fn replacement_parts_use_one_exact_allocation() {
    with_work(|work| {
        let p = compile("", work).unwrap().unwrap();
        let template = "$$".repeat(9);
        let old = work.memory.scratch;
        let exact = 9 * size_of::<Part>();
        work.memory.available = old + exact - 1;
        assert!(matches!(
            Replacement::compile(&template, &p, work),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(work.memory.scratch, old);
        work.memory.available += 1;
        let replacement = Replacement::compile(&template, &p, work).unwrap().unwrap();
        assert_eq!(replacement.parts.len(), 9);
        assert_eq!(replacement.parts.capacity(), 9);
        assert_eq!(work.memory.scratch, old + exact);
    });
}

#[test]
fn cancellation_during_template_literal_and_hole_scans() {
    for hole in [false, true] {
        with_work(|work| {
            let p = compile("", work).unwrap().unwrap();
            let source = if hole {
                format!("${{{}}}", "a".repeat(16 * 1024 * 1024))
            } else {
                "a".repeat(16 * 1024 * 1024)
            };
            let cancellation = rava_host::transport::Cancellation::default();
            let barrier = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    barrier.wait();
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    cancellation.cancel();
                });
                let (mut steps, mut used) = (0, 0);
                let mut memory = Meter {
                    steps: &mut steps,
                    maximum_steps: None,
                    available: 64 * 1024 * 1024,
                    scratch: 0,
                    string_bytes: 32 * 1024 * 1024,
                    cancellation: Some(&cancellation),
                };
                let mut scan = Work {
                    memory: &mut memory,
                    used: &mut used,
                    maximum: usize::MAX,
                };
                barrier.wait();
                assert!(matches!(
                    Replacement::compile(&source, &p, &mut scan),
                    Err(RuntimeError::TaskCancelled)
                ));
                assert!(
                    *scan.used > 0,
                    "cancellation must arrive after scanning has begun"
                );
                assert!(
                    *scan.used < source.len(),
                    "cancelled before the validation scan finished"
                );
            });
        });
    }
}

#[test]
fn simple_folding_matches_every_unicode_16_common_and_simple_mapping() {
    let mut tested = 0;
    for line in include_str!("../../../../stdlib/unicode/16.0.0/CaseFolding.txt").lines() {
        let line = line.split('#').next().unwrap().trim();
        if line.is_empty() {
            continue;
        }
        let columns: Vec<_> = line.split(';').map(str::trim).collect();
        if !matches!(columns[1], "C" | "S" | "F") {
            continue;
        }
        let scalar = u32::from_str_radix(columns[0], 16).unwrap();
        let mapped: String = columns[2]
            .split_whitespace()
            .map(|s| char::from_u32(u32::from_str_radix(s, 16).unwrap()).unwrap())
            .collect();
        let source = format!(r"(?i)\A\x{{{scalar:X}}}\z");
        with_work(|work| {
            let p = compile(&source, work).unwrap().unwrap();
            let mut search = p.searcher(work).unwrap();
            assert_eq!(
                search.has(&mapped, work).unwrap(),
                columns[1] != "F",
                "{line}"
            );
        });
        tested += 1;
    }
    assert!(tested > 1500);
}

#[test]
fn program_and_capture_state_limits_keep_distinct_typed_reasons() {
    for (source, bound) in [
        ("a{1000000}".to_owned(), 0),
        (format!("{}(a{{100}}){{100}}", "()".repeat(31)), 1),
    ] {
        with_work(|work| {
            assert!(
                matches!(compile(&source,work).unwrap(),Err(Issue::TooLarge{bound:b}) if b==bound),
                "{source}"
            )
        });
    }
}
