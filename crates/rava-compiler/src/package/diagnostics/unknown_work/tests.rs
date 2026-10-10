use super::*;

fn original() -> (rava_source::SourceSnapshot, Span) {
    let source = rava_source::SourceStore::default()
        .add(
            "unknown-ação.rava",
            "# pré😸\r\ndomain App\r\ndef main() ret Int =\r\n  return missing\r\n".as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone();
    let start = source.text().find("missing").unwrap();
    let at = source.span(start..start + "missing".len()).unwrap();
    (source, at)
}

fn names(values: &[&str]) -> Vec<String> {
    values.iter().map(|name| (*name).to_owned()).collect()
}

fn measured(name: &str, alternatives: Vec<String>, at: Span) -> (Diagnostic, usize) {
    let mut used = 0usize;
    let diagnostic = unknown_with_work(
        name,
        "function",
        "Library.É",
        alternatives,
        at,
        &mut |count| {
            used += count;
            Ok(())
        },
    )
    .unwrap();
    (diagnostic, used)
}

#[test]
fn complete_unknown_output_matches_ordinary_facts_proposals_and_original_edits() {
    let (source, at) = original();
    let bytes = source.text().as_bytes().to_vec();
    let mut cases = vec![
        ("call".to_owned(), names(&[])),
        ("call".to_owned(), names(&["call"])),
        ("call".to_owned(), names(&["call", "call", "calls"])),
        (
            "call".to_owned(),
            names(&["calls", "cell", "call", "cal", "all"]),
        ),
        (
            "aaaa".to_owned(),
            names(&["baaa", "aabb", "aaab", "aaaaa", "aaba", "aaa", "abaa"]),
        ),
        (
            "café".to_owned(),
            names(&["cafe", "cafés", "cáfe", "😸café", "café"]),
        ),
        (
            "é😸ab".to_owned(),
            names(&["éa😸b", "é😸ba", "é😸ab", "ê😸ab"]),
        ),
        ("ab".to_owned(), names(&["abcd", "ba", "cd", "a", ""])),
        (
            "aaaa".to_owned(),
            names(&["", "xxxxxxxxxxxxxxxxxxxxxxxx", "aa"]),
        ),
    ];
    for length in [128, 129] {
        cases.push((
            "é".repeat(length),
            vec![
                "é".repeat(length),
                "é".repeat(128),
                "😸".repeat(length),
                "abc".into(),
            ],
        ));
    }
    for (name, alternatives) in cases {
        let expected = unknown(&name, "function", "Library.É", alternatives.clone(), at);
        let (actual, used) = measured(&name, alternatives, at);
        assert_eq!(actual, expected);
        assert!(used > 0);
        assert_eq!(actual.code, "E_SCOPE");
        assert_eq!(actual.rule, Some("R065"));
        assert_eq!(actual.labels[0].span, at);
        let explanation = actual.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        for proposal in &explanation.proposals {
            assert_eq!(proposal.edits[0].span, at);
            assert!(proposal.needs_ownership_check);
            assert_eq!(
                proposal.validation,
                Some((ValidationScope::Constraint, ValidationResult::Incomplete))
            );
        }
    }
    assert_eq!(source.text().as_bytes(), bytes);
}

#[test]
fn five_hints_keep_exact_distance_name_order_and_unique_best_preference() {
    let (_, at) = original();
    let values = names(&["baaa", "aabb", "aaab", "aaaaa", "aaba", "aaa", "abaa"]);
    let (diagnostic, _) = measured("aaaa", values, at);
    let explanation = diagnostic.explanation.as_ref().unwrap();
    assert_eq!(explanation.proposals.len(), 5);
    assert_eq!(
        explanation
            .proposals
            .iter()
            .map(|p| p.edits[0].replacement.as_str())
            .collect::<Vec<_>>(),
        ["aaa", "aaaaa", "aaab", "aaba", "abaa"]
    );
    assert!(explanation.proposals.iter().all(|p| !p.preferred));
    for (values, preferred) in [
        (names(&["call", "calls", "cell"]), vec![true, false, false]),
        (names(&["call", "call", "calls"]), vec![false, false, false]),
    ] {
        let (diagnostic, _) = measured("call", values.clone(), at);
        assert_eq!(
            diagnostic,
            unknown("call", "function", "Library.É", values, at)
        );
        assert_eq!(
            diagnostic
                .explanation
                .as_ref()
                .unwrap()
                .proposals
                .iter()
                .map(|p| p.preferred)
                .collect::<Vec<_>>(),
            preferred
        );
    }
}

#[test]
fn first_256_alternatives_and_first_eight_preview_names_preserve_the_input_order() {
    let (_, at) = original();
    let prefix = (0..256)
        .map(|index| format!("unrelated{index:03}"))
        .collect::<Vec<_>>();
    let mut values = prefix.clone();
    values.push("needle".into());
    let (diagnostic, work) = measured("needle", values.clone(), at);
    assert_eq!(
        diagnostic,
        unknown("needle", "function", "Library.É", values, at)
    );
    let explanation = diagnostic.explanation.as_ref().unwrap();
    assert!(explanation.assistance_truncated);
    assert!(explanation.proposals.is_empty());
    assert!(matches!(&explanation.facts[1].value,
        FactValue::Alternatives { names, .. } if names == &prefix));
    assert_eq!(explanation.facts[0].origin, Some(at));
    assert_eq!(explanation.facts[1].origin, Some(at));
    assert_eq!(
        diagnostic.notes,
        [
            "Accessible function names in `Library.É` include: `unrelated000`, `unrelated001`, `unrelated002`, `unrelated003`, `unrelated004`, `unrelated005`, `unrelated006`, `unrelated007`."
        ],
    );
    let mut values = prefix;
    values.extend((0..31).map(|_| "😸-unread-tail".repeat(129)));
    let (same, same_work) = measured("needle", values, at);
    assert_eq!(same, diagnostic);
    assert_eq!(same_work, work);
}

#[test]
fn complete_diagnostic_keeps_the_nonzero_cursor_at_exact_and_one_step_short() {
    let (source, at) = original();
    let bytes = source.text().as_bytes().to_vec();
    let values = names(&["calls", "cell", "call", "cal", "all", "écall"]);
    let (expected, steps) = measured("call", values.clone(), at);
    const MAXIMUM: usize = 1_000_000;
    assert!(steps > 0 && steps < MAXIMUM - 713);
    for _ in 0..2 {
        for shortage in [0, 1] {
            let mut used = MAXIMUM - steps + shortage;
            let result = unknown_with_work(
                "call",
                "function",
                "Library.É",
                values.clone(),
                at,
                &mut |count| {
                    used = used.saturating_add(count);
                    if used > MAXIMUM {
                        Err(limit(
                            "prepared import work",
                            MAXIMUM as u64,
                            used as u64,
                            Some(at),
                        ))
                    } else {
                        Ok(())
                    }
                },
            );
            assert_eq!(result.is_ok(), shortage == 0);
            assert_eq!(used, MAXIMUM + shortage);
            if shortage == 0 {
                assert_eq!(result.unwrap(), expected);
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.labels[0].span, at);
                let explanation = error.explanation.as_ref().unwrap();
                explanation.validate().unwrap();
                assert!(explanation.facts.iter().any(|fact| matches!(
                    fact.value, FactValue::Budget { maximum, observed, .. }
                        if maximum == Some(MAXIMUM as u64) && observed == Some((MAXIMUM + 1) as u64)
                )));
            }
        }
    }
    assert_eq!(source.text().as_bytes(), bytes);
}

#[test]
fn callback_refusal_preserves_its_exact_diagnostic_and_all_consumed_work() {
    let (_, at) = original();
    let values = names(&["calls", "cell", "call", "cal", "all"]);
    let mut charges = Vec::new();
    unknown_with_work(
        "call",
        "function",
        "Library.É",
        values.clone(),
        at,
        &mut |count| {
            charges.push(count);
            Ok(())
        },
    )
    .unwrap();
    for stop in [0, 2, charges.len() / 2, charges.len() - 1] {
        let expected = limit("caller unknown cursor", 713, 714, Some(at));
        let pointer = expected.message.as_ptr();
        let mut marker = Some(expected);
        let mut visits = 0usize;
        let mut used = 713usize;
        let error = unknown_with_work(
            "call",
            "function",
            "Library.É",
            values.clone(),
            at,
            &mut |count| {
                let index = visits;
                visits += 1;
                used += count;
                if index == stop {
                    Err(marker.take().unwrap())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.message.as_ptr(), pointer);
        assert_eq!(error.labels[0].span, at);
        assert_eq!(visits, stop + 1);
        assert_eq!(used, 713 + charges[..=stop].iter().sum::<usize>());
    }
}

#[test]
fn named_scratch_contains_actual_ranking_growth_overlap_and_owned_headers() {
    let values = (0..256)
        .map(|index| format!("entry{index}"))
        .collect::<Vec<_>>();
    let mut ranked = Vec::new();
    let mut peak = 0usize;
    for value in &values {
        let old = ranked.capacity();
        ranked.push((0usize, value));
        let new = ranked.capacity();
        let simultaneous = if new == old { new } else { old + new };
        peak = peak.max(simultaneous * size_of::<(usize, &String)>());
    }
    assert_eq!(ranked.len(), 256);
    assert!(peak <= 2 * 256 * size_of::<(usize, &String)>());
    let headers = size_of::<Explanation>()
        + size_of::<FactValue>()
        + size_of::<Proposal>()
        + size_of::<SourceEdit>()
        + size_of::<Diagnostic>()
        + size_of::<Label>()
        + 2 * size_of::<Result<Diagnostic, Diagnostic>>()
        + 3 * size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>();
    assert!(
        unknown_work_metadata_bytes()
            >= peak
                + headers
                + crate::elaboration::diagnostics::spelling_distance_work_metadata_bytes()
    );
    assert_eq!(unknown_work_metadata_bytes(), metadata_bytes());

    let (_, at) = original();
    let mut values = names(&["baaa", "aabb", "aaab", "aaaaa", "aaba", "aaa", "abaa"]);
    values.extend((7..256).map(|index| format!("unrelated{index:03}")));
    let (diagnostic, _) = measured("aaaa", values.clone(), at);
    assert_eq!(
        diagnostic,
        unknown("aaaa", "function", "Library.É", values, at)
    );
    let explanation = diagnostic.explanation.as_ref().unwrap();
    assert_eq!(explanation.facts.len(), 7);
    assert_eq!(explanation.proposals.len(), 5);

    fn growth_peak<T: Clone>(values: &[T]) -> usize {
        let mut owned = Vec::new();
        let mut peak = 0usize;
        for value in values {
            let before = owned.capacity();
            owned.push(value.clone());
            let after = owned.capacity();
            peak = peak.max(if after == before {
                after
            } else {
                before + after
            });
        }
        peak * size_of::<T>()
    }
    let previews = Vec::<String>::with_capacity(8);
    let mut containers = growth_peak(&explanation.facts)
        + growth_peak(&explanation.proposals)
        + previews.capacity() * size_of::<String>()
        + diagnostic.labels.capacity() * size_of::<Label>()
        + diagnostic.notes.capacity() * size_of::<String>()
        + std::mem::size_of_val(explanation.as_ref())
        + std::mem::size_of_val(diagnostic.presentation_clipping.as_ref());
    for fact in &explanation.facts {
        if let FactValue::Alternatives { names, .. } = &fact.value {
            assert_eq!(names.len(), 256);
            containers += names.capacity() * size_of::<String>();
        }
        assert_eq!(fact.clipped_fields.capacity(), 0);
    }
    for proposal in &explanation.proposals {
        assert_eq!(proposal.edits.len(), 1);
        assert_eq!(proposal.evidence.len(), 1);
        containers += proposal.edits.capacity() * size_of::<SourceEdit>()
            + proposal.evidence.capacity() * size_of::<usize>();
        assert_eq!(proposal.preview_changes.capacity(), 0);
    }
    assert_eq!(explanation.validation_sources.capacity(), 0);
    assert_eq!(explanation.causes.capacity(), 0);
    assert_eq!(diagnostic.presentation_clipping.notes.capacity(), 0);
    assert!(container_bytes() >= containers);
    assert!(
        unknown_work_metadata_bytes()
            >= peak
                + headers
                + containers
                + crate::elaboration::diagnostics::spelling_distance_work_metadata_bytes()
    );
}
