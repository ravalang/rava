//! Ordinary insertion and physically retained owners are independent oracles.
use super::*;

const MAX_WORK: usize = crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK;

fn source() -> std::sync::Arc<rava_source::SourceSnapshot> {
    rava_source::SourceStore::default()
        .add(
            "constructor-batch.rava",
            b"domain App\npublic variant Signal is\n  first\n  second\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap()
}

fn entries(count: usize, at: Span, long: bool) -> Vec<Entry> {
    (0..count)
        .rev()
        .enumerate()
        .map(|(position, ordinal)| Entry {
            name: if long {
                format!("$import${ordinal:04}_{}.case", "λ\"\\".repeat(32))
            } else {
                format!("$import${ordinal:04}.case")
            },
            values: vec![(format!("original_owner_{ordinal:04}"), ordinal)],
            at,
            position,
        })
        .collect()
}

fn local() -> Map {
    BTreeMap::from([
        (
            "$import$0001a.local".into(),
            vec![("App.Signal".into(), 0), ("App.Other".into(), 1)],
        ),
        ("zz.local".into(), vec![("App.Finish".into(), 7)]),
    ])
}

fn children(values: &Values) -> usize {
    values.capacity() * size_of::<(String, usize)>()
        + values
            .iter()
            .map(|(name, _)| name.capacity())
            .sum::<usize>()
}

fn local_receipt(map: &Map) -> usize {
    size_of::<Map>()
        + tree::<String, Values>(map.len())
        + map
            .iter()
            .map(|(name, values)| name.capacity() + children(values))
            .sum::<usize>()
}

fn incoming_receipt(entries: &Vec<Entry>) -> usize {
    entries.capacity() * size_of::<Entry>()
        + entries
            .iter()
            .map(|entry| entry.name.capacity() + children(&entry.values))
            .sum::<usize>()
}

type Pointers = Vec<(*const u8, *const (String, usize), *const u8)>;
fn pointers(map: &Map) -> Pointers {
    map.iter()
        .map(|(name, values)| (name.as_ptr(), values.as_ptr(), values[0].0.as_ptr()))
        .collect()
}

fn ordinary(mut map: Map, incoming: Vec<Entry>) -> Result<Map, Diagnostic> {
    for entry in incoming {
        if map.insert(entry.name, entry.values).is_some() {
            return Err(collision(entry.at));
        }
    }
    Ok(map)
}

fn core() -> Map {
    let module = rava_syntax::Module::default();
    let mut checker = crate::elaboration::Checker::empty(&module, false, None, &Default::default());
    checker.register_local_types(&module).unwrap();
    std::mem::take(&mut checker.constructors)
}

fn wide_local(count: usize) -> Map {
    (0..count)
        .map(|ordinal| {
            (
                format!("zz.local_{ordinal:04}"),
                vec![(format!("original_local_{ordinal:04}"), ordinal)],
            )
        })
        .collect()
}

fn completed(mut map: Map, incoming: Vec<Entry>, at: Span) -> (Map, usize, usize, usize) {
    let baseline = local_receipt(&map) + incoming_receipt(&incoming);
    let backing = incoming.capacity() * size_of::<Entry>();
    let mut budget = Budget::package(MAXIMUM, at, "constructor append fixture bytes");
    budget.reserve(baseline + WORKSPACE).unwrap();
    let mut work = Work::new(at);
    build(&mut map, incoming, &mut budget, &mut work).unwrap();
    budget.release(WORKSPACE);
    assert_eq!(
        budget.used(),
        baseline - backing + tree::<String, Values>(map.len())
    );
    (
        map,
        budget.used(),
        budget.peak(),
        MAX_WORK - work.remaining(),
    )
}

type HeapOwners = Vec<(String, *const u8, *const (String, usize), Vec<*const u8>)>;

fn heap_owners(map: &Map) -> HeapOwners {
    map.iter()
        .map(|(name, values)| {
            (
                name.clone(),
                name.as_ptr(),
                values.as_ptr(),
                values.iter().map(|(owner, _)| owner.as_ptr()).collect(),
            )
        })
        .collect()
}

fn same_heap_owners(map: &Map, original: &HeapOwners) {
    for (name, key_pointer, values_pointer, owners) in original {
        let (key, values) = map.get_key_value(name).unwrap();
        assert_eq!(key.as_ptr(), *key_pointer);
        assert_eq!(values.as_ptr(), *values_pointer);
        assert_eq!(
            values
                .iter()
                .map(|(owner, _)| owner.as_ptr())
                .collect::<Vec<_>>(),
            *owners
        );
    }
}

#[test]
fn complete_sorted_batch_matches_ordinary_insertion_across_native_sort_branches() {
    let source = source();
    let at = source.span(0..0).unwrap();
    for count in [1, 18, 19, 20, 46, 62, 63, 64, 184, 186] {
        let mut map = local();
        let original = pointers(&map);
        let incoming = entries(count, at, false);
        let baseline = local_receipt(&map) + incoming_receipt(&incoming);
        let backing = incoming.capacity() * size_of::<Entry>();
        let mut budget = Budget::package(MAXIMUM, at, "constructor batch fixture bytes");
        budget.reserve(baseline + WORKSPACE).unwrap();
        let mut work = Work::new(at);
        build(&mut map, incoming, &mut budget, &mut work).unwrap();
        budget.release(WORKSPACE);
        assert_eq!(
            budget.used(),
            baseline - backing + tree::<String, Values>(map.len())
        );
        for (index, name) in ["$import$0001a.local", "zz.local"].iter().enumerate() {
            let (key, values) = map.get_key_value(*name).unwrap();
            assert_eq!(
                (key.as_ptr(), values.as_ptr(), values[0].0.as_ptr()),
                original[index]
            );
        }
        // Build the independent ordinary owner only after the admitted batch
        // finishes, so it does not enter that production overlap receipt.
        assert_eq!(map, ordinary(local(), entries(count, at, false)).unwrap());
    }
}

#[test]
fn earliest_original_collision_survives_sorted_groups_and_preserves_local_owners() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let first = source.span(11..12).unwrap();
    let second = source.span(12..13).unwrap();
    for names in [
        [("zz.local", first), ("a", second), ("a", second)],
        [("z", second), ("a", first), ("a", second)],
    ] {
        let make = || {
            names
                .iter()
                .enumerate()
                .map(|(position, (name, at))| Entry {
                    name: (*name).into(),
                    values: vec![("original".into(), position)],
                    at: *at,
                    position,
                })
                .collect::<Vec<_>>()
        };
        let expected = ordinary(local(), make()).err().unwrap();
        let mut map = local();
        let original = pointers(&map);
        let incoming = make();
        let mut budget = Budget::package(MAXIMUM, at, "constructor collision fixture bytes");
        budget
            .reserve(local_receipt(&map) + incoming_receipt(&incoming) + WORKSPACE)
            .unwrap();
        let error = build(&mut map, incoming, &mut budget, &mut Work::new(at))
            .err()
            .unwrap();
        assert_eq!(format!("{error:?}"), format!("{expected:?}"));
        assert_eq!(map, local());
        assert_eq!(pointers(&map), original);
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn unicode_batch_admits_full_live_peak_and_refuses_one_byte_before_map_take() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let mut measured_map = local();
    let incoming = entries(25, at, true);
    let baseline = local_receipt(&measured_map) + incoming_receipt(&incoming);
    let mut measured = Budget::package(MAXIMUM, at, "constructor peak fixture bytes");
    measured.reserve(baseline + WORKSPACE).unwrap();
    build(
        &mut measured_map,
        incoming,
        &mut measured,
        &mut Work::new(at),
    )
    .unwrap();
    let peak = measured.peak();
    assert!(peak > baseline + WORKSPACE);
    for shortage in [0, 1] {
        let mut map = local();
        let original = pointers(&map);
        let incoming = entries(25, at, true);
        let mut budget = Budget::package(peak - shortage, at, "constructor peak fixture bytes");
        budget.reserve(baseline + WORKSPACE).unwrap();
        let result = build(&mut map, incoming, &mut budget, &mut Work::new(at));
        assert_eq!(result.is_ok(), shortage == 0, "{result:?}");
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().any(|label| label.span == at));
            assert_eq!(map, local());
            assert_eq!(pointers(&map), original);
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
    }
}

#[test]
fn exact_shared_work_and_each_early_refusal_keep_original_local_backing() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let mut measured_map = local();
    let incoming = entries(25, at, true);
    let baseline = local_receipt(&measured_map) + incoming_receipt(&incoming);
    let mut budget = Budget::package(MAXIMUM, at, "constructor work fixture bytes");
    budget.reserve(baseline + WORKSPACE).unwrap();
    let mut measured = Work::new(at);
    build(&mut measured_map, incoming, &mut budget, &mut measured).unwrap();
    let steps = MAX_WORK - measured.remaining();
    assert!(steps > 1);
    for allowance in [0, 1, steps / 2, steps - 1, steps] {
        let mut map = local();
        let original = pointers(&map);
        let incoming = entries(25, at, true);
        let mut budget = Budget::package(MAXIMUM, at, "constructor work fixture bytes");
        budget.reserve(baseline + WORKSPACE).unwrap();
        let mut work = Work::new(at);
        work.step(MAX_WORK - allowance).unwrap();
        let result = build(&mut map, incoming, &mut budget, &mut work);
        assert_eq!(result.is_ok(), allowance == steps, "{result:?}");
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().any(|label| label.span == at));
            assert_eq!(map, local());
            assert_eq!(pointers(&map), original);
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
        assert_eq!(work.remaining(), 0);
    }
}

#[test]
fn no_incoming_constructor_keeps_the_original_map_and_zero_additional_work() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let mut map = local();
    let original = pointers(&map);
    let baseline = local_receipt(&map);
    let mut budget = Budget::package(MAXIMUM, at, "empty constructor fixture bytes");
    budget.reserve(baseline + WORKSPACE).unwrap();
    let mut work = Work::new(at);
    build(&mut map, Vec::new(), &mut budget, &mut work).unwrap();
    assert_eq!(budget.used(), baseline + WORKSPACE);
    assert_eq!(work.remaining(), MAX_WORK);
    assert_eq!(map, local());
    assert_eq!(pointers(&map), original);
}

#[test]
fn empty_local_transfers_the_incoming_tree_and_all_heap_owners_once() {
    let source = source();
    let at = source.span(0..0).unwrap();
    for count in [1, 11, 21, 64] {
        let incoming = entries(count, at, true);
        let owners = incoming
            .iter()
            .map(|entry| {
                (
                    entry.name.clone(),
                    entry.name.as_ptr(),
                    entry.values.as_ptr(),
                    entry.values.iter().map(|(name, _)| name.as_ptr()).collect(),
                )
            })
            .collect::<HeapOwners>();
        let (map, _, _, _) = completed(Map::new(), incoming, at);
        same_heap_owners(&map, &owners);
        assert_eq!(map, ordinary(Map::new(), entries(count, at, true)).unwrap());
    }
}

#[test]
fn preceding_interleaved_and_following_batches_keep_complete_local_values() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let original_map = || {
        ["b", "e", "h"]
            .into_iter()
            .enumerate()
            .map(|(ordinal, name)| {
                (
                    name.into(),
                    vec![
                        (format!("Local.{ordinal}"), ordinal),
                        ("Shared.λ".into(), 9),
                    ],
                )
            })
            .collect::<Map>()
    };
    for names in [
        &["a0", "a1", "a2"][..],
        &["a", "c", "f", "j"][..],
        &["i", "j", "k"][..],
    ] {
        let make = || {
            names
                .iter()
                .rev()
                .enumerate()
                .map(|(position, name)| Entry {
                    name: (*name).into(),
                    values: vec![(format!("Imported.{name}"), position)],
                    at,
                    position,
                })
                .collect::<Vec<_>>()
        };
        let local = original_map();
        let owners = heap_owners(&local);
        let (map, _, _, _) = completed(local, make(), at);
        same_heap_owners(&map, &owners);
        assert_eq!(map, ordinary(original_map(), make()).unwrap());
    }
}

#[test]
fn preceding_batches_cover_retained_root_and_height_threshold_owners() {
    let source = source();
    let at = source.span(0..0).unwrap();
    for count in [10, 11, 70, 71, 430, 431] {
        for remove_first in [false, true] {
            // At twelve entries, removing the first key retains two levels;
            // removing the last merges the leaves into a single root.
            let original = || {
                let mut local = wide_local(count + 1);
                if remove_first {
                    local.pop_first().unwrap();
                } else {
                    local.pop_last().unwrap();
                }
                local
            };
            let local = original();
            let owners = heap_owners(&local);
            let (map, _, _, _) = completed(local, entries(11, at, false), at);
            same_heap_owners(&map, &owners);
            assert_eq!(map, ordinary(original(), entries(11, at, false)).unwrap());
        }
    }
}

#[test]
#[expect(
    clippy::mutable_key_type,
    reason = "The counter measures comparisons; key ordering depends only on the immutable ordinal."
)]
fn pinned_append_search_visits_a_retained_eleven_key_root_and_bounds_other_heights() {
    use std::{cell::Cell, rc::Rc};

    struct Counted {
        ordinal: usize,
        comparisons: Rc<Cell<usize>>,
    }
    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            self.ordinal == other.ordinal
        }
    }
    impl Eq for Counted {}
    impl PartialOrd for Counted {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }
    impl Ord for Counted {
        fn cmp(&self, other: &Self) -> Ordering {
            self.comparisons.set(self.comparisons.get() + 1);
            self.ordinal.cmp(&other.ordinal)
        }
    }

    for count in [10, 11, 70, 71, 430, 431] {
        for remove_first in [false, true] {
            let comparisons = Rc::new(Cell::new(0));
            let key = |ordinal| Counted {
                ordinal,
                comparisons: Rc::clone(&comparisons),
            };
            let mut local = BTreeMap::new();
            for ordinal in 1..=count + 1 {
                local.insert(key(ordinal), ());
            }
            local
                .remove(&key(if remove_first { 1 } else { count + 1 }))
                .unwrap();
            let mut incoming = BTreeMap::from([(key(0), ())]);
            comparisons.set(0);
            local.append(&mut incoming);
            // Native append performs one first-key comparison per old level and
            // then one comparison with the same original minimum at the cursor.
            let observed = comparisons.get();
            assert!(observed >= 2);
            assert!(observed <= levels(count) + 1, "{count}: {observed}");
            if count == 11 {
                assert_eq!(observed, if remove_first { 3 } else { 2 });
            }
            assert!(incoming.is_empty());
            assert_eq!(local.len(), count + 1);
        }
    }
}

#[test]
fn standard_shape_keeps_all_core_heap_owners_without_scanning_the_old_tail() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let mut previous_steps = None;
    for padding in [0, 16_384] {
        let mut local = core();
        assert_eq!(local.len(), 175);
        if padding != 0 {
            let (mut name, values) = local.pop_last().unwrap();
            name.push_str(&"λ".repeat(padding));
            local.insert(name, values);
        }
        let owners = heap_owners(&local);
        let (map, _, _, steps) = completed(local, entries(11, at, false), at);
        assert_eq!(map.len(), 186);
        same_heap_owners(&map, &owners);
        if let Some(previous) = previous_steps {
            assert_eq!(steps, previous);
        }
        previous_steps = Some(steps);
        let mut expected = core();
        if padding != 0 {
            let (mut name, values) = expected.pop_last().unwrap();
            name.push_str(&"λ".repeat(padding));
            expected.insert(name, values);
        }
        assert_eq!(map, ordinary(expected, entries(11, at, false)).unwrap());
    }
}

#[test]
fn preceding_duplicate_groups_keep_the_earliest_original_refusal_and_core_owners() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let first = source.span(11..12).unwrap();
    let later = source.span(12..13).unwrap();
    let make = || {
        [
            ("$import$b", at),
            ("$import$b", first),
            ("$import$a", at),
            ("$import$a", later),
        ]
        .into_iter()
        .enumerate()
        .map(|(position, (name, at))| Entry {
            name: name.into(),
            values: vec![("Original.Signal".into(), position)],
            at,
            position,
        })
        .collect::<Vec<_>>()
    };
    let expected = ordinary(core(), make()).err().unwrap();
    let mut map = core();
    let owners = heap_owners(&map);
    let incoming = make();
    let mut budget = Budget::package(MAXIMUM, at, "preceding duplicate fixture bytes");
    budget
        .reserve(local_receipt(&map) + incoming_receipt(&incoming) + WORKSPACE)
        .unwrap();
    let error = build(&mut map, incoming, &mut budget, &mut Work::new(at))
        .err()
        .unwrap();
    assert_eq!(format!("{error:?}"), format!("{expected:?}"));
    assert!(error.labels.iter().any(|label| label.span == first));
    same_heap_owners(&map, &owners);
    assert_eq!(map, core());
    error.explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn standard_shape_exact_work_and_peak_refuse_before_any_original_owner_moves() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let (measured, _, peak, steps) = completed(core(), entries(11, at, true), at);
    assert_eq!(measured.len(), 186);
    drop(measured);
    for (metadata, allowance, accepts) in [
        (peak, steps, true),
        (peak - 1, MAX_WORK, false),
        (MAXIMUM, steps - 1, false),
    ] {
        let mut map = core();
        let original = heap_owners(&map);
        let incoming = entries(11, at, true);
        let baseline = local_receipt(&map) + incoming_receipt(&incoming);
        let mut budget = Budget::package(metadata, at, "standard constructor fixture bytes");
        budget.reserve(baseline + WORKSPACE).unwrap();
        let mut work = Work::new(at);
        work.step(MAX_WORK - allowance).unwrap();
        let result = build(&mut map, incoming, &mut budget, &mut work);
        assert_eq!(result.is_ok(), accepts, "{result:?}");
        same_heap_owners(&map, &original);
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().any(|label| label.span == at));
            assert_eq!(map, core());
            error.explanation.as_ref().unwrap().validate().unwrap();
        } else {
            assert_eq!(work.remaining(), 0);
            assert_eq!(budget.peak(), peak);
            assert_eq!(map, ordinary(core(), entries(11, at, true)).unwrap());
        }
    }
}
