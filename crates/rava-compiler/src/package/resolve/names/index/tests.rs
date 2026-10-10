use super::*;

fn input() -> (BTreeMap<ModuleIdentity, Symbols>, Arc<SourceSnapshot>) {
    let mut map = BTreeMap::new();
    for owner in [
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Standalone {
            domain: Some("ação".into()),
        },
        ModuleIdentity::Project {
            domain: "App".into(),
        },
        ModuleIdentity::Core {
            catalog_digest: "c".repeat(64),
        },
        ModuleIdentity::Standard {
            bundle_digest: "s".repeat(64),
            domain: "Rava.String".into(),
        },
        ModuleIdentity::Local {
            instance: "l".repeat(64),
            domain: "Library".into(),
        },
        ModuleIdentity::Local {
            instance: "l".repeat(64),
            domain: "Library.λ".into(),
        },
        ModuleIdentity::Published {
            instance: "p".repeat(64),
            domain: "Library".into(),
        },
    ] {
        let mut symbols = Symbols::default();
        symbols.values.insert("read café".into());
        map.insert(owner, symbols);
    }
    let source = rava_source::SourceStore::default()
        .add(
            "namespace-ação.rava",
            b"# original\r\ndomain App\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    (map, source)
}

#[test]
fn borrowed_namespaces_preserve_all_owner_kinds_and_exact_query_work() {
    let (map, source) = input();
    let at = source.span(12..18).unwrap();
    let mut budget = Budget::package(32 * 1024 * 1024, at, "linked row metadata bytes");
    budget.reserve(733).unwrap();
    let index = NamespaceIndex::new(&map, &mut budget, &mut |_| Ok(())).unwrap();
    let receipt = index.metadata_bytes();
    assert_eq!(
        receipt,
        size_of::<NamespaceIndex>() + WORKSPACE + index.entries.capacity() * size_of::<Entry>()
    );
    let mut queries: Vec<_> = map.keys().cloned().collect();
    queries.push(ModuleIdentity::Project {
        domain: "Absent 😸".into(),
    });
    queries.push(ModuleIdentity::Local {
        instance: "other".into(),
        domain: "Library".into(),
    });
    for owner in &queries {
        let mut needed = 0;
        let found = index
            .get(owner, &mut |n| {
                needed += n;
                Ok(())
            })
            .unwrap();
        assert_eq!(
            found.map(std::ptr::from_ref),
            map.get(owner).map(std::ptr::from_ref)
        );
        assert!(needed > 0);
        for short in [0, 1] {
            let mut used = 9;
            let maximum = 9 + 2 * needed - short;
            let mut charge = |n| {
                used += n;
                if used > maximum {
                    Err(d::limit(
                        "prepared import work",
                        maximum as u64,
                        used as u64,
                        Some(at),
                    ))
                } else {
                    Ok(())
                }
            };
            index.get(owner, &mut charge).unwrap();
            let result = index.get(owner, &mut charge);
            assert_eq!(result.is_ok(), short == 0);
            if let Err(error) = result {
                assert_eq!(error.code, "E_LIMIT");
                assert!(error.labels.iter().any(|label| label.span == at));
            }
            assert_eq!(used, 9 + 2 * needed);
        }
    }
    assert_eq!(index.metadata_bytes(), receipt);
    assert_eq!(budget.used(), 733 + receipt);
}

#[test]
fn index_construction_admits_actual_capacity_and_first_refusal_without_mutation() {
    let (map, source) = input();
    let at = source.span(12..18).unwrap();
    let mut needed = 0;
    let mut budget = Budget::package(32 * 1024 * 1024, at, "linked row metadata bytes");
    budget.reserve(733).unwrap();
    let index = NamespaceIndex::new(&map, &mut budget, &mut |n| {
        needed += n;
        Ok(())
    })
    .unwrap();
    let peak = budget.peak();
    assert_eq!(budget.used(), 733 + index.metadata_bytes());
    for short in [0, 1] {
        let mut budget = Budget::package(peak - short, at, "linked row metadata bytes");
        budget.reserve(733).unwrap();
        let result = NamespaceIndex::new(&map, &mut budget, &mut |_| Ok(()));
        assert_eq!(result.is_ok(), short == 0);
        if let Err(error) = result {
            assert_eq!(error.code, "E_LIMIT");
        }
    }
    for short in [0, 1] {
        let mut used = 11;
        let maximum = 11 + needed - short;
        let mut budget = Budget::package(peak, at, "linked row metadata bytes");
        budget.reserve(733).unwrap();
        let result = NamespaceIndex::new(&map, &mut budget, &mut |n| {
            used += n;
            if used > maximum {
                Err(d::limit(
                    "prepared import work",
                    maximum as u64,
                    used as u64,
                    Some(at),
                ))
            } else {
                Ok(())
            }
        });
        assert_eq!(result.is_ok(), short == 0);
        assert_eq!(used, 11 + needed);
    }
    let expected = d::limit("prepared import work", 0, 1, Some(at));
    let mut calls = 0;
    let result = NamespaceIndex::new(&map, &mut budget, &mut |_| {
        calls += 1;
        Err(expected.clone())
    });
    assert_eq!(result.err().unwrap(), expected);
    assert_eq!(calls, 1);
    assert_eq!(map.len(), 8);
    for (owner, symbols) in &map {
        assert!(std::ptr::eq(
            index.get(owner, &mut |_| Ok(())).unwrap().unwrap(),
            symbols
        ));
        assert_eq!(symbols.values.iter().next().unwrap(), "read café");
    }
}
