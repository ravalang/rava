use super::*;
use crate::configured_fixture as fixture;
use fixture::{APP, Fixture};

fn selected(fixture: &Fixture, row: Option<&str>) -> ToolingWorkspace {
    let mut workspace = ToolingWorkspace::with_standard_context(fixture.standard.clone());
    workspace
        .configure_projects(
            std::slice::from_ref(&fixture.root),
            Some(&fixture.selection),
            row,
        )
        .unwrap();
    workspace.open(&fixture.uri("app.rava"), 1, APP).unwrap();
    workspace
}
#[track_caller]
fn analyze(workspace: &mut ToolingWorkspace, fixture: &Fixture) -> Arc<Analysis> {
    let caller = std::panic::Location::caller();
    let result = workspace
        .analyze(&fixture.uri("app.rava"))
        .unwrap_or_else(|error| panic!("configured fixture analysis at {caller}: {error:?}"));
    assert!(result.successful, "{:?}", result.diagnostics);
    result
}

#[test]
fn locked_named_configuration_and_current_application_versions_keep_exact_cache_identity() {
    let fixture = Fixture::new(false);
    fixture.named_rows();
    let digest = fixture.lock(Some("compact"));
    let mut workspace = selected(&fixture, Some("compact"));
    let first = analyze(&mut workspace, &fixture);
    assert_eq!(first.configuration, digest);
    assert_eq!(first.input_state(), "locked");
    assert!(Arc::ptr_eq(&first, &analyze(&mut workspace, &fixture)));
    let uri = fixture.uri("app.rava");
    let original = workspace.documents()[&uri].source.clone();
    let text = "domain App\r\n# é🌱\r\ndef main() ret Int =\r\n  return 43\r\n";
    workspace.change(&uri, 2, text).unwrap();
    let current = workspace.documents()[&uri].source.clone();
    let second = analyze(&mut workspace, &fixture);
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(second.configuration, digest);
    assert_eq!(second.input_state(), "local-preview");
    assert_eq!(second.sources[&uri].text(), text);
    assert_eq!(second.sources[&uri].file(), original.file());
    assert_eq!(second.sources[&uri].revision(), current.revision());
    assert_eq!(first.sources[&uri].text(), APP);
    let export = second.metadata().unwrap();
    assert!(
        export
            .sources
            .sources()
            .any(|source| source.snapshot.file() == current.file()
                && source.snapshot.revision() == current.revision())
    );
    let before = workspace.cache_statistics().checks;
    assert!(Arc::ptr_eq(&second, &analyze(&mut workspace, &fixture)));
    assert_eq!(workspace.cache_statistics().checks, before);
}

#[test]
fn identical_settings_refresh_atomically_and_old_workspace_clones_retain_complete_owners() {
    let fixture = Fixture::new(false);
    fixture.lock(None);
    let mut workspace = selected(&fixture, None);
    let first = analyze(&mut workspace, &fixture);
    first.metadata().unwrap();
    let mut copied = workspace.refactoring_copy();
    let old = workspace.configured.as_ref().unwrap().clone();
    let before = workspace.scope_revision;
    let used_before = lock(workspace.configured_registry.as_ref().unwrap())
        .unwrap()
        .used();
    let uri = fixture.uri("app.rava");
    let revised = APP.replace("42", "43");
    fixture.put("app.rava", &revised);
    workspace.change(&uri, 2, &revised).unwrap();
    let current = workspace.documents()[&uri].source.clone();
    assert!(
        workspace
            .set_toolchain(Some(&fixture.selection), None)
            .is_err()
    );
    assert_eq!(workspace.scope_revision, before);
    assert!(Arc::ptr_eq(&old, workspace.configured.as_ref().unwrap()));
    assert!(Arc::ptr_eq(&current, &workspace.documents()[&uri].source));
    assert_eq!(first.sources[&uri].text(), APP);
    fixture.lock(None);
    workspace
        .set_toolchain(Some(&fixture.selection), None)
        .unwrap();
    assert_eq!(workspace.scope_revision, before + 1);
    let refreshed = workspace.configured.as_ref().unwrap().clone();
    assert!(!Arc::ptr_eq(&old, &refreshed));
    assert!(!Arc::ptr_eq(&old.session, &refreshed.session));
    assert!(Arc::ptr_eq(copied.configured.as_ref().unwrap(), &old));
    let second = analyze(&mut workspace, &fixture);
    assert_eq!(second.input_state(), "locked");
    assert_eq!(second.sources[&uri].text(), revised);
    assert!(!Arc::ptr_eq(&first, &second));
    assert!(
        lock(workspace.configured_registry.as_ref().unwrap())
            .unwrap()
            .used()
            > used_before
    );
    // The clone retains its original host and Package. Its Application overlay
    // is still admitted against that exact old inventory after a saved update.
    let copied_analysis = analyze(&mut copied, &fixture);
    assert_eq!(copied_analysis.sources[&uri].text(), APP);
    assert_eq!(copied_analysis.input_state(), "locked");
    let registry = workspace.configured_registry.as_ref().unwrap().clone();
    let held = lock(&registry).unwrap().used();
    drop((copied, copied_analysis, first, old));
    assert!(lock(&registry).unwrap().used() < held);
}

#[test]
fn malformed_rows_host_refresh_and_project_additions_preserve_published_authority() {
    let fixture = Fixture::new(false);
    fixture.lock(None);
    let mut workspace = selected(&fixture, None);
    let first = analyze(&mut workspace, &fixture);
    let state = workspace.configured.as_ref().unwrap().clone();
    let scope = workspace.scope_revision;
    for (path, row) in [
        (Some(Path::new("relative.json")), None),
        (None, Some("compact")),
        (Some(fixture.selection.as_path()), Some("missing")),
    ] {
        assert!(workspace.set_toolchain(path, row).is_err());
        assert!(Arc::ptr_eq(&state, workspace.configured.as_ref().unwrap()));
        assert_eq!(workspace.scope_revision, scope);
    }
    assert!(Arc::ptr_eq(&first, &analyze(&mut workspace, &fixture)));
    let other = fixture.root.join("unlocked");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(
        other.join("rava.toml"),
        format!("{}[modules]\nApp='app.rava'\n", fixture::HEADER),
    )
    .unwrap();
    std::fs::write(other.join("app.rava"), APP).unwrap();
    assert!(
        workspace
            .set_project_roots(&[fixture.root.clone(), other])
            .is_err()
    );
    assert_eq!(
        workspace.selected_project_roots().collect::<Vec<_>>(),
        [&fixture.root]
    );
    assert!(Arc::ptr_eq(&state, workspace.configured.as_ref().unwrap()));
    let selection = std::fs::read(&fixture.selection).unwrap();
    std::fs::write(&fixture.selection, b"{}").unwrap();
    let error = workspace.analyze(&fixture.uri("app.rava")).unwrap_err();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_TOOLCHAIN")
    );
    assert!(
        workspace
            .set_toolchain(Some(&fixture.selection), None)
            .is_err()
    );
    assert!(Arc::ptr_eq(&state, workspace.configured.as_ref().unwrap()));
    std::fs::write(&fixture.selection, selection).unwrap();
    workspace
        .set_toolchain(Some(&fixture.selection), None)
        .unwrap();
    analyze(&mut workspace, &fixture);
}

#[test]
fn manifest_dependency_and_standard_edits_require_refresh_with_safe_local_syntax() {
    let fixture = Fixture::new(true);
    fixture.dependency();
    fixture.lock(None);
    let mut workspace = selected(&fixture, None);
    let first = analyze(&mut workspace, &fixture);
    let state = workspace.configured.as_ref().unwrap().clone();
    let app_uri = fixture.uri("app.rava");
    workspace
        .change(
            &app_uri,
            2,
            "domain App\ndef main() ret Int =\n  return (\n",
        )
        .unwrap();
    for name in ["rava.toml", "child/library.rava"] {
        let uri = fixture.uri(name);
        let saved = std::fs::read_to_string(fixture.root.join(name)).unwrap();
        workspace
            .open(&uri, 1, &format!("{saved}\n# changed overlay\n"))
            .unwrap();
        let error = workspace.analyze(&app_uri).unwrap_err();
        assert!(
            error
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_WORKSPACE"),
            "{:?}",
            error.diagnostics
        );
        let local = workspace.documents()[&app_uri].source.clone();
        assert!(
            error
                .sources
                .iter()
                .any(|source| Arc::ptr_eq(source, &local))
        );
        assert!(error.diagnostics.iter().any(|diagnostic| {
            diagnostic
                .labels
                .iter()
                .any(|label| local.slice(label.span).is_ok())
        }));
        assert!(Arc::ptr_eq(&state, workspace.configured.as_ref().unwrap()));
        workspace.close(&uri).unwrap();
    }
    let standard = first
        .sources
        .iter()
        .find(|(_, source)| {
            source
                .name()
                .starts_with(fixture.root.join("standard").to_str().unwrap())
        })
        .unwrap();
    let saved = standard.1.text().to_owned();
    std::fs::write(
        standard.1.name(),
        format!("{saved}\n# changed saved Standard\n"),
    )
    .unwrap();
    let error = workspace.analyze(&app_uri).unwrap_err();
    assert!(!error.diagnostics.is_empty());
    assert!(Arc::ptr_eq(&state, workspace.configured.as_ref().unwrap()));
    assert!(
        error
            .sources
            .iter()
            .any(|source| source.file() == workspace.documents()[&app_uri].source.file())
    );
    std::fs::write(standard.1.name(), saved).unwrap();
    workspace.change(&app_uri, 3, APP).unwrap();
    workspace
        .set_toolchain(Some(&fixture.selection), None)
        .unwrap();
    analyze(&mut workspace, &fixture);
}

#[test]
fn registry_receipt_counts_unique_owners_and_lazy_results_once() {
    let fixture = Fixture::new(false);
    fixture.lock(None);
    let mut workspace = selected(&fixture, None);
    let analysis = analyze(&mut workspace, &fixture);
    analysis.metadata().unwrap();
    let shared = workspace.configured_registry.as_ref().unwrap();
    let mut registry = lock(shared).unwrap();
    let measured = registry.used();
    let states: usize = registry
        .states
        .iter()
        .filter_map(|entry| entry.value.upgrade())
        .map(|state| {
            let row = state.row.as_ref().map_or(0, String::capacity);
            size_of::<Configured>()
                + 2 * size_of::<usize>()
                + state.path.capacity()
                + row
                + state.baselines.capacity() * size_of::<Baseline>()
                + state
                    .baselines
                    .iter()
                    .map(|baseline| baseline.manifest.capacity())
                    .sum::<usize>()
        })
        .sum();
    let sessions: usize = registry
        .sessions
        .iter()
        .filter_map(|entry| entry.value.upgrade())
        .map(|session| session.metadata_bytes() + 2 * size_of::<usize>())
        .sum();
    let packages: usize = registry
        .packages
        .iter()
        .filter_map(|entry| entry.value.upgrade())
        .map(|package| package.metadata_bytes() + size_of::<Package>() + 2 * size_of::<usize>())
        .sum();
    let analyses: usize = registry
        .analyses
        .iter()
        .filter_map(Weak::upgrade)
        .map(|analysis| {
            analysis.ownership_bytes
                - analysis.configured_external
                - analysis.package().unwrap().metadata_bytes()
                + analysis.checked_metadata_bytes.get().copied().unwrap()
                + analysis.export_metadata_bytes.get().copied().unwrap()
        })
        .sum();
    let expected = size_of::<Mutex<Registry>>()
        + 2 * size_of::<usize>()
        + registry.states.capacity() * size_of::<Owner<Configured>>()
        + registry.sessions.capacity() * size_of::<Owner<HostSession>>()
        + registry.packages.capacity() * size_of::<Owner<Package>>()
        + registry.analyses.capacity() * size_of::<Weak<Analysis>>()
        + states
        + sessions
        + packages
        + analyses;
    assert_eq!(measured, expected);
    let state = workspace.configured.as_ref().unwrap();
    registry.state(state, 0).unwrap();
    registry.session(&state.session, 0).unwrap();
    registry.package(&state.baselines[0].package, 0).unwrap();
    registry.analysis(&analysis).unwrap();
    assert_eq!(registry.used(), measured);
}

#[test]
fn owner_vector_growth_admits_the_complete_old_new_overlap_and_refuses_before_membership() {
    let old = Arc::new("retained original owner".to_owned());
    let next = Arc::new("staged replacement owner".to_owned());
    let bytes = size_of::<String>() + next.capacity() + 2 * size_of::<usize>();
    let mut owners = Vec::with_capacity(1);
    owners.push(Owner {
        value: Arc::downgrade(&old),
        bytes: size_of::<String>() + old.capacity() + 2 * size_of::<usize>(),
    });
    // One complete old backing and one additional row coexist while reserve
    // stages the next backing. This independently sets the 32 MiB boundary.
    let used = 1024;
    let overlap = owners.capacity() * size_of::<Owner<String>>() + size_of::<Owner<String>>();
    let extra = MAX_BYTES - used - bytes - overlap;
    let pointer = owners.as_ptr();
    assert!(retain_owner(&mut owners, &next, bytes, used, extra + 1).is_err());
    assert_eq!(owners.len(), 1);
    assert_eq!(owners.as_ptr(), pointer);
    assert_eq!(owners[0].value.as_ptr(), Arc::as_ptr(&old));
    retain_owner(&mut owners, &next, bytes, used, extra).unwrap();
    assert_eq!(owners.len(), 2);
    assert_eq!(owners[0].value.as_ptr(), Arc::as_ptr(&old));
    assert_eq!(owners[1].value.as_ptr(), Arc::as_ptr(&next));
}

#[test]
fn repeated_edits_with_a_small_cache_release_internal_owners_and_retain_external_analyses() {
    for (standard, cached) in [(false, 1), (true, 32)] {
        let fixture = Fixture::new(standard);
        fixture.lock(None);
        let mut workspace = selected(&fixture, None);
        if cached == 1 {
            workspace.cache = crate::cache::ToolingCache::with_limits(4, 1).unwrap();
        }
        let first = analyze(&mut workspace, &fixture);
        first.metadata().unwrap_or_else(|error| panic!("configured initial metadata: Standard={standard}, cached={cached}, registry={}, error={error:?}", lock(workspace.configured_registry.as_ref().unwrap()).unwrap().used()));
        let first_revision = first.sources[&fixture.uri("app.rava")].revision();
        let first_canonical = first.metadata().unwrap().canonical_bytes().to_vec();
        let registry = workspace.configured_registry.as_ref().unwrap().clone();
        let start = lock(&registry).unwrap().used();
        let uri = fixture.uri("app.rava");
        let mut peak = start;
        for version in 2..=35 {
            workspace
                .change(&uri, version, &APP.replace("42", &version.to_string()))
                .unwrap();
            let analysis = match workspace.analyze(&uri) {
                Ok(analysis) => {
                    assert!(analysis.successful, "{:?}", analysis.diagnostics);
                    analysis
                }
                Err(error) => panic!(
                    "configured edits: Standard={standard}, cached={cached}, version={version}, initial={start}, peak={peak}, live={}, error={error:?}",
                    lock(&registry).unwrap().used()
                ),
            };
            assert_eq!(
                analysis.sources[&uri].revision(),
                workspace.documents()[&uri].source.revision()
            );
            let before_checks = workspace.cache_statistics().checks;
            assert!(Arc::ptr_eq(&analysis, &analyze(&mut workspace, &fixture)));
            assert_eq!(workspace.cache_statistics().checks, before_checks);
            if version % 7 == 0 {
                let mut live = lock(&registry).unwrap();
                let used = live.used();
                let packages = live
                    .packages
                    .iter()
                    .filter_map(|entry| entry.value.upgrade())
                    .map(|package| package.metadata_bytes())
                    .collect::<Vec<_>>();
                let analyses = live
                    .analyses
                    .iter()
                    .filter_map(Weak::upgrade)
                    .map(|entry| {
                        (
                            entry.ownership_bytes,
                            entry.configured_external,
                            entry.package().map(Package::metadata_bytes),
                            entry.checked_metadata_bytes.get().copied(),
                            entry.export_metadata_bytes.get().copied(),
                        )
                    })
                    .collect::<Vec<_>>();
                drop(live);
                println!(
                    "configured metadata phase: Standard={standard}, cached={cached}, version={version}, registry={used}, packages={packages:?}, analyses={analyses:?}"
                );
                analysis.metadata().unwrap_or_else(|error| panic!("configured metadata refusal: Standard={standard}, cached={cached}, version={version}, registry={used}, error={error:?}"));
            }
            let mut live = lock(&registry).unwrap();
            peak = peak.max(live.used());
            assert!(live.analyses.len() <= cached + 1);
            assert!(live.packages.len() <= cached + 2);
        }
        let held = lock(&registry).unwrap().used();
        assert_eq!(first.sources[&uri].text(), APP);
        assert_eq!(first.sources[&uri].revision(), first_revision);
        assert_eq!(first.metadata().unwrap().canonical_bytes(), first_canonical);
        assert!(peak < MAX_BYTES);
        drop(first);
        assert!(lock(&registry).unwrap().used() < held);
        assert!(workspace.cache_statistics().analysis_evictions >= (35 - cached) as u64);
        println!(
            "configured editor receipts: Standard={standard}, cached={cached}, initial={start}, peak={peak}, held={held}"
        );
    }
}

#[test]
fn superseded_configured_cache_releases_only_same_project_versions_after_fact_reuse() {
    let fixture = Fixture::new(false);
    fixture.dependency();
    fixture.lock(None);
    let other = Fixture::new(false);
    fixture
        .session()
        .update_lock(&other.manifest(), None, &other.standard, false, 0)
        .unwrap();
    let mut workspace = ToolingWorkspace::with_standard_context(fixture.standard.clone());
    workspace
        .configure_projects(
            &[fixture.root.clone(), other.root.clone()],
            Some(&fixture.selection),
            None,
        )
        .unwrap();
    workspace.open(&fixture.uri("app.rava"), 1, APP).unwrap();
    workspace.open(&other.uri("app.rava"), 1, APP).unwrap();
    let first = analyze(&mut workspace, &fixture);
    let other_analysis = analyze(&mut workspace, &other);
    let other_key = workspace
        .analysis_key(
            &other_analysis,
            other_analysis.package().unwrap().manifest_source.name(),
            &other.uri("app.rava"),
        )
        .unwrap();
    let child_uri = fixture.uri("child/library.rava");
    let child_fact = first
        .facts
        .iter()
        .find(|fact| fact.location.uri == child_uri)
        .expect("genuine unchanged child fact")
        .clone();
    let old = Arc::downgrade(&first);
    let reused_before = workspace.cache_statistics().reused_facts;
    let uri = fixture.uri("app.rava");
    workspace.change(&uri, 2, &APP.replace("42", "43")).unwrap();
    let current = analyze(&mut workspace, &fixture);
    assert_eq!(workspace.cache_statistics().analyses, 2);
    assert_eq!(workspace.cache_statistics().analysis_evictions, 1);
    assert!(workspace.cache_statistics().reused_facts > reused_before);
    assert!(
        current
            .facts
            .iter()
            .any(|fact| Arc::ptr_eq(fact, &child_fact))
    );
    assert!(Arc::ptr_eq(
        &other_analysis,
        &workspace.cache.analysis(&other_key).unwrap()
    ));
    assert!(Arc::ptr_eq(&current, &analyze(&mut workspace, &fixture)));
    let registry = workspace.configured_registry.as_ref().unwrap().clone();
    let retained = lock(&registry).unwrap().used();
    assert_eq!(first.sources[&uri].text(), APP);
    assert_eq!(current.sources[&uri].text(), APP.replace("42", "43"));
    drop(first);
    assert!(old.upgrade().is_none());
    assert!(lock(&registry).unwrap().used() < retained);
}

#[test]
fn physical_alias_cannot_silently_omit_an_application_overlay_or_manifest_change() {
    let fixture = Fixture::new(false);
    fixture.lock(None);
    let mut workspace = selected(&fixture, None);
    let old = workspace.configured.as_ref().unwrap().clone();
    let baseline = old.baselines[0].package.clone();
    let first = analyze(&mut workspace, &fixture);
    let alias = fixture.root.join("alias");
    std::os::unix::fs::symlink(&fixture.root, &alias).unwrap();
    for name in ["app.rava", "rava.toml"] {
        let uri = uri_from_path(&alias.join(name)).unwrap();
        let saved = std::fs::read_to_string(fixture.root.join(name)).unwrap();
        workspace
            .open(&uri, 1, &format!("{saved}\n# changed alias\n"))
            .unwrap();
        let caller = workspace.documents()[&uri].source.clone();
        let error = workspace.analyze(&fixture.uri("app.rava")).unwrap_err();
        let refusal = error
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "E_WORKSPACE")
            .unwrap();
        assert!(
            refusal
                .labels
                .iter()
                .any(|label| label.primary && caller.slice(label.span).is_ok())
        );
        assert!(refusal.labels.iter().any(|label| !label.primary
            && error.sources.iter().any(|source| source.name()
                == fixture.root.join(name).to_str().unwrap()
                && source.slice(label.span).is_ok())));
        assert!(Arc::ptr_eq(&old, workspace.configured.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&baseline, &old.baselines[0].package));
        assert_eq!(first.input_state(), "locked");
        workspace.close(&uri).unwrap();
    }
    assert!(Arc::ptr_eq(&first, &analyze(&mut workspace, &fixture)));
}

#[test]
fn invalid_configured_settings_preserve_documents_roots_and_original_revision_identity() {
    let mut workspace = ToolingWorkspace::default();
    let uri = uri_from_path(Path::new("/tmp/rava-current-preview.rava")).unwrap();
    workspace
        .open(&uri, 1, "def main() ret Int =\n  return 42\n")
        .unwrap();
    let original = workspace.documents()[&uri].source.clone();
    assert!(
        workspace
            .set_toolchain(Some(Path::new("relative.json")), None)
            .is_err()
    );
    assert!(workspace.set_toolchain(None, Some("standard")).is_err());
    assert!(workspace.toolchain_selection().is_none());
    assert!(workspace.selected_project_roots().next().is_none());
    assert!(Arc::ptr_eq(&original, &workspace.documents()[&uri].source));
    workspace
        .change(&uri, 2, "def main() ret Int =\n  return 43\n")
        .unwrap();
    let revised = &workspace.documents()[&uri].source;
    assert_eq!(revised.file(), original.file());
    assert_eq!(
        revised.revision().number(),
        original.revision().number() + 1
    );
    assert_eq!(original.text(), "def main() ret Int =\n  return 42\n");
}

#[test]
fn equal_dependency_copies_keep_original_uris_and_application_only_edits_after_refresh() {
    use crate::refactoring;

    fn position(text: &str, needle: &str) -> Position {
        let prefix = &text[..text.find(needle).unwrap()];
        Position {
            line: prefix.bytes().filter(|byte| *byte == b'\n').count(),
            character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
        }
    }
    fn readonly(error: WorkspaceError) {
        assert!(
            error.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "E_WORKSPACE"
                    && diagnostic
                        .notes
                        .iter()
                        .any(|note| note.contains("read-only"))
            }),
            "{:?}",
            error.diagnostics
        );
    }
    fn apply(workspace: &mut ToolingWorkspace, uri: &str, edits: &serde_json::Value) -> String {
        let source = workspace.source(uri).unwrap();
        let mut text = source.text().to_owned();
        for edit in edits.as_array().unwrap().iter().rev() {
            let start = byte_offset(
                &source,
                Position::from_json(&edit["range"]["start"]).unwrap(),
            )
            .unwrap();
            let end =
                byte_offset(&source, Position::from_json(&edit["range"]["end"]).unwrap()).unwrap();
            text.replace_range(start..end, edit["newText"].as_str().unwrap());
        }
        workspace
            .change(uri, workspace.documents()[uri].version + 1, &text)
            .unwrap();
        text
    }

    let library = "# café 🌱\r\ndomain Library\r\npublic def answer() ret Int =\r\n  return 7\r\n";
    let app = "domain App\nimport Left.Library as L\nimport Right.Library as R\ndef main() ret Int =\n  let total be call L.answer() plus call R.answer()\n  return  total\n";
    for changed_name in ["left/library.rava", "right/library.rava"] {
        let fixture = Fixture::new(false);
        for directory in ["left", "right"] {
            std::fs::create_dir(fixture.root.join(directory)).unwrap();
            fixture.put(
                &format!("{directory}/rava.toml"),
                &format!("{}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n", fixture::HEADER),
            );
            fixture.put(&format!("{directory}/library.rava"), library);
        }
        fixture.put(
            "rava.toml",
            &format!("{}[modules]\nApp='app.rava'\n[dependencies.Left]\npath='left/rava.toml'\n[dependencies.Right]\npath='right/rava.toml'\n", fixture::HEADER),
        );
        fixture.put("app.rava", app);
        fixture.lock(None);
        let saved = [
            "rava.toml",
            "rava.lock",
            "left/rava.toml",
            "left/library.rava",
            "right/rava.toml",
            "right/library.rava",
        ]
        .map(|name| (name, std::fs::read(fixture.root.join(name)).unwrap()));
        let app_uri = fixture.uri("app.rava");
        let copies = [
            fixture.uri("left/library.rava"),
            fixture.uri("right/library.rava"),
        ];
        let mut workspace = selected(&fixture, None);
        workspace.change(&app_uri, 2, app).unwrap();
        for uri in &copies {
            workspace.open(uri, 1, library).unwrap();
        }
        let first = analyze(&mut workspace, &fixture);
        assert_ne!(copies[0], copies[1]);
        assert_ne!(
            first.sources[&copies[0]].file(),
            first.sources[&copies[1]].file()
        );
        let owner = first.source_owner(&copies[0]).unwrap().clone();
        assert_eq!(first.source_owner(&copies[1]), Some(&owner));
        assert_eq!(first.source_role(&app_uri), Some(SourceRole::Application));
        assert_eq!(first.package().unwrap().modules.len(), 2);
        for uri in &copies {
            assert_eq!(first.sources[uri].text().as_bytes(), library.as_bytes());
            assert_eq!(first.source_role(uri), Some(SourceRole::LocalDependency));
            readonly(workspace.format(uri).unwrap_err());
            readonly(
                refactoring::prepare_rename(&workspace, &first, uri, position(library, "answer()"))
                    .unwrap_err(),
            );
            readonly(
                refactoring::rename(
                    &mut workspace,
                    &first,
                    uri,
                    position(library, "answer()"),
                    "result",
                )
                .unwrap_err(),
            );
        }
        let references =
            refactoring::references(&first, &app_uri, position(app, "answer() plus"), true)
                .unwrap();
        for uri in &copies {
            assert!(
                references
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|at| at["uri"] == uri.as_str())
            );
        }
        for (needle, uri) in ["answer() plus", "answer()\n"].into_iter().zip(&copies) {
            let definition = first.definition(&app_uri, position(app, needle));
            assert_eq!(definition["uri"], uri.as_str());
            assert_eq!(definition["range"]["start"]["line"], 2);
            assert_eq!(definition["range"]["start"]["character"], 11);
            readonly(
                refactoring::prepare_rename(&workspace, &first, &app_uri, position(app, needle))
                    .unwrap_err(),
            );
            readonly(
                refactoring::rename(
                    &mut workspace,
                    &first,
                    &app_uri,
                    position(app, needle),
                    "result",
                )
                .unwrap_err(),
            );
        }

        let formatting = workspace.format(&app_uri).unwrap();
        assert_eq!(formatting.as_array().unwrap().len(), 1);
        let formatted = apply(&mut workspace, &app_uri, &formatting);
        assert_eq!(formatted, app.replace("return  total", "return total"));
        let current = analyze(&mut workspace, &fixture);
        let rename = refactoring::rename(
            &mut workspace,
            &current,
            &app_uri,
            position(&formatted, "total be"),
            "sum",
        )
        .unwrap();
        let documents = rename["documentChanges"].as_array().unwrap();
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0]["textDocument"]["uri"], app_uri);
        assert_eq!(
            documents[0]["textDocument"]["version"],
            workspace.documents()[&app_uri].version
        );
        assert_eq!(documents[0]["edits"].as_array().unwrap().len(), 2);
        let renamed = apply(&mut workspace, &app_uri, &documents[0]["edits"]);
        assert_eq!(renamed, formatted.replace("total", "sum"));
        assert_eq!(
            std::fs::read(fixture.root.join("app.rava")).unwrap(),
            app.as_bytes()
        );
        assert_eq!(first.sources[&app_uri].text(), app);
        analyze(&mut workspace, &fixture);
        // Apply the editor's accepted edits to its one owned Application file.
        fixture.put("app.rava", &renamed);
        assert_eq!(
            std::fs::read(fixture.root.join("app.rava")).unwrap(),
            renamed.as_bytes()
        );
        for (name, bytes) in &saved {
            assert_eq!(
                std::fs::read(fixture.root.join(name)).unwrap(),
                *bytes,
                "{name}"
            );
        }

        fixture.lock(None);
        workspace
            .set_toolchain(Some(&fixture.selection), None)
            .unwrap();
        for uri in &copies {
            workspace.close(uri).unwrap();
        }
        let locked = analyze(&mut workspace, &fixture);
        assert_eq!(locked.input_state(), "locked");
        assert_eq!(locked.source_owner(&copies[0]), Some(&owner));
        assert_eq!(locked.source_owner(&copies[1]), Some(&owner));
        let state = workspace.configured.as_ref().unwrap().clone();
        let checks = workspace.cache_statistics().checks;
        let changed_uri = fixture.uri(changed_name);
        let sibling_uri = copies.iter().find(|uri| **uri != changed_uri).unwrap();
        let changed = library.replace("return 7", "return 8");
        fixture.put(changed_name, &changed);
        let refusal = workspace.analyze(&app_uri).unwrap_err();
        assert!(
            refusal.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "E_MANIFEST"
                    && diagnostic
                        .explanation
                        .as_ref()
                        .is_some_and(|explanation| explanation.reason == Reason::PackageInput)
            }),
            "{:?}",
            refusal.diagnostics
        );
        assert_eq!(workspace.cache_statistics().checks, checks);
        assert!(Arc::ptr_eq(&state, workspace.configured.as_ref().unwrap()));
        fixture.lock(None);
        workspace
            .set_toolchain(Some(&fixture.selection), None)
            .unwrap();
        let refreshed = analyze(&mut workspace, &fixture);
        assert!(!Arc::ptr_eq(&locked, &refreshed));
        assert_eq!(refreshed.input_state(), "locked");
        assert_ne!(refreshed.source_owner(&changed_uri), Some(&owner));
        assert_eq!(refreshed.source_owner(sibling_uri), Some(&owner));
        assert_eq!(refreshed.package().unwrap().modules.len(), 3);
        assert_ne!(
            refreshed.source_hashes[&changed_uri],
            locked.source_hashes[&changed_uri]
        );
        assert_eq!(
            refreshed.source_hashes[sibling_uri],
            locked.source_hashes[sibling_uri]
        );
        assert_ne!(
            (
                refreshed.sources[&changed_uri].file(),
                refreshed.sources[&changed_uri].revision()
            ),
            (
                locked.sources[&changed_uri].file(),
                locked.sources[&changed_uri].revision()
            )
        );
        assert_eq!(refreshed.sources[&changed_uri].text(), changed);
        assert_eq!(
            refreshed.sources[sibling_uri].text().as_bytes(),
            library.as_bytes()
        );
        assert_eq!(
            std::fs::read(path_from_uri(sibling_uri).unwrap()).unwrap(),
            library.as_bytes()
        );
        assert_eq!(refreshed.sources[&app_uri].text(), renamed);
        for uri in &copies {
            assert_eq!(first.sources[uri].text().as_bytes(), library.as_bytes());
            assert_eq!(locked.sources[uri].text().as_bytes(), library.as_bytes());
        }
    }
}
