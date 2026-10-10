use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn digest(n: usize) -> Digest {
    Digest::parse(&format!("{n:064x}")).unwrap()
}
fn source() -> SourceId {
    SourceId::parse(&format!("source:{:032x}", 1)).unwrap()
}
fn package(n: usize) -> PackageId {
    PackageId {
        source_id: source(),
        package_key: PackageKey::parse(&format!("package:{n:032x}")).unwrap(),
    }
}
fn name(n: usize) -> PackageName {
    PackageName::parse(&format!("p{n}")).unwrap()
}
fn version(n: usize) -> Version {
    Version::parse(&format!("{n}.0.0")).unwrap()
}
fn alias(n: usize) -> Alias {
    Alias::parse(&format!("P{n}")).unwrap()
}
fn dep(n: usize, requirement: &str) -> Dependency {
    Dependency {
        alias: alias(n),
        target: DependencyTarget::Published {
            package: package(n),
            name: name(n),
            requirement: Requirement::parse(requirement).unwrap(),
        },
        origin: None,
    }
}
fn manifest() -> ManifestProjection {
    ManifestProjection {
        name: None,
        version: None,
        dependencies: Vec::new(),
        modules: Vec::new(),
        exports: Vec::new(),
        standard: Vec::new(),
        admitted_bytes: 128,
    }
}
fn candidate(p: usize, v: usize, dependencies: Vec<Dependency>) -> Candidate {
    let release = ReleaseId {
        package: package(p),
        version: version(v),
        content_digest: digest(p * 100 + v),
    };
    Candidate {
        release: release.clone(),
        manifest_digest: digest(p * 1000 + v),
        manifest: ManifestProjection {
            name: Some(name(p)),
            version: Some(version(v)),
            dependencies,
            ..manifest()
        },
        publication: Publication {
            release,
            publisher: Publisher {
                source_id: source(),
                principal_key: PrincipalKey::parse(&format!("publisher:{:032x}", 1)).unwrap(),
            },
            authorization_digest: digest(1),
            published_at: "2026-09-27T00:00:00Z".into(),
        },
        state: CandidateState::Available,
        state_reason: None,
    }
}
fn request(dependencies: Vec<Dependency>, candidates: Vec<Candidate>) -> ResolveRequest {
    let mut packages: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let compatibility = candidates
        .iter()
        .map(|c| CandidateCompatibility {
            release: c.release.clone(),
            selected_build_configuration_digest: digest(20),
            state: CompatibilityState::Supported,
            reason: None,
        })
        .collect();
    for c in candidates {
        packages
            .entry(c.release.package.clone())
            .or_default()
            .push(c);
    }
    ResolveRequest {
        root_manifest_digest: digest(10),
        language_profile: "M06-04-tasks".into(),
        expected_standard_bundle_digest: digest(11),
        local_snapshots: vec![LocalSnapshot {
            node: 0,
            input_digest: digest(12),
            manifest: ManifestProjection {
                dependencies,
                ..manifest()
            },
        }],
        sources: vec![SourceSnapshot {
            source_id: source(),
            snapshot_digest: digest(13),
            observed_at: "2026-09-27T00:00:00Z".into(),
            trust_observation_digest: digest(14),
            admitted: true,
            admitted_metadata_bytes: 0,
            packages: packages
                .into_iter()
                .map(|(package, candidates)| PackageCandidates {
                    package,
                    names: vec![candidates[0].manifest.name.clone().unwrap()],
                    complete: true,
                    candidates,
                })
                .collect(),
        }],
        compatibility,
        previous: None,
        selection: Selection::Fresh,
        selected_build_configuration_digest: digest(20),
        verified_available: BTreeSet::new(),
    }
}
fn selected(request: &ResolveRequest) -> Vec<(PackageId, Version)> {
    resolve(request)
        .unwrap()
        .selected
        .into_iter()
        .map(|s| (s.release.package, s.release.version))
        .collect()
}
fn failure(request: &ResolveRequest) -> Box<Failure> {
    resolve(request).unwrap_err()
}

#[test]
fn checked_identity_grammar_and_serde_reject_invalid_or_ambiguous_inputs() {
    for bad in [
        "source:1",
        "source:FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
        "source:0000000000000000000000000000000é",
        "source:000000000000000000000000000000000",
    ] {
        assert!(SourceId::parse(bad).is_err());
    }
    assert!(Digest::parse(&"f".repeat(64)).is_ok());
    assert!(Digest::parse(&"f".repeat(65)).is_err());
    for bad in ["", "UPPER", "-a", "a-", "a--b", "a_b", "7abc", "ação"] {
        assert!(PackageName::parse(bad).is_err(), "{bad}");
    }
    assert!(PackageName::parse(&"a".repeat(64)).is_ok());
    assert!(PackageName::parse(&"a".repeat(65)).is_err());
    for bad in ["", "Core", "lower", "A.B", "Á", "A-"] {
        assert!(Alias::parse(bad).is_err());
    }
    let id = package(1);
    let json = serde_json::to_string(&id).unwrap();
    assert_eq!(serde_json::from_str::<PackageId>(&json).unwrap(), id);
    assert!(serde_json::from_str::<PackageId>(&json.replacen('{', "{\"extra\":1,", 1)).is_err());
    assert!(
        serde_json::from_str::<PackageId>(&json.replacen(
            '{',
            &format!("{{\"source_id\":\"{}\",", source()),
            1
        ))
        .is_err()
    );
    assert!(serde_json::from_str::<Version>("\"1.0\"").is_err());
}
#[test]
fn version_order_grammar_and_numeric_prerelease_boundaries() {
    let ordered = [
        "0.9.9",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.2",
        "1.0.0-alpha.10",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
        "2.0.0",
    ];
    for pair in ordered.windows(2) {
        assert!(Version::parse(pair[0]).unwrap() < Version::parse(pair[1]).unwrap());
    }
    assert!(
        Version::parse("1.0.0-9999999999999999999999999999999999999999").unwrap()
            > Version::parse("1.0.0-99999999999999999999").unwrap()
    );
    assert!(Version::parse("4294967295.4294967295.4294967295").is_ok());
    for bad in [
        "1",
        "1.0",
        "1.0.0.0",
        "01.0.0",
        "1.00.0",
        "1.0.01",
        "1.0.0+meta",
        "1.0.0-",
        "1.0.0-a..b",
        "1.0.0-01",
        "1.0.0-a.01",
        "1.0.0-α",
        "1.0.0 ",
        "4294967296.0.0",
        "-1.0.0",
        "1.0.0-a_b",
    ] {
        assert!(Version::parse(bad).is_err(), "{bad}");
    }
    assert!(Version::parse(&format!("1.0.0-{}", "a".repeat(64))).is_ok());
    assert!(Version::parse(&format!("1.0.0-{}", "a".repeat(65))).is_err());
    assert!(
        Version::parse(&format!(
            "4294967295.4294967295.4294967295-{}",
            "a".repeat(63)
        ))
        .is_ok()
    );
    assert!(
        Version::parse(&format!(
            "4294967295.4294967295.4294967295-{}",
            "a".repeat(64)
        ))
        .is_err()
    );
}
#[test]
fn requirements_have_exact_syntax_and_stable_half_open_ranges() {
    let range = Requirement::parse(">=0.4.0 <0.5.0").unwrap();
    assert!(range.matches(&Version::parse("0.4.0").unwrap()));
    assert!(range.matches(&Version::parse("0.4.99").unwrap()));
    assert!(!range.matches(&Version::parse("0.5.0").unwrap()));
    assert!(!range.matches(&Version::parse("0.4.1-a").unwrap()));
    assert!(
        Requirement::parse("0.4.1-a")
            .unwrap()
            .matches(&Version::parse("0.4.1-a").unwrap())
    );
    for bad in [
        "",
        "^1.0.0",
        "~1.0.0",
        "*",
        ">=1.0.0",
        ">=1.0.0  <2.0.0",
        ">=1.0.0\t<2.0.0",
        ">=1.0.0 <2.0.0 ",
        ">=1.0.0-a <2.0.0",
        ">=2.0.0 <2.0.0",
        ">=3.0.0 <2.0.0",
        "1.0.0 || 2.0.0",
    ] {
        assert!(Requirement::parse(bad).is_err(), "{bad}");
    }
}
#[test]
fn compatible_diamond_selects_one_release_and_incompatible_retains_both_origins() {
    let mut r = request(
        vec![dep(1, "1.0.0"), dep(2, "1.0.0")],
        vec![
            candidate(1, 1, vec![dep(3, ">=1.0.0 <3.0.0")]),
            candidate(2, 1, vec![dep(3, ">=2.0.0 <4.0.0")]),
            candidate(3, 1, vec![]),
            candidate(3, 2, vec![]),
            candidate(3, 3, vec![]),
        ],
    );
    assert_eq!(
        selected(&r),
        vec![
            (package(1), version(1)),
            (package(2), version(1)),
            (package(3), version(2))
        ]
    );
    r.sources[0].packages[0].candidates[0].manifest.dependencies[0] = dep(3, "1.0.0");
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Conflict);
    assert_eq!(error.package, Some(package(3)));
    assert_eq!(error.origin_count, 2);
    assert_eq!(error.origins[0].path, vec![alias(1), alias(3)]);
    assert_eq!(error.origins[1].path, vec![alias(2), alias(3)]);
}
#[test]
fn backtracking_restores_branch_dependencies_and_orders_currently_reachable_identity() {
    let r = request(
        vec![dep(9, ">=1.0.0 <3.0.0")],
        vec![
            candidate(9, 2, vec![dep(1, "1.0.0")]),
            candidate(9, 1, vec![dep(1, "2.0.0")]),
            candidate(1, 1, vec![]),
            candidate(1, 2, vec![]),
        ],
    );
    assert_eq!(
        selected(&r),
        vec![(package(1), version(1)), (package(9), version(2))]
    );
    let r = request(
        vec![dep(9, ">=1.0.0 <3.0.0")],
        vec![
            candidate(9, 2, vec![dep(1, "3.0.0")]),
            candidate(9, 1, vec![dep(2, "1.0.0")]),
            candidate(1, 1, vec![]),
            candidate(2, 1, vec![]),
        ],
    );
    assert_eq!(
        selected(&r),
        vec![(package(2), version(1)), (package(9), version(1))]
    );
}
#[test]
fn complete_inputs_prevent_missing_metadata_becoming_fallback_or_conflict() {
    let mut r = request(
        vec![dep(9, ">=1.0.0 <3.0.0")],
        vec![
            candidate(9, 2, vec![dep(1, "1.0.0")]),
            candidate(9, 1, vec![]),
        ],
    );
    assert_eq!(failure(&r).kind, FailureKind::InputsMissing);
    r.sources[0].packages[0].complete = false;
    assert_eq!(failure(&r).kind, FailureKind::InputsMissing);
    r.sources[0].admitted = false;
    assert_eq!(failure(&r).kind, FailureKind::SourceNotAdmitted);
}
#[test]
fn permutation_changes_neither_selection_edges_paths_context_nor_observations() {
    let mut r = request(
        vec![dep(2, "1.0.0"), dep(1, "1.0.0")],
        vec![
            candidate(2, 1, vec![dep(3, ">=1.0.0 <3.0.0")]),
            candidate(1, 1, vec![dep(3, ">=1.0.0 <3.0.0")]),
            candidate(3, 1, vec![]),
            candidate(3, 2, vec![]),
        ],
    );
    r.sources[0].packages[0].candidates[0].manifest.standard = vec!["Rava.String".into()];
    let first = resolve(&r).unwrap();
    r.sources.reverse();
    r.compatibility.reverse();
    r.local_snapshots[0].manifest.dependencies.reverse();
    for source in &mut r.sources {
        source.packages.reverse();
        for package in &mut source.packages {
            package.names.reverse();
            package.candidates.reverse();
        }
    }
    let second = resolve(&r).unwrap();
    assert_eq!(first.selected, second.selected);
    assert_eq!(first.edges, second.edges);
    assert_eq!(first.semantic_context, second.semantic_context);
    assert_eq!(first.source_observations, second.source_observations);
    assert_eq!(first.candidate_attempts, second.candidate_attempts);
    assert_eq!(
        first
            .constraints
            .iter()
            .map(|c| &c.path)
            .collect::<Vec<_>>(),
        second
            .constraints
            .iter()
            .map(|c| &c.path)
            .collect::<Vec<_>>()
    );
    let child = first
        .constraints
        .iter()
        .find(|c| c.package == package(3))
        .unwrap();
    assert_eq!(child.path, vec![alias(1), alias(3)]);
    assert_eq!(
        first.semantic_context.standard_bundle_digest,
        Some(digest(11))
    );
}
#[test]
fn pins_and_update_closure_keep_outside_releases_exact() {
    let mut r = request(
        vec![dep(1, ">=1.0.0 <3.0.0"), dep(2, ">=1.0.0 <3.0.0")],
        vec![
            candidate(1, 1, vec![dep(3, "1.0.0")]),
            candidate(1, 2, vec![dep(3, "2.0.0")]),
            candidate(2, 1, vec![]),
            candidate(2, 2, vec![]),
            candidate(3, 1, vec![]),
            candidate(3, 2, vec![]),
        ],
    );
    r.previous = Some(vec![
        PreviousSelection {
            release: candidate(1, 1, vec![]).release,
            dependencies: vec![package(3)],
        },
        PreviousSelection {
            release: candidate(2, 1, vec![]).release,
            dependencies: vec![],
        },
        PreviousSelection {
            release: candidate(3, 1, vec![]).release,
            dependencies: vec![],
        },
    ]);
    r.selection = Selection::Retain;
    assert_eq!(
        selected(&r),
        vec![
            (package(1), version(1)),
            (package(2), version(1)),
            (package(3), version(1))
        ]
    );
    r.selection = Selection::Update {
        packages: vec![package(1)],
    };
    assert_eq!(
        selected(&r),
        vec![
            (package(1), version(2)),
            (package(2), version(1)),
            (package(3), version(2))
        ]
    );
    r.local_snapshots[0].manifest.dependencies[1] = dep(2, "2.0.0");
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Conflict);
    assert_eq!(error.additional_update, Some(package(2)));
    r.local_snapshots[0].manifest.dependencies.pop();
    assert_eq!(
        selected(&r),
        vec![(package(1), version(2)), (package(3), version(2))]
    );
    r.selection = Selection::Fresh;
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    r.selection = Selection::Update {
        packages: vec![package(2), package(1)],
    };
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    r.selection = Selection::Update { packages: vec![] };
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
}
#[test]
fn yanks_blocks_and_withheld_availability_follow_explicit_policy() {
    let mut r = request(
        vec![dep(1, ">=1.0.0 <3.0.0")],
        vec![candidate(1, 1, vec![]), candidate(1, 2, vec![])],
    );
    r.sources[0].packages[0].candidates[1].state = CandidateState::Yanked;
    r.sources[0].packages[0].candidates[1].state_reason = Some("Replaced documentation".into());
    assert_eq!(selected(&r), vec![(package(1), version(1))]);
    r.local_snapshots[0].manifest.dependencies[0] = dep(1, "2.0.0");
    assert_eq!(
        resolve(&r).unwrap().selected[0].yank_reason.as_deref(),
        Some("Replaced documentation")
    );
    let pinned = r.sources[0].packages[0].candidates[1].release.clone();
    r.previous = Some(vec![PreviousSelection {
        release: pinned.clone(),
        dependencies: vec![],
    }]);
    r.selection = Selection::Retain;
    r.local_snapshots[0].manifest.dependencies[0] = dep(1, ">=1.0.0 <3.0.0");
    assert_eq!(selected(&r), vec![(package(1), version(2))]);
    r.sources[0].packages[0].candidates[1].state = CandidateState::Blocked;
    r.verified_available.insert(pinned.clone());
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    r.sources[0].packages[0].candidates[1].state = CandidateState::Withheld;
    r.verified_available.clear();
    assert_eq!(failure(&r).kind, FailureKind::Conflict);
    r.verified_available.insert(pinned);
    assert_eq!(selected(&r), vec![(package(1), version(2))]);
}
#[test]
fn compatibility_must_be_complete_unique_and_bind_current_build() {
    let original = request(
        vec![dep(1, ">=1.0.0 <3.0.0")],
        vec![candidate(1, 1, vec![]), candidate(1, 2, vec![])],
    );
    let mut r = original.clone();
    r.compatibility.pop();
    assert_eq!(failure(&r).kind, FailureKind::InputsMissing);
    let mut r = original.clone();
    r.compatibility.push(r.compatibility[0].clone());
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    let mut r = original.clone();
    r.compatibility[0].selected_build_configuration_digest = digest(42);
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    let mut r = original.clone();
    r.compatibility[1].state = CompatibilityState::Unsupported;
    assert_eq!(selected(&r), vec![(package(1), version(1))]);
    r.compatibility[0].state = CompatibilityState::Unsupported;
    assert_eq!(failure(&r).kind, FailureKind::UnsupportedContext);
}
#[test]
fn immutable_metadata_and_normalized_manifest_are_checked_before_selection() {
    let original = request(vec![dep(1, "1.0.0")], vec![candidate(1, 1, vec![])]);
    let mut r = original.clone();
    r.sources.push(r.sources[0].clone());
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    let mut r = original.clone();
    let duplicate = r.sources[0].packages[0].clone();
    r.sources[0].packages.push(duplicate);
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    let mut r = original.clone();
    let duplicate = r.sources[0].packages[0].candidates[0].clone();
    r.sources[0].packages[0].candidates.push(duplicate);
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    let mut r = original.clone();
    let mut c = r.sources[0].packages[0].candidates[0].clone();
    c.release.content_digest = digest(999);
    c.publication.release = c.release.clone();
    r.sources[0].packages[0].candidates.push(c);
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    let mut r = original.clone();
    r.sources[0].packages[0].candidates[0]
        .publication
        .release
        .content_digest = digest(999);
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    let mut r = original.clone();
    r.sources[0].packages[0].candidates[0].manifest.version = Some(version(2));
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    let mut r = original.clone();
    r.sources[0].packages[0].candidates[0]
        .manifest
        .exports
        .push("Missing".into());
    assert_eq!(failure(&r).kind, FailureKind::ModuleNotExported);
    let mut r = original.clone();
    r.sources[0].packages[0].candidates[0]
        .manifest
        .dependencies
        .push(Dependency {
            alias: alias(3),
            target: DependencyTarget::Local { node: 0 },
            origin: None,
        });
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    let mut r = original.clone();
    r.sources[0].packages[0].names = vec![PackageName::parse("renamed").unwrap()];
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    let mut r = original.clone();
    r.local_snapshots[0].manifest.dependencies.push(Dependency {
        alias: Alias::parse("P1").unwrap(),
        ..dep(2, "1.0.0")
    });
    assert_eq!(failure(&r).kind, FailureKind::NameCollision);
    let mut r = original;
    r.sources[0].packages[0].candidates[0].state_reason = Some("untrusted\nterminal".into());
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
}
#[test]
fn cycles_reject_branches_and_local_discovery_is_canonical() {
    let mut r = request(
        vec![dep(1, ">=1.0.0 <3.0.0")],
        vec![
            candidate(1, 1, vec![]),
            candidate(1, 2, vec![dep(2, "1.0.0")]),
            candidate(2, 1, vec![dep(1, "2.0.0")]),
        ],
    );
    assert_eq!(selected(&r), vec![(package(1), version(1))]);
    r.local_snapshots[0].manifest.dependencies = vec![dep(1, "2.0.0")];
    assert_eq!(failure(&r).kind, FailureKind::Cycle);
    let mut r = request(vec![], vec![]);
    r.local_snapshots[0].manifest.dependencies = vec![Dependency {
        alias: alias(1),
        target: DependencyTarget::Local { node: 1 },
        origin: None,
    }];
    r.local_snapshots.push(LocalSnapshot {
        node: 1,
        input_digest: digest(33),
        manifest: ManifestProjection {
            name: Some(name(1)),
            version: Some(version(1)),
            ..manifest()
        },
    });
    assert!(resolve(&r).is_ok());
    r.local_snapshots[1].manifest.dependencies = vec![Dependency {
        alias: alias(2),
        target: DependencyTarget::Local { node: 0 },
        origin: None,
    }];
    assert_eq!(failure(&r).kind, FailureKind::Cycle);
    r.local_snapshots[1].manifest.dependencies.clear();
    r.local_snapshots[1].node = 7;
    assert_eq!(failure(&r).kind, FailureKind::InputsMissing);
    r.local_snapshots[0].manifest.dependencies[0].target = DependencyTarget::Local { node: 7 };
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
}
#[test]
fn exact_attempt_and_admission_limits_are_distinct_from_conflict() {
    let mut r = request(vec![dep(1, "1.0.0")], vec![candidate(1, 1, vec![])]);
    assert_eq!(
        super::resolver::resolve_limited(&r, 1)
            .unwrap()
            .candidate_attempts,
        1
    );
    let error = super::resolver::resolve_limited(&r, 0).unwrap_err();
    assert_eq!(error.kind, FailureKind::Limit);
    assert_eq!(
        error.budget.unwrap(),
        ExhaustedBudget {
            name: "candidate attempts",
            maximum: 0,
            observed: 1
        }
    );
    r.sources[0].packages[0].candidates[0]
        .manifest
        .admitted_bytes = MAX_MANIFEST_BYTES;
    assert!(resolve(&r).is_ok());
    r.sources[0].packages[0].candidates[0]
        .manifest
        .admitted_bytes += 1;
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Limit);
    assert_eq!(error.package, Some(package(1)));
    assert_eq!(error.node, Some(NodeId::Published(package(1))));
    assert_eq!(
        error.release,
        Some(r.sources[0].packages[0].candidates[0].release.clone())
    );
    r.sources[0].packages[0].candidates[0]
        .manifest
        .admitted_bytes = 128;
    r.sources[0].admitted_metadata_bytes = MAX_METADATA_BYTES - 128 - 256;
    assert!(resolve(&r).is_ok());
    r.sources[0].admitted_metadata_bytes += 1;
    assert_eq!(failure(&r).kind, FailureKind::Limit);
    let candidates = (1..=MAX_CANDIDATES_PER_PACKAGE)
        .map(|v| candidate(1, v, vec![]))
        .collect();
    let mut r = request(vec![dep(1, ">=1.0.0 <1000.0.0")], candidates);
    assert_eq!(selected(&r), vec![(package(1), version(256))]);
    r.sources[0].packages[0]
        .candidates
        .push(candidate(1, 257, vec![]));
    assert_eq!(failure(&r).kind, FailureKind::Limit);
}
#[test]
fn depth_and_published_module_limits_accept_exact_boundary() {
    for count in [MAX_DEPTH - 1, MAX_DEPTH] {
        let candidates = (1..=count)
            .map(|i| {
                candidate(
                    i,
                    1,
                    if i == count {
                        vec![]
                    } else {
                        vec![dep(i + 1, "1.0.0")]
                    },
                )
            })
            .collect();
        let r = request(vec![dep(1, "1.0.0")], candidates);
        if count == MAX_DEPTH - 1 {
            assert_eq!(resolve(&r).unwrap().selected.len(), count);
        } else {
            let error = failure(&r);
            assert_eq!(error.budget.unwrap().name, "package dependency depth");
            assert_eq!(error.package, Some(package(MAX_DEPTH)));
            assert_eq!(error.node, Some(NodeId::Published(package(MAX_DEPTH))));
            assert_eq!(error.path.len(), MAX_DEPTH + 1);
            assert_eq!(error.path.first(), Some(&NodeId::Local(0)));
            assert_eq!(
                error.path.last(),
                Some(&NodeId::Published(package(MAX_DEPTH)))
            );
        }
    }
    let mut r = request(vec![dep(1, "1.0.0")], vec![candidate(1, 1, vec![])]);
    r.local_snapshots[0].manifest.modules = (0..MAX_MODULES).map(|i| format!("M{i}")).collect();
    assert!(resolve(&r).is_ok());
    r.sources[0].packages[0].candidates[0].manifest.modules = vec!["Extra".into()];
    // The complete local/published ModuleId union belongs to materialization.
    assert!(resolve(&r).is_ok());
    r.sources[0].packages[0].candidates[0].manifest.modules =
        (0..MAX_MODULES).map(|i| format!("M{i}")).collect();
    assert!(resolve(&r).is_ok());
    let mut extra = candidate(2, 1, vec![]);
    extra.manifest.modules = vec!["Extra".into()];
    let r = request(
        vec![dep(1, "1.0.0"), dep(2, "1.0.0")],
        vec![r.sources[0].packages[0].candidates[0].clone(), extra],
    );
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Limit);
    assert_eq!(error.package, Some(package(2)));
    assert_eq!(error.node, Some(NodeId::Published(package(2))));
    assert_eq!(error.origins.len(), 1);
    assert_eq!(error.origins[0].path, vec![alias(2)]);
    assert_eq!(error.budget.unwrap().observed, MAX_MODULES + 1);
}

fn wide_local_request(count: usize) -> ResolveRequest {
    let mut r = request(vec![], vec![]);
    r.local_snapshots = (0..count)
        .map(|node| {
            let dependencies = (node * MAX_DIRECT_EDGES + 1
                ..((node + 1) * MAX_DIRECT_EDGES + 1).min(count))
                .map(|child| Dependency {
                    alias: Alias::parse(&format!("N{child:05}")).unwrap(),
                    target: DependencyTarget::Local { node: child as u32 },
                    origin: None,
                })
                .collect();
            LocalSnapshot {
                node: node as u32,
                input_digest: digest(node),
                manifest: ManifestProjection {
                    name: (node != 0).then(|| name(1)),
                    version: (node != 0).then(|| version(1)),
                    dependencies,
                    modules: vec!["Shared".into()],
                    ..manifest()
                },
            }
        })
        .collect();
    r
}

#[test]
fn local_discovery_admission_counts_physical_nodes_before_materialization() {
    for count in [MAX_INSTANCES + 1, MAX_LOCAL_SNAPSHOTS] {
        let r = wide_local_request(count);
        let resolved = resolve(&r).unwrap();
        assert!(resolved.selected.is_empty());
        assert_eq!(resolved.edges.len(), count - 1);
    }
    let error = failure(&wide_local_request(MAX_LOCAL_SNAPSHOTS + 1));
    assert_eq!(
        error.budget.unwrap(),
        ExhaustedBudget {
            name: "local snapshots",
            maximum: MAX_LOCAL_SNAPSHOTS,
            observed: MAX_LOCAL_SNAPSHOTS + 1,
        }
    );
    let mut r = wide_local_request(MAX_LOCAL_SNAPSHOTS);
    r.local_snapshots
        .last_mut()
        .unwrap()
        .manifest
        .dependencies
        .push(Dependency {
            alias: Alias::parse("Extra").unwrap(),
            target: DependencyTarget::Local {
                node: (MAX_LOCAL_SNAPSHOTS - 2) as u32,
            },
            origin: None,
        });
    let error = failure(&r);
    assert_eq!(error.budget.unwrap().observed, MAX_EDGES + 1);
}

#[test]
fn published_instances_keep_the_exact_lower_bound_with_a_local_root() {
    for count in [MAX_INSTANCES - 1, MAX_INSTANCES] {
        let children = |node: usize| {
            (node * MAX_DIRECT_EDGES + 1..((node + 1) * MAX_DIRECT_EDGES + 1).min(count + 1))
                .map(|child| dep(child, "1.0.0"))
                .collect::<Vec<_>>()
        };
        let candidates = (1..=count)
            .map(|node| candidate(node, 1, children(node)))
            .collect();
        let r = request(children(0), candidates);
        if count == MAX_INSTANCES - 1 {
            assert_eq!(resolve(&r).unwrap().selected.len(), count);
        } else {
            let error = failure(&r);
            assert_eq!(
                error.budget.unwrap(),
                ExhaustedBudget {
                    name: "selected package instances",
                    maximum: MAX_INSTANCES,
                    observed: MAX_INSTANCES + 1,
                }
            );
        }
    }
}
#[test]
fn original_snapshot_evidence_survives_conflict() {
    let mut store = rava_source::SourceStore::default();
    let snapshot = store
        .add(
            "project/rava.toml",
            b"version = \"2.0.0\"",
            rava_source::SourceLimit { max_bytes: 1024 },
        )
        .unwrap();
    let span = snapshot.span(11..16).unwrap();
    let mut dependency = dep(1, "2.0.0");
    dependency.origin = Some(SourceOrigin::new((*snapshot).clone(), span).unwrap());
    let r = request(vec![dependency], vec![candidate(1, 1, vec![])]);
    let error = failure(&r);
    let retained = error.origins[0].origin.as_ref().unwrap();
    assert_eq!(retained.snapshot().slice(retained.span()).unwrap(), "2.0.0");
    assert_eq!(retained.span(), span);
    let other = store
        .add(
            "other",
            b"different",
            rava_source::SourceLimit { max_bytes: 1024 },
        )
        .unwrap();
    assert!(SourceOrigin::new((*other).clone(), span).is_err());
}
#[test]
fn instance_identity_is_alias_sorted_context_bound_and_separates_owner_kind() {
    let context = SemanticContext {
        language_profile: "profile".into(),
        standard_bundle_digest: None,
    };
    let mut instance = Instance::Published {
        release: candidate(1, 1, vec![]).release,
        semantic_context: context.clone(),
        dependencies: vec![
            InstanceDependency {
                alias: alias(2),
                instance: digest(2),
            },
            InstanceDependency {
                alias: alias(1),
                instance: digest(1),
            },
        ],
    };
    let original = instance.digest().unwrap();
    if let Instance::Published { dependencies, .. } = &mut instance {
        dependencies.reverse();
    }
    assert_eq!(instance.digest().unwrap(), original);
    if let Instance::Published {
        semantic_context, ..
    } = &mut instance
    {
        semantic_context.standard_bundle_digest = Some(digest(7));
    }
    assert_ne!(instance.digest().unwrap(), original);
    let local = Instance::Local {
        local_content_digest: digest(101),
        semantic_context: context,
        dependencies: vec![],
    };
    assert_ne!(local.digest().unwrap(), original);
    if let Instance::Published { dependencies, .. } = &mut instance {
        dependencies.push(dependencies[0].clone());
    }
    assert!(instance.digest().is_err());
}

/// Independently enumerate all fixed-node version tuples in preference order.
/// This oracle uses integer interval checks, with no production Version,
/// Requirement, propagation or traversal implementation.
#[test]
fn finite_oracle_checks_256_generated_three_package_graphs() {
    let mut seed = 0x62_u32;
    let mut conflicts = 0;
    let mut solutions = 0;
    for _ in 0..256 {
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        let mut rules = [[[0usize; 2]; 3]; 3];
        let root_rules: [(bool, usize); 3] =
            std::array::from_fn(|_| (next() % 3 == 0, (next() % 3 + 1) as usize));
        let mut candidates = Vec::new();
        for (package_index, package_rules) in rules.iter_mut().enumerate() {
            for (version_index, rule) in package_rules.iter_mut().enumerate() {
                let choice = (next() % 5) as usize;
                *rule = [choice, (next() % 3 + 1) as usize];
                let dependencies = if package_index < 2 && choice != 0 {
                    let minimum = rule[1];
                    vec![dep(
                        package_index + 2,
                        &if choice == 4 {
                            format!("{minimum}.0.0")
                        } else {
                            format!(">={minimum}.0.0 <4.0.0")
                        },
                    )]
                } else {
                    vec![]
                };
                candidates.push(candidate(
                    package_index + 1,
                    version_index + 1,
                    dependencies,
                ));
            }
        }
        let mut expected = None;
        'tuples: for a in (1..=3).rev() {
            for b in (1..=3).rev() {
                for c in (1..=3).rev() {
                    let tuple = [a, b, c];
                    let root_valid = (0..3).all(|p| {
                        if root_rules[p].0 {
                            tuple[p] == root_rules[p].1
                        } else {
                            tuple[p] >= root_rules[p].1
                        }
                    });
                    let valid = root_valid
                        && (0..2).all(|p| {
                            let [choice, minimum] = rules[p][tuple[p] - 1];
                            choice == 0
                                || if choice == 4 {
                                    tuple[p + 1] == minimum
                                } else {
                                    tuple[p + 1] >= minimum
                                }
                        });
                    if valid {
                        expected = Some(tuple);
                        break 'tuples;
                    }
                }
            }
        }
        let r = request(
            root_rules
                .into_iter()
                .enumerate()
                .map(|(p, (exact, minimum))| {
                    dep(
                        p + 1,
                        &if exact {
                            format!("{minimum}.0.0")
                        } else {
                            format!(">={minimum}.0.0 <4.0.0")
                        },
                    )
                })
                .collect(),
            candidates,
        );
        match expected {
            Some(tuple) => {
                solutions += 1;
                assert_eq!(
                    selected(&r),
                    tuple
                        .into_iter()
                        .enumerate()
                        .map(|(p, v)| (package(p + 1), version(v)))
                        .collect::<Vec<_>>()
                );
            }
            None => {
                conflicts += 1;
                assert_eq!(failure(&r).kind, FailureKind::Conflict);
            }
        }
    }
    assert!(solutions > 0 && conflicts > 0);
}

#[test]
fn selected_instance_and_direct_edge_boundaries_are_exact() {
    let mut r = request(
        (1..=64).map(|p| dep(p, "1.0.0")).collect(),
        (1..=255)
            .map(|p| {
                let dependencies = if p <= 64 {
                    ((p + 64)..=255)
                        .step_by(64)
                        .map(|c| dep(c, "1.0.0"))
                        .collect()
                } else {
                    vec![]
                };
                candidate(p, 1, dependencies)
            })
            .collect(),
    );
    assert_eq!(resolve(&r).unwrap().selected.len(), 255);
    let last = candidate(256, 1, vec![]);
    r.compatibility.push(CandidateCompatibility {
        release: last.release.clone(),
        selected_build_configuration_digest: digest(20),
        state: CompatibilityState::Supported,
        reason: None,
    });
    r.sources[0].packages.push(PackageCandidates {
        package: package(256),
        names: vec![name(256)],
        complete: true,
        candidates: vec![last],
    });
    r.sources[0].packages[63].candidates[0]
        .manifest
        .dependencies
        .push(dep(256, "1.0.0"));
    assert_eq!(
        failure(&r).budget.unwrap().name,
        "selected package instances"
    );
    r.local_snapshots[0]
        .manifest
        .dependencies
        .push(dep(65, "1.0.0"));
    assert_eq!(failure(&r).budget.unwrap().name, "direct dependency edges");
}

#[test]
fn selected_total_edges_and_conflict_origin_bounds_are_exact() {
    let mut r = request(
        (1..=64).map(|p| dep(p, "1.0.0")).collect(),
        (1..=128)
            .map(|p| {
                candidate(
                    p,
                    1,
                    if p <= 64 {
                        (65..128).map(|c| dep(c, "1.0.0")).collect()
                    } else {
                        vec![]
                    },
                )
            })
            .collect(),
    );
    assert_eq!(resolve(&r).unwrap().edges.len(), MAX_EDGES);
    r.sources[0].packages[0].candidates[0]
        .manifest
        .dependencies
        .push(dep(128, "1.0.0"));
    assert_eq!(
        failure(&r).budget.unwrap().name,
        "selected dependency edges"
    );

    let mut candidates: Vec<_> = (1..=64)
        .map(|p| {
            let mut left = dep(65, &format!(">=0.0.{} <2.0.0", p * 2));
            left.alias = Alias::parse("Left").unwrap();
            let mut right = dep(65, &format!(">=0.0.{} <2.0.0", p * 2 + 1));
            right.alias = Alias::parse("Right").unwrap();
            candidate(p, 1, vec![left, right])
        })
        .collect();
    candidates.push(candidate(65, 3, vec![]));
    let r = request((1..=64).map(|p| dep(p, "1.0.0")).collect(), candidates);
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Conflict);
    assert_eq!(error.origin_count, 128);
    assert_eq!(error.origins.len(), MAX_ORIGINS);
}

#[test]
fn previous_digest_and_conflicting_state_records_are_integrity_failures() {
    let mut r = request(vec![dep(1, "1.0.0")], vec![candidate(1, 1, vec![])]);
    let mut old = candidate(1, 1, vec![]).release;
    old.content_digest = digest(999);
    r.previous = Some(vec![PreviousSelection {
        release: old,
        dependencies: vec![],
    }]);
    r.selection = Selection::Retain;
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
    r.previous = None;
    r.selection = Selection::Fresh;
    let mut contradictory = candidate(1, 1, vec![]);
    contradictory.state = CandidateState::Blocked;
    r.sources[0].packages[0].candidates.push(contradictory);
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
}

#[test]
fn local_dependencies_require_package_identity_and_contradictory_manifests_fail() {
    let mut r = request(
        vec![Dependency {
            alias: alias(1),
            target: DependencyTarget::Local { node: 1 },
            origin: None,
        }],
        vec![],
    );
    r.local_snapshots.push(LocalSnapshot {
        node: 1,
        input_digest: digest(33),
        manifest: manifest(),
    });
    assert_eq!(failure(&r).kind, FailureKind::InvalidInput);
    let mut r = request(vec![dep(1, "1.0.0")], vec![candidate(1, 1, vec![])]);
    let mut contradictory = candidate(1, 1, vec![]);
    contradictory.manifest.modules.push("Other".into());
    r.sources[0].packages[0].candidates.push(contradictory);
    assert_eq!(failure(&r).kind, FailureKind::Integrity);

    let mut r = request(
        vec![],
        vec![candidate(1, 1, vec![]), candidate(2, 1, vec![])],
    );
    r.sources[0].packages[1].names.push(name(1));
    assert_eq!(failure(&r).kind, FailureKind::Integrity);
}

#[test]
fn state_exclusions_retain_highest_matching_release_and_safe_reason() {
    for state in [
        CandidateState::Blocked,
        CandidateState::Yanked,
        CandidateState::Withheld,
    ] {
        let mut r = request(
            vec![dep(1, ">=1.0.0 <3.0.0")],
            vec![candidate(1, 1, vec![]), candidate(1, 2, vec![])],
        );
        r.sources[0].packages[0].candidates[1].state = state.clone();
        r.sources[0].packages[0].candidates[1].state_reason =
            Some("Release two unavailable".into());
        // An excluded newer candidate never prevents an admissible older choice.
        assert_eq!(selected(&r), vec![(package(1), version(1))]);
        r.sources[0].packages[0].candidates[0].state = state.clone();
        r.sources[0].packages[0].candidates[0].state_reason =
            Some("Release one unavailable".into());
        let error = failure(&r);
        assert_eq!(error.kind, FailureKind::Conflict);
        assert_eq!(error.package, Some(package(1)));
        assert_eq!(
            error.release.as_ref().map(|release| &release.version),
            Some(&version(2))
        );
        assert_eq!(error.candidate_state, Some(state));
        assert_eq!(
            error.safe_reason.as_deref(),
            Some("Release two unavailable")
        );
        assert_eq!(error.origins.len(), 1);
        assert_eq!(error.origin_count, 1);
        r.sources[0].packages[0].candidates.reverse();
        assert_eq!(failure(&r).release, error.release);
    }
}
#[test]
fn cycle_paths_retain_original_local_and_published_dependency_locations() {
    let mut store = rava_source::SourceStore::default();
    let snapshot = store
        .add(
            "graph/rava.toml",
            b"Root First Second",
            rava_source::SourceLimit { max_bytes: 1024 },
        )
        .unwrap();
    let origin = |start, end| {
        SourceOrigin::new((*snapshot).clone(), snapshot.span(start..end).unwrap()).unwrap()
    };
    let mut first = dep(2, "1.0.0");
    first.origin = Some(origin(5, 10));
    let mut second = dep(1, "1.0.0");
    second.origin = Some(origin(11, 17));
    let r = request(
        vec![dep(1, "1.0.0")],
        vec![candidate(1, 1, vec![first]), candidate(2, 1, vec![second])],
    );
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Cycle);
    assert_eq!(error.package, Some(package(1)));
    assert_eq!(
        error.path,
        vec![
            NodeId::Published(package(1)),
            NodeId::Published(package(2)),
            NodeId::Published(package(1))
        ]
    );
    assert_eq!(error.origin_count, 2);
    assert_eq!(
        error
            .source_origins
            .iter()
            .map(|o| o.snapshot().slice(o.span()).unwrap())
            .collect::<Vec<_>>(),
        ["First", "Second"]
    );
    let mut r = request(vec![], vec![]);
    r.local_snapshots[0].manifest.dependencies = vec![Dependency {
        alias: alias(1),
        target: DependencyTarget::Local { node: 1 },
        origin: Some(origin(0, 4)),
    }];
    r.local_snapshots.push(LocalSnapshot {
        node: 1,
        input_digest: digest(99),
        manifest: ManifestProjection {
            name: Some(name(1)),
            version: Some(version(1)),
            dependencies: vec![Dependency {
                alias: alias(2),
                target: DependencyTarget::Local { node: 0 },
                origin: Some(origin(5, 10)),
            }],
            ..manifest()
        },
    });
    let error = failure(&r);
    assert_eq!(error.kind, FailureKind::Cycle);
    assert_eq!(error.node, Some(NodeId::Local(0)));
    assert_eq!(
        error.path,
        vec![NodeId::Local(0), NodeId::Local(1), NodeId::Local(0)]
    );
    assert_eq!(error.origin_count, 2);
    assert_eq!(error.source_origins[0].span(), snapshot.span(0..4).unwrap());
    assert_eq!(
        error.source_origins[1].span(),
        snapshot.span(5..10).unwrap()
    );
}
#[test]
fn depth_witness_retains_original_edges_at_evidence_boundary() {
    let count = MAX_DEPTH;
    let source = "x".repeat(count);
    let mut store = rava_source::SourceStore::default();
    let snapshot = store
        .add(
            "depth/rava.toml",
            source.as_bytes(),
            rava_source::SourceLimit { max_bytes: 1024 },
        )
        .unwrap();
    let dependency = |package, position| {
        let mut value = dep(package, "1.0.0");
        value.origin = Some(
            SourceOrigin::new(
                (*snapshot).clone(),
                snapshot.span(position..position + 1).unwrap(),
            )
            .unwrap(),
        );
        value
    };
    let candidates = (1..=count)
        .map(|i| {
            candidate(
                i,
                1,
                if i == count {
                    vec![]
                } else {
                    vec![dependency(i + 1, i)]
                },
            )
        })
        .collect();
    let error = failure(&request(vec![dependency(1, 0)], candidates));
    assert_eq!(error.kind, FailureKind::Limit);
    assert_eq!(error.budget.unwrap().name, "package dependency depth");
    assert_eq!(error.path.len(), count + 1);
    assert_eq!(error.source_origins.len(), MAX_ORIGINS);
    assert_eq!(error.origin_count, count);
    assert_eq!(error.source_origins[0].span(), snapshot.span(0..1).unwrap());
    assert_eq!(
        error.source_origins[count - 1].span(),
        snapshot.span(count - 1..count).unwrap()
    );
}
