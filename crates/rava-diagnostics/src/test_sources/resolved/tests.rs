use super::*;
const BODY: &str = "x\r\n🌱é\nlast\r";
fn inputs<'a>(key: &'a str, hash: &'a str) -> [ResolvedSourceInput<'a>; 2] {
    [
        ResolvedSourceInput {
            kind: ResolvedSourceKind::Module,
            key,
            digest: hash,
            original: (1_000_000, 0),
            name: "left/Café.rava",
            text: BODY,
        },
        ResolvedSourceInput {
            kind: ResolvedSourceKind::Module,
            key,
            digest: hash,
            original: (1_000_001, 2),
            name: "right/Café.rava",
            text: BODY,
        },
    ]
}
fn map() -> SourceMap {
    SourceMap::from_resolved(
        &"c".repeat(64),
        inputs(&"a".repeat(64), &hash(BODY.as_bytes())).into_iter(),
        0,
    )
    .unwrap()
}
#[test]
fn equivalent_originals_preserve_names_revisions_and_portable_locations() {
    let map = map();
    let left = &map.resolved_original(1_000_000, 0).unwrap().snapshot;
    let right = &map.resolved_original(1_000_001, 2).unwrap().snapshot;
    assert_eq!(left.line_count(), 4);
    assert_ne!(left.file(), right.file());
    let diagnostic = Diagnostic::at(
        "E_TEST",
        "R001",
        "a useful explanation",
        right.span(3..9).unwrap(),
    );
    let mut wire = crate::diagnostic_json(&map.sources(), &diagnostic);
    map.into_portable(&mut wire).unwrap();
    assert_eq!(wire["source"], "a".repeat(64));
    assert_eq!(wire["labels"][0]["line"], 2);
    assert_eq!(wire["labels"][0]["end_utf16_column"], 4);
    let restored = map
        .restore_at(
            &wire,
            "E_TEST",
            Some("R001"),
            &[SourceSelection {
                key: &"a".repeat(64),
                physical: (right.file(), right.revision()),
            }],
        )
        .unwrap();
    assert_eq!(restored, diagnostic);
    let mut legacy = SourceMap::new("c".repeat(64)).unwrap();
    legacy
        .insert("a".repeat(64), hash(BODY.as_bytes()), right.clone())
        .unwrap();
    let mut old_wire = crate::diagnostic_json(&legacy.sources(), &diagnostic);
    legacy.into_portable(&mut old_wire).unwrap();
    assert_eq!(wire, old_wire);
}
#[test]
fn rejects_duplicate_originals_and_different_bodies_or_kinds_for_one_key() {
    let key = "a".repeat(64);
    let hash = hash(BODY.as_bytes());
    for case in 0..4 {
        let mut rows = inputs(&key, &hash);
        match case {
            0 => rows[1].original = rows[0].original,
            1 => rows[1].kind = ResolvedSourceKind::Manifest,
            2 => rows[1].text = "different",
            3 => rows[0].original.0 = 0,
            _ => unreachable!(),
        }
        assert!(SourceMap::from_resolved(&"c".repeat(64), rows.into_iter(), 0).is_err());
    }
}
#[test]
fn bulk_alias_join_is_transactional_and_process_collisions_use_source_identity() {
    let mut map = map();
    let mut store = SourceStore::default();
    let left = store
        .add("left/Café.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let right = store
        .add("right/Café.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let bad = store.add("missing", b"", SourceLimit::default()).unwrap();
    let initial = map.resolved.as_ref().unwrap().aliases.clone();
    assert!(
        map.bind_sources([left.as_ref(), bad.as_ref()].into_iter())
            .is_err()
    );
    assert!(map.resolved.as_ref().unwrap().aliases == initial);
    map.bind_sources([left.as_ref(), right.as_ref()].into_iter())
        .unwrap();
    let table = native::Table {
        sources: [left.as_ref(), right.as_ref()]
            .into_iter()
            .map(|source| native::Source {
                name: source.name().into(),
                hash: hash(source.text().as_bytes()),
                bytes: source.text().len(),
                file_id: 9_000_000,
                revision: 0,
            })
            .collect(),
        ..native::Table::default()
    };
    map.bind_native(&table).unwrap();
    let location = json!({"file_id":9_000_000,"revision":0,"source":"right/Café.rava","source_hash":hash(BODY.as_bytes())});
    assert_eq!(
        map.local_source(&location).unwrap().snapshot.name(),
        "right/Café.rava"
    );
    assert!(
        map.local_source(&json!({"file_id":9_000_000,"revision":0}))
            .is_err()
    );
    assert_eq!(
        map.revision_key(&json!({"file_id":9_000_000,"revision":0}))
            .unwrap(),
        "a".repeat(64)
    );
}
#[test]
fn hundreds_of_logical_sources_and_separate_body_arenas_are_admitted() {
    let keys: Vec<_> = (0..400).map(|n| format!("{n:064x}")).collect();
    let hash = hash(b"");
    let rows: Vec<_> = keys
        .iter()
        .enumerate()
        .map(|(n, key)| ResolvedSourceInput {
            kind: ResolvedSourceKind::Module,
            key,
            digest: &hash,
            original: (n as u64 + 1, 0),
            name: "source",
            text: "",
        })
        .collect();
    let map = SourceMap::from_resolved(&"c".repeat(64), rows.iter().copied(), 0).unwrap();
    assert_eq!(map.logical_count(), 400);
    let large = "x".repeat(MAX_MODULE);
    let manifest = "m".repeat(1024);
    let example = "e".repeat(MAX_EXAMPLE);
    let hashes = [
        hash_value(&large),
        hash_value(&manifest),
        hash_value(&example),
    ];
    let rows = [
        (ResolvedSourceKind::Module, &large),
        (ResolvedSourceKind::Manifest, &manifest),
        (ResolvedSourceKind::Example, &example),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (kind, text))| ResolvedSourceInput {
        kind,
        key: &keys[i],
        digest: &hashes[i],
        original: (i as u64 + 1, 0),
        name: "source",
        text,
    });
    assert!(SourceMap::from_resolved(&"c".repeat(64), rows, 0).is_ok());
    let excessive = "x".repeat(MAX_MODULE + 1);
    let value = ResolvedSourceInput {
        kind: ResolvedSourceKind::Module,
        key: &keys[0],
        digest: &hashes[0],
        original: (1, 0),
        name: "source",
        text: &excessive,
    };
    assert!(matches!(
        SourceMap::from_resolved(&"c".repeat(64), std::iter::once(value), 0),
        Err(WireError::Limit)
    ));
}
fn hash_value(text: &str) -> String {
    hash(text.as_bytes())
}
#[test]
fn construction_and_alias_growth_admit_exact_peaks_and_new_external_retention() {
    let key = "a".repeat(64);
    let hash = hash(BODY.as_bytes());
    let rows = inputs(&key, &hash);
    let baseline = SourceMap::from_resolved(&"c".repeat(64), rows.into_iter(), 0).unwrap();
    let owned = baseline.resolved_metadata_bytes().unwrap();
    let scratch = lines(BODY) * size_of::<usize>() * 3 + rows[1].name.len() + 1024;
    let frozen = size_of::<Vec<ResolvedSourceInput<'_>>>()
        + rows.len() * size_of::<ResolvedSourceInput<'_>>();
    let retained = MAX_METADATA - owned - scratch - frozen;
    assert!(SourceMap::from_resolved(&"c".repeat(64), rows.into_iter(), retained).is_ok());
    assert!(matches!(
        SourceMap::from_resolved(&"c".repeat(64), rows.into_iter(), retained + 1),
        Err(WireError::Limit)
    ));
    let mut map = baseline;
    let source = SourceStore::default()
        .add("right/Café.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let table = map.resolved.as_ref().unwrap();
    let merge_peak = size_of::<Vec<Alias>>() + (table.aliases.len() + 1) * size_of::<Alias>();
    map.set_resolved_retained_metadata(MAX_METADATA - owned - merge_peak + 1)
        .unwrap();
    assert_eq!(map.bind_source(&source), Err(WireError::Limit));
    assert_eq!(map.resolved_metadata_bytes(), Some(owned));
    map.set_resolved_retained_metadata(MAX_METADATA - owned - merge_peak)
        .unwrap();
    map.bind_source(&source).unwrap();
    assert!(map.set_resolved_retained_metadata(MAX_METADATA).is_err());
}

#[derive(Clone)]
struct WrongCount<I> {
    inner: I,
    claimed: usize,
}
impl<I: Iterator> Iterator for WrongCount<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.claimed, Some(self.claimed))
    }
}
impl<I: Iterator> ExactSizeIterator for WrongCount<I> {}
#[test]
fn validates_iterator_counts_before_population_can_grow() {
    let key = "a".repeat(64);
    let hash = hash(BODY.as_bytes());
    for claimed in [1, 3] {
        let rows = WrongCount {
            inner: inputs(&key, &hash).into_iter(),
            claimed,
        };
        assert!(SourceMap::from_resolved(&"c".repeat(64), rows, 0).is_err());
    }
    let mut map = map();
    let source = SourceStore::default()
        .add("left/Café.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let before = map.resolved.as_ref().unwrap().aliases.clone();
    for claimed in [0, 2] {
        assert!(
            map.bind_sources(WrongCount {
                inner: std::iter::once(source.as_ref()),
                claimed
            })
            .is_err()
        );
        assert!(map.resolved.as_ref().unwrap().aliases == before);
    }
}

#[test]
fn stateful_cloneable_iterator_is_frozen_before_metadata_measurement() {
    let calls = std::cell::Cell::new(0);
    let key = "a".repeat(64);
    let empty = hash(b"");
    let large = "x".repeat(MAX_METADATA);
    let large_hash = hash(large.as_bytes());
    let rows = (0usize..2).map(|index| {
        let call = calls.get();
        calls.set(call + 1);
        ResolvedSourceInput {
            kind: ResolvedSourceKind::Manifest,
            key: &key,
            digest: if call < 2 { &empty } else { &large_hash },
            original: (index as u64 + 1, 0),
            name: "manifest",
            text: if call < 2 { "" } else { &large },
        }
    });
    let map = SourceMap::from_resolved(&"c".repeat(64), rows, 0).unwrap();
    assert_eq!(calls.get(), 2);
    assert!(map.source_rows().all(|row| row.snapshot.text().is_empty()));
}

#[test]
fn exact_original_binding_retains_equal_pathnames_and_bytes_at_distinct_revisions() {
    let key = "a".repeat(64);
    let digest = hash(BODY.as_bytes());
    let mut rows = inputs(&key, &digest);
    rows[1].name = rows[0].name;
    rows[1].original = (rows[0].original.0, 1);
    let mut map = SourceMap::from_resolved(&"c".repeat(64), rows.into_iter(), 0).unwrap();
    let restored = SourceStore::default()
        .add(rows[1].name, BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    map.bind_resolved_originals(std::iter::once((rows[1].original, restored.as_ref())))
        .unwrap();
    let mut aliases = map.alias_targets(id(&restored)).unwrap();
    let selected = aliases.next().unwrap();
    let exact = &map
        .resolved_original(rows[1].original.0, rows[1].original.1)
        .unwrap()
        .snapshot;
    assert_eq!(selected, (exact.file(), exact.revision()));
    assert!(aliases.next().is_none());
    let table = native::Table {
        sources: vec![native::Source {
            name: rows[1].name.into(),
            file_id: rows[1].original.0,
            revision: rows[1].original.1,
            hash: digest.clone(),
            bytes: BODY.len(),
        }],
        ..native::Table::default()
    };
    map.bind_native(&table).unwrap();
    assert_eq!(
        map.alias_targets(rows[1].original).unwrap().next().unwrap(),
        selected
    );
    let before = map.resolved.as_ref().unwrap().aliases.clone();
    let other = SourceStore::default()
        .add("wrong", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    assert!(
        map.bind_resolved_originals(std::iter::once((rows[1].original, other.as_ref())))
            .is_err()
    );
    assert!(map.resolved.as_ref().unwrap().aliases == before);
}
