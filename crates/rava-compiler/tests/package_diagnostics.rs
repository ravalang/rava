use rava_compiler::package::{Package, manifest::Manifest};
use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
const HEADER: &str = "# café 🌱\r\n[project]\r\nname='diagnostics'\r\nlanguage='0.0.1'\r\nunicode='16.0.0'\r\nmarkdown='commonmark-0.31.2-safe'\r\n[grants]\r\n";
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new(files: &[(&str, &str, &str)]) -> Self {
        let p = std::env::temp_dir().join(format!(
            "rava-diagnostic-package-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        let mut manifest = format!("{HEADER}[modules]\r\n");
        for (domain, path, source) in files {
            manifest.push_str(&format!("'{domain}'='{path}'\r\n"));
            fs::write(p.join(path), source).unwrap();
        }
        fs::write(p.join("rava.toml"), manifest).unwrap();
        Self(p)
    }
    fn load(&self) -> Package {
        Package::load(&self.0.join("rava.toml")).unwrap()
    }
    fn error(&self) -> (Diagnostic, Vec<Arc<SourceSnapshot>>) {
        let error = Package::load(&self.0.join("rava.toml")).unwrap_err();
        (error.diagnostics.into_iter().next().unwrap(), error.sources)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn reason(d: &Diagnostic, expected: Reason) {
    let e = d.explanation.as_ref().expect("structured evidence");
    assert_eq!(e.reason, expected, "{d:?}");
    assert_eq!(e.validate(), Ok(()), "{d:?}");
}
fn slice<'a>(sources: &'a [Arc<SourceSnapshot>], d: &Diagnostic, i: usize) -> &'a str {
    let span = d.labels[i].span;
    sources.iter().find_map(|s| s.slice(span).ok()).unwrap()
}
fn manifest_error(text: &str) -> (Arc<SourceSnapshot>, Diagnostic) {
    let s = SourceStore::default()
        .add("rava.toml", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let e = Manifest::parse(&s).unwrap_err();
    (s, e)
}

#[test]
fn malformed_manifest_disallowed_paths_and_non_file_locks_keep_their_causes() {
    let (s, d) = manifest_error("[project\n");
    reason(&d, Reason::ManifestSyntax);
    assert_eq!(d.labels[0].span.file(), s.file());
    let f = Fixture::new(&[("App", "app.rava", "domain App\n")]);
    let manifest = fs::read_to_string(f.0.join("rava.toml")).unwrap();
    fs::write(
        f.0.join("rava.toml"),
        manifest.replace("app.rava", "app.txt"),
    )
    .unwrap();
    let (d, _) = f.error();
    reason(&d, Reason::ModulePath);
    fs::write(f.0.join("rava.toml"), manifest).unwrap();
    let package = f.load();
    fs::create_dir(f.0.join("rava.lock")).unwrap();
    let d = package
        .check_lock(&serde_json::json!({}), true)
        .unwrap_err();
    reason(&d, Reason::LockFile);
}
#[test]
fn provider_contracts_keep_exact_manifest_locations_without_copying_sensitive_values() {
    let provider = "[grants.api]\nkind='provider'\noperations=['summarize']\nendpoints=['https://example.test']\ncredential_env='API_KEY'\nmaximum_bytes=1024\ntimeout_nanoseconds=1000\n[adapters.'summary.main']\nimplementation='openai-text'\nversion='1.0.0'\ngrant='api'\n[adapters.'summary.main'.config]\nmodel='test'\nlanguage='pt'\nmaximum_output_tokens=0\nsummary_policy='complete'\n";
    let (source, error) = manifest_error(&format!("{HEADER}{provider}"));
    reason(&error, Reason::ServiceConfigBounds);
    assert_eq!(source.slice(error.labels[0].span).unwrap(), "0");
    let provider = provider.replace(
        "maximum_output_tokens=0",
        "maximum_output_tokens=128\napi_key='private-fixture-secret'",
    );
    let (source, error) = manifest_error(&format!("{HEADER}{provider}"));
    reason(&error, Reason::ServiceConfigSecret);
    assert_eq!(
        source.slice(error.labels[0].span).unwrap(),
        "'private-fixture-secret'"
    );
    let sources = rava_diagnostics::Sources::new([source.as_ref()]);
    let shown = rava_diagnostics::human(&error, &sources, false);
    assert!(shown.contains("rava.toml · line"));
    assert!(!shown.contains("private-fixture-secret"));
    assert!(
        !rava_diagnostics::diagnostic_json(&sources, &error)
            .to_string()
            .contains("private-fixture-secret")
    );
    assert!(!rava_diagnostics::message(&error).contains("private-fixture-secret"));
}
#[test]
fn manifest_profile_unknown_key_and_array_entries_use_original_tokens() {
    let (s, e) = manifest_error(&HEADER.replace("unicode='16.0.0'", "unicode='15.0.0'"));
    reason(&e, Reason::ManifestValue);
    assert_eq!(s.slice(e.labels[0].span).unwrap(), "'15.0.0'");
    let text = HEADER.replace(
        "[grants]",
        "'mark-down'='commonmark-0.31.2-safe'\r\n[grants]",
    );
    let (s, e) = manifest_error(&text);
    reason(&e, Reason::ManifestUnknown);
    assert_eq!(s.slice(e.labels[0].span).unwrap(), "'mark-down'");
    let provider = "[grants.api]\nkind='provider'\noperations=['summarize text','summarize text']\nendpoints=['https://example.com']\ncredential_env='API_KEY'\nmaximum_bytes=1024\ntimeout_nanoseconds=1000\n";
    let (s, e) = manifest_error(&format!("{HEADER}{provider}"));
    reason(&e, Reason::ManifestValue);
    assert_eq!(s.slice(e.labels[0].span).unwrap(), "'summarize text'");
    assert_eq!(s.slice(e.labels[1].span).unwrap(), "'summarize text'");
    assert!(e.labels[0].span.range().start > e.labels[1].span.range().start);
    assert!(e.explanation.unwrap().facts.iter().any(|f|matches!(&f.value, FactValue::Selection { traversed, .. } if traversed == &["grants", "api", "operations", "1"])));
}
#[test]
fn missing_fields_types_and_adapter_references_have_distinct_reasons() {
    for (extra, expected) in [
        ("[grants.state]\nkind='state'\n", Reason::ManifestMissing),
        (
            "[grants.tasks]\nkind='task'\nmaximum_tasks='3'\n",
            Reason::ManifestValue,
        ),
        (
            "[adapters.service]\nimplementation='stub'\nversion='1.0'\ngrant='missing'\n",
            Reason::ManifestReference,
        ),
    ] {
        let (source, e) = manifest_error(&format!("{HEADER}{extra}"));
        reason(&e, expected);
        assert!(!source.slice(e.labels[0].span).unwrap().is_empty());
    }
    let (s, e) = manifest_error(&format!("{HEADER}[modules]\n'Wrong name'='source.rava'\n"));
    reason(&e, Reason::ManifestValue);
    assert_eq!(s.slice(e.labels[0].span).unwrap(), "'Wrong name'");
}
#[test]
fn module_domain_reports_both_header_and_mapping() {
    let f = Fixture::new(&[(
        "App",
        "app.rava",
        "domain Other\ndef main() ret Int =\n  return 42\n",
    )]);
    let (e, s) = f.error();
    reason(&e, Reason::ModuleDomain);
    assert_eq!(slice(&s, &e, 0), "Other");
    assert_eq!(slice(&s, &e, 1), "'app.rava'");
}
#[test]
fn module_path_failures_keep_the_mapping_and_collision_origin() {
    let f = Fixture::new(&[("App", "app.rava", "domain App\n")]);
    fs::remove_file(f.0.join("app.rava")).unwrap();
    let (e, s) = f.error();
    reason(&e, Reason::PackageIo);
    assert_eq!(slice(&s, &e, 0), "'app.rava'");
    let f = Fixture::new(&[
        ("APP", "first.rava", "domain APP\n"),
        ("App", "second.rava", "domain App\n"),
    ]);
    let (e, s) = f.error();
    reason(&e, Reason::ModuleCollision);
    assert_eq!(slice(&s, &e, 0), "'second.rava'");
    assert_eq!(slice(&s, &e, 1), "'first.rava'");
}
#[test]
fn import_aliases_and_unmapped_domains_mark_only_their_names() {
    let f = Fixture::new(&[
        ("Model", "model.rava", "domain Model\n"),
        (
            "App",
            "app.rava",
            "domain App\nimport Model as M\nimport Model as M\n",
        ),
    ]);
    let (e, s) = f.error();
    reason(&e, Reason::ImportAlias);
    assert_eq!(slice(&s, &e, 0), "M");
    assert_eq!(slice(&s, &e, 1), "M");
    fs::write(f.0.join("app.rava"), "domain App\nimport Missing as M\n").unwrap();
    let (e, s) = f.error();
    reason(&e, Reason::ImportMissing);
    assert_eq!(slice(&s, &e, 0), "Missing");
    assert!(e.explanation.unwrap().facts.iter().any(
        |f| matches!(&f.value, FactValue::Alternatives { names,.. } if names == &["App", "Model"])
    ));
}
#[test]
fn import_cycles_retain_the_complete_closed_chain() {
    let f = Fixture::new(&[
        ("A", "a.rava", "domain A\nimport B as B\n"),
        ("B", "b.rava", "domain B\nimport C as C\n"),
        ("C", "c.rava", "domain C\nimport A as A\n"),
    ]);
    let (e, s) = f.error();
    reason(&e, Reason::ImportCycle);
    assert_eq!(slice(&s, &e, 0), "A");
    assert_eq!(e.labels.len(), 3);
    assert!(e.explanation.unwrap().facts.iter().any(
        |f| matches!(&f.value, FactValue::Cycle { nodes, .. } if nodes == &["A", "B", "C", "A"])
    ));
}
#[test]
fn private_declaration_and_generic_alias_have_cross_source_origins() {
    let f = Fixture::new(&[
        (
            "Model",
            "model.rava",
            "domain Model\ndef hidden() ret Int =\n  return 1\n",
        ),
        (
            "App",
            "app.rava",
            "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.hidden()\n",
        ),
    ]);
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    let e = &errors[0];
    reason(e, Reason::PackagePrivate);
    assert_eq!(slice(&p.sources(), e, 0), "M.hidden");
    assert_eq!(slice(&p.sources(), e, 1), "hidden");
    fs::write(f.0.join("app.rava"), "domain App\nimport Model as M\ndef identity with any M(value of M) ret M =\n  return value\n").unwrap();
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    reason(&errors[0], Reason::ImportAlias);
    assert_eq!(errors[0].rule, Some("R017"));
    assert_eq!(errors[0].labels.len(), 2);
}
#[test]
fn unknown_package_entries_preserve_available_functions() {
    let f = Fixture::new(&[(
        "App",
        "app.rava",
        "domain App\ndef main() ret Int =\n  return 42\n",
    )]);
    let p = f.load();
    let errors = p.compile(Some("App.start")).unwrap_err();
    reason(&errors[0], Reason::PackageEntry);
    assert!(
        errors[0].labels.is_empty(),
        "The entry is a command-line choice, not a source token."
    );
    assert!(
        errors[0].explanation.as_ref().unwrap().facts.iter().any(
            |f| matches!(&f.value, FactValue::Alternatives {names,..} if names == &["App.main"])
        )
    );
}
#[test]
fn lock_lifecycle_retains_changed_module_and_preserves_conflicting_files() {
    let f = Fixture::new(&[(
        "App",
        "app.rava",
        "domain App\ndef main() ret Int =\n  return 42\n",
    )]);
    let p = f.load();
    let core = p.compile(None).unwrap();
    let data = p.lock_data(&core).unwrap();
    reason(&p.check_lock(&data, true).unwrap_err(), Reason::LockMissing);
    p.write_lock(&data).unwrap();
    p.check_lock(&data, true).unwrap();
    let previous = fs::read(f.0.join("rava.lock")).unwrap();
    fs::write(
        f.0.join("app.rava"),
        "domain App\ndef main() ret Int =\n  return 43\n",
    )
    .unwrap();
    let e = p.write_lock(&data).unwrap_err();
    reason(&e, Reason::LockConflict);
    assert!(
        e.labels.is_empty(),
        "A whole-file conflict has no known offending token."
    );
    assert!(e.notes.iter().any(|n| n.contains("app.rava")));
    assert!(e.explanation.unwrap().facts.iter().any(|f|matches!(&f.value, FactValue::Publication { published: false, stage, .. } if stage == "recheck package source")));
    assert_eq!(fs::read(f.0.join("rava.lock")).unwrap(), previous);
    assert!(!f.0.join(".rava.lock.pending").exists());
    let p = f.load();
    let data = p.lock_data(&p.compile(None).unwrap()).unwrap();
    let e = p.check_lock(&data, true).unwrap_err();
    reason(&e, Reason::LockStale);
    assert!(e.explanation.unwrap().facts.iter().any(|f|matches!(&f.value, FactValue::Alternatives {names,..} if names.iter().any(|n|n == "module App"))));
    fs::write(f.0.join(".rava.lock.pending"), "another update").unwrap();
    p.write_lock(&data).unwrap();
    let guard = fs::File::open(f.0.join(".rava.lock.guard")).unwrap();
    guard.try_lock().unwrap();
    reason(&p.write_lock(&data).unwrap_err(), Reason::LockConflict);
    assert_eq!(
        fs::read_to_string(f.0.join(".rava.lock.pending")).unwrap(),
        "another update"
    );
}
#[test]
fn malformed_and_oversized_locks_keep_format_and_measured_limits() {
    let f = Fixture::new(&[("App", "app.rava", "domain App\n")]);
    let p = f.load();
    fs::write(f.0.join("rava.lock"), "{").unwrap();
    reason(
        &p.check_lock(&serde_json::json!({}), true).unwrap_err(),
        Reason::LockSyntax,
    );
    fs::File::create(f.0.join("rava.lock"))
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    let e = p.check_lock(&serde_json::json!({}), true).unwrap_err();
    reason(&e, Reason::PackageLimit);
    assert_eq!(e.code, "E_LOCK");
    assert!(e.explanation.unwrap().facts.iter().any(|f| matches!(
        f.value,
        FactValue::Budget {
            maximum: Some(4194304),
            observed: Some(4194305),
            ..
        }
    )));
}
#[test]
fn package_local_spelling_hints_retain_the_typed_parameter() {
    let f = Fixture::new(&[(
        "App",
        "app.rava",
        "domain App\ndef multiply(value of Int, by factor of Int) ret Int =\n  return value times facto\ndef main() ret Int =\n  return call multiply(value: 6, by: 7)\n",
    )]);
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    let e = errors
        .iter()
        .find(|e| {
            e.explanation
                .as_ref()
                .is_some_and(|e| e.reason == Reason::UnknownBinding)
        })
        .unwrap();
    reason(e, Reason::UnknownBinding);
    assert_eq!(slice(&p.sources(), e, 0), "facto");
    assert!(e.explanation.as_ref().unwrap().facts.iter().any(|f|matches!(&f.value, FactValue::Binding {name,value_type,label} if name == "factor" && value_type == "Int" && label.as_deref() == Some("by"))));
}
#[test]
fn qualified_spelling_candidates_are_checked_in_the_original_package() {
    use rava_source::diagnostic::{ValidationResult, ValidationScope};
    let model = "domain Model\npublic def multiply(value of Int) ret Int =\n  return value times 3\npublic def multipli(value of Int) ret Bool =\n  return true\ndef secret() ret Int =\n  return 42\n";
    let f = Fixture::new(&[
        ("Model", "model.rava", model),
        (
            "App",
            "app.rava",
            "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.multipy(value: 14)\n",
        ),
    ]);
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    let e = &errors[0];
    reason(e, Reason::PackageName);
    assert_eq!(slice(&p.sources(), e, 0), "multipy");
    let evidence = e.explanation.as_ref().unwrap();
    assert_eq!(evidence.proposals.len(), 1, "{e:?}");
    assert_eq!(evidence.proposals[0].edits[0].replacement, "multiply");
    assert_eq!(
        evidence.proposals[0].validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked))
    );
    assert_eq!(evidence.validation_sources.len(), 3);
    fs::write(f.0.join("app.rava"), "domain App\nimport Model as M\ndef main() ret Int =\n  return call N.multiply(value: 14)\n").unwrap();
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    let e = &errors[0];
    assert_eq!(slice(&p.sources(), e, 0), "N");
    assert_eq!(
        e.explanation.as_ref().unwrap().proposals[0].edits[0].replacement,
        "M"
    );
    fs::write(
        f.0.join("app.rava"),
        "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.secrt()\n",
    )
    .unwrap();
    let e = f.load().compile(None).unwrap_err().remove(0);
    assert!(
        e.explanation.as_ref().unwrap().proposals.is_empty(),
        "{e:?}"
    );
}
#[test]
fn local_hint_validation_retains_imported_types_and_all_input_revisions() {
    use rava_source::diagnostic::{ValidationResult, ValidationScope};
    let f = Fixture::new(&[
        (
            "Model",
            "model.rava",
            "domain Model\npublic type Sale has\n  price of Int\n",
        ),
        (
            "App",
            "app.rava",
            "domain App\nimport Model as M\ndef multiply(value of M.Sale, by factor of Int) ret Int =\n  return value.price times facto\n",
        ),
    ]);
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    let e = errors
        .iter()
        .find(|e| {
            e.explanation
                .as_ref()
                .is_some_and(|e| e.reason == Reason::UnknownBinding)
        })
        .unwrap();
    let proposal = e
        .explanation
        .as_ref()
        .unwrap()
        .proposals
        .iter()
        .find(|p| p.edits[0].replacement == "factor")
        .unwrap();
    assert_eq!(
        proposal.validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked)),
        "{e:?}"
    );
    let sources = p.sources();
    let json = rava_diagnostics::diagnostic_json(
        &rava_diagnostics::Sources::new(sources.iter().map(Arc::as_ref)),
        e,
    );
    assert_eq!(
        json["explanation"]["proposals"][0]["validation"]["source_revisions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}
#[test]
fn duplicate_alias_reports_the_second_source_use_even_with_reversed_domains() {
    let f = Fixture::new(&[
        ("Z", "z.rava", "domain Z\n"),
        ("A", "a.rava", "domain A\n"),
        (
            "App",
            "app.rava",
            "domain App\nimport Z as M\nimport A as M\n",
        ),
    ]);
    let (e, _) = f.error();
    reason(&e, Reason::ImportAlias);
    assert!(e.labels[0].span.range().start > e.labels[1].span.range().start);
}
#[test]
fn standalone_source_loading_preserves_codes_and_byte_evidence() {
    let f = Fixture::new(&[]);
    let path = f.0.join("bad.rava");
    fs::write(&path, [b'#', b' ', 0xff]).unwrap();
    let e = rava_compiler::package::read_source(&path).unwrap_err();
    reason(&e, Reason::SourceEncoding);
    assert_eq!(e.code, "E_IO");
    assert!(e.explanation.unwrap().facts.iter().any(|f| matches!(
        f.value,
        FactValue::Source {
            byte_offset: Some(2),
            ..
        }
    )));
    let e = rava_compiler::package::read_source(&f.0).unwrap_err();
    reason(&e, Reason::PackageInput);
}
#[test]
fn initialization_cycles_keep_direct_and_called_dependency_chains() {
    for body in [
        "let first be second\nlet second be first\n",
        "let first as Int be call get()\nlet second be first\ndef get() ret Int =\n  return second\n",
    ] {
        let source = format!("domain App\n{body}def main() ret Int =\n  return 0\n");
        let f = Fixture::new(&[("App", "app.rava", &source)]);
        let p = f.load();
        let errors = p.compile(None).unwrap_err();
        let e = errors.iter().find(|e| e.code == "E_INIT_CYCLE").unwrap();
        reason(e, Reason::InitializationCycle);
        assert!(e.labels.len() >= 2, "{e:?}");
        assert!(e.explanation.as_ref().unwrap().facts.iter().any(|f|matches!(&f.value, FactValue::Cycle { nodes,.. } if nodes.len() >= 3 && nodes.first() == nodes.last() && nodes.iter().any(|n|n == "App.first") && nodes.iter().any(|n|n == "App.second"))));
    }
}
