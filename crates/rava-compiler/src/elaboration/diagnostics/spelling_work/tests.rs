use super::*;

fn original() -> (rava_source::SourceSnapshot, Span) {
    let source = rava_source::SourceStore::default()
        .add(
            "spelling-ação.rava",
            "# pré😸\r\ndef main() ret Int =\r\n  return missing\r\n".as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone();
    let start = source.text().find("missing").unwrap();
    let at = source.span(start..start + "missing".len()).unwrap();
    (source, at)
}

fn measured(left: &str, right: &str) -> (Option<usize>, usize) {
    let mut used = 0usize;
    let result = distance(left, right, &mut |count| {
        used += count;
        Ok(())
    })
    .unwrap();
    (result, used)
}

#[test]
fn complete_bounded_unicode_pairs_match_the_ordinary_distance() {
    let mut words = vec![String::new()];
    let mut frontier = vec![String::new()];
    for _ in 0..3 {
        let mut next = Vec::new();
        for prefix in frontier {
            for scalar in ['a', 'b', 'é', '😸'] {
                let mut word = prefix.clone();
                word.push(scalar);
                words.push(word.clone());
                next.push(word);
            }
        }
        frontier = next;
    }
    assert_eq!(words.len(), 85);
    for left in &words {
        for right in &words {
            assert_eq!(measured(left, right).0, spelling_distance(left, right));
        }
    }
    for (left, right, expected) in [
        ("ab", "ba", Some(1)),
        ("ab", "cd", None),
        ("abcd", "abxy", Some(2)),
        ("abcd", "axyz", None),
        ("aé😸", "a😸é", Some(1)),
        ("café", "cafe", Some(1)),
        ("CA", "ABC", None),
    ] {
        assert_eq!(measured(left, right).0, expected);
        assert_eq!(measured(left, right).0, spelling_distance(left, right));
    }
}

#[test]
fn decoding_and_matrix_controls_have_exact_byte_sensitive_work() {
    assert_eq!(measured("", ""), (Some(0), 24));
    assert_eq!(measured("", "abc"), (None, 39));
    assert_eq!(measured("a", "b"), (Some(1), 82));
    assert_eq!(measured("é", "é"), (Some(0), 84));
    assert_eq!(measured("😸", "😸"), (Some(0), 88));
    assert_eq!(measured("a", &"x".repeat(128)), (None, 1047));
}

#[test]
fn the_129_scalar_cap_leaves_complete_unicode_tails_unread() {
    let prefix = "😸".repeat(129);
    let short = format!("{prefix}a");
    let long = format!("{prefix}{}", "é-unused".repeat(1024));
    assert_eq!(measured(&short, "😸"), measured(&long, "😸"));
    assert_eq!(measured("😸", &short), measured("😸", &long));
    assert_eq!(measured(&long, &long).0, None);
    for (left, right) in [
        ("é".repeat(128), "é".repeat(128)),
        ("é".repeat(128), format!("{}😸", "é".repeat(127))),
        ("é".repeat(129), "é".repeat(128)),
    ] {
        assert_eq!(measured(&left, &right).0, spelling_distance(&left, &right));
    }
}

#[test]
fn the_same_nonzero_cursor_accepts_exact_work_and_retains_one_short_refusal() {
    let (source, at) = original();
    let bytes = source.text().as_bytes().to_vec();
    let (expected, steps) = measured("ca😸fé", "caé😸f");
    const MAXIMUM: usize = 1_000_000;
    assert!(steps > 0 && steps < MAXIMUM - 713);
    for _ in 0..2 {
        for shortage in [0, 1] {
            let mut used = MAXIMUM - steps + shortage;
            let result = distance("ca😸fé", "caé😸f", &mut |count| {
                used = used.saturating_add(count);
                if used > MAXIMUM {
                    Err(crate::package::diagnostics::limit(
                        "prepared import work",
                        MAXIMUM as u64,
                        used as u64,
                        Some(at),
                    ))
                } else {
                    Ok(())
                }
            });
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
                    fact.value,
                    rava_source::diagnostic::FactValue::Budget { maximum, observed, .. }
                        if maximum == Some(MAXIMUM as u64) && observed == Some((MAXIMUM + 1) as u64)
                )));
            }
        }
    }
    assert_eq!(source.text().as_bytes(), bytes);
}

#[test]
fn arbitrary_callback_failure_stops_at_that_admission_and_returns_the_same_owner() {
    let (_, at) = original();
    let mut charges = Vec::new();
    distance("aé😸b", "a😸éb", &mut |count| {
        charges.push(count);
        Ok(())
    })
    .unwrap();
    for stop in [0, 2, charges.len() / 2, charges.len() - 1] {
        let expected =
            crate::package::diagnostics::limit("caller spelling cursor", 713, 714, Some(at));
        let pointer = expected.message.as_ptr();
        let mut marker = Some(expected);
        let mut visits = 0usize;
        let mut used = 713usize;
        let error = distance("aé😸b", "a😸éb", &mut |count| {
            let index = visits;
            visits += 1;
            used += count;
            if index == stop {
                Err(marker.take().unwrap())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.message.as_ptr(), pointer);
        assert_eq!(error.labels[0].span, at);
        assert_eq!(visits, stop + 1);
        assert_eq!(used, 713 + charges[..=stop].iter().sum::<usize>());
    }
}

#[test]
fn named_workspace_covers_independent_pinned_buffer_capacities() {
    let (left, right) = (
        Vec::<char>::with_capacity(129),
        Vec::<char>::with_capacity(129),
    );
    let previous: Vec<usize> = (0..129).collect();
    let before = previous.clone();
    let row = Vec::<usize>::with_capacity(129);
    let actual = (left.capacity() + right.capacity()) * size_of::<char>()
        + (previous.capacity() + before.capacity() + row.capacity()) * size_of::<usize>();
    assert_eq!(
        actual,
        2 * 129 * size_of::<char>() + 3 * 129 * size_of::<usize>()
    );
    let headers = 6 * size_of::<Vec<usize>>()
        + size_of::<std::str::Chars<'_>>()
        + 3 * size_of::<std::ops::Range<usize>>()
        + 2 * size_of::<Result<Option<usize>, Diagnostic>>()
        + 2 * size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>();
    assert!(metadata_bytes() >= actual + headers);
    assert_eq!(metadata_bytes(), spelling_distance_work_metadata_bytes());
}
