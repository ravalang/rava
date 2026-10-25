use rava_compiler::package::Package;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-modules-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut manifest = "[project]\nname = 'test'\nlanguage = '0.0.1'\nunicode = '16.0.0'\nmarkdown = 'commonmark-0.31.2-safe'\n[grants]\n[modules]\n".to_string();
        for (i, (domain, source)) in files.iter().enumerate() {
            manifest += &format!("'{domain}' = '{i}.rava'\n");
            fs::write(root.join(format!("{i}.rava")), source).unwrap();
        }
        fs::write(root.join("rava.toml"), manifest).unwrap();
        Self(root)
    }
    fn load(&self) -> Package {
        Package::load(&self.0.join("rava.toml")).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn qualified_functions_private_helpers_and_original_origins() {
    let f = Fixture::new(&[
        (
            "Model",
            "domain Model\ndef helper() ret Int =\n  return 41\npublic def answer() ret Int =\n  return call helper() + 1\n",
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef helper() ret Int =\n  return 7\ndef main() ret Int =\n  return call M.answer()\n",
        ),
    ]);
    let p = f.load();
    let program = p.compile(None).unwrap();
    assert!(program.entry().is_some());
    assert!(program.functions().iter().any(|f| f.name == "Model.helper"));
    let f = program
        .functions()
        .iter()
        .find(|f| f.name == "Model.answer")
        .unwrap();
    assert_eq!(
        f.span.file(),
        p.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Model".into()
        }]
            .source
            .file()
    );
}
#[test]
fn imported_generic_records_variants_and_function_values() {
    let f = Fixture::new(&[
        (
            "Model",
            "domain Model\npublic type Box with any T has\n  value of T\npublic type Choice with any T is either\n  Yes with T\n  or No\npublic def identity with any T(value of T) ret T =\n  return value\n",
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret Int =\n  let f be function M.identity\n  let b as M.Box of (Int) be M.Box {value: 42}\n  let c as M.Choice of (Int) be M.Choice.Yes with b.value\n  return when c\n    is M.Choice.Yes with value then\n      yield call f(value: value)\n    is M.Choice.No then\n      yield 0\n",
        ),
    ]);
    f.load().compile(None).unwrap();
}
#[test]
fn private_function_rejected_at_original_reference() {
    let f = Fixture::new(&[
        (
            "Model",
            "domain Model\ndef hidden() ret Int =\n  return 1\n",
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.hidden()\n",
        ),
    ]);
    let p = f.load();
    let d = p.compile(None).unwrap_err();
    assert_eq!(d[0].code, "E_PRIVATE");
    assert_eq!(
        d[0].labels[0].span.file(),
        p.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "App".into()
        }]
            .source
            .file()
    );
}

#[test]
fn inferred_private_record_fields_remain_private() {
    let model = "domain Model\ntype Secret with any T has\n  value of T\npublic def make() ret Secret of (String) =\n  return Secret {value: \"leaked\"}\npublic def read(value of Secret of (String)) ret String =\n  return value.value\npublic type Box has\n  secret of Secret of (String)\npublic def boxed() ret Box =\n  return Box {secret: call make()}\n";
    for (setup, expression) in [
        ("let s be call M.make()", "s.value"),
        ("let s be call M.make()", "s's value"),
        ("let s be call M.boxed()", "s.secret.value"),
        (
            "let s be call M.make()",
            "when s\n    has fields (value as v) then\n      yield v",
        ),
    ] {
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret String =\n  {setup}\n  return {expression}\n"
        );
        let f = Fixture::new(&[("Model", model), ("App", &app)]);
        let p = f.load();
        let errors = p.compile(None).unwrap_err();
        assert_eq!(errors[0].code, "E_PRIVATE", "{app}: {errors:?}");
        assert_eq!(
            errors[0].labels[0].span.file(),
            p.modules[&rava_source::identity::ModuleIdentity::Project {
                domain: "App".into()
            }]
                .source
                .file()
        );
        assert!(errors[0].labels.iter().any(|l| {
            !l.primary
                && l.span.file()
                    == p.modules[&rava_source::identity::ModuleIdentity::Project {
                        domain: "Model".into(),
                    }]
                        .source
                        .file()
        }));
    }
    let f = Fixture::new(&[
        ("Model", model),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret String =\n  return call M.read(value: call M.make())\n",
        ),
    ]);
    assert_eq!(output(&f.load()), "leaked\n");

    let app = "domain App\nimport Model as M\ndef main() ret Option of String =\n  let s be call M.boxed()\n  return extract path \"secret.value\" from s\n";
    let f = Fixture::new(&[("Model", model), ("App", app)]);
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_PRIVATE");

    let component = "domain Model\ntype Properties has\n  title of String\npublic def panel(properties of Properties, children of List of Ui) ret Ui =\n  let title be properties.title\n  return jsx\"\"\"<p>${title}</p>\"\"\"\n";
    let app = "domain App\nimport Model as M\ndef main() ret Ui =\n  return jsx\"\"\"<M.Panel title=\"private\" />\"\"\"\n";
    let f = Fixture::new(&[("Model", component), ("App", app)]);
    let errors = f.load().compile(None).unwrap_err();
    assert_eq!(errors[0].code, "E_PRIVATE", "{errors:?}");
}

#[test]
fn editor_inspection_keeps_local_private_generic_field_types() {
    let text = "type Box with any T has\n  value of T\n";
    let source = rava_source::SourceStore::default()
        .add(
            "local.rava",
            text.as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let module = rava_syntax::parse(&source).unwrap();
    assert_eq!(
        rava_compiler::editor::field_types(&module, "Box of (Int)"),
        vec![("value".into(), "Int".into())]
    );
}
fn output(package: &Package) -> String {
    let program = package.compile(None).unwrap();
    rava_reference::execute(&program, rava_reference::Config::default())
        .unwrap()
        .output
}
#[test]
fn constants_follow_dependencies_and_functions_capture_them() {
    let f = Fixture::new(&[
        (
            "Model",
            "domain Model\nlet answer be call plus(value: base)\nlet base be 40\ndef plus(value of Int) ret Int =\n  return value + 2\npublic def answer() ret Int =\n  return answer\n",
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.answer()\n",
        ),
    ]);
    // Constants and functions share the value namespace.
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_SCOPE");
    let f = Fixture::new(&[
        (
            "Model",
            "domain Model\nlet answer be call plus(value: base)\nlet base be 40\ndef plus(value of Int) ret Int =\n  return value + 2\npublic def get answer() ret Int =\n  return answer\n",
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.get answer()\n",
        ),
    ]);
    assert_eq!(output(&f.load()), "42\n");
}
#[test]
fn constants_in_recursive_functions_closures_and_rules() {
    let f = Fixture::new(&[(
        "App",
        "domain App\nlet base be 40\nlet inc be 2\ntype Item has\n  value of Int\nrule enough for Item =\n  its value >= base\ndef recurse(value of Int) ret Int =\n  return when value == 0 then base otherwise call recurse(value: value - 1)\ndef main() ret Int =\n  let f be function recurse\n  let good be Item {value: 42} satisfies enough\n  return when good then call f(value: 3) + inc otherwise 0\n",
    )]);
    assert_eq!(output(&f.load()), "42\n");
}
#[test]
fn constant_cycles_through_called_functions_are_original_diagnostics() {
    let f = Fixture::new(&[(
        "App",
        "domain App\nlet first as Int be call get()\nlet second be first\ndef get() ret Int =\n  return second\ndef main() ret Int =\n  return 0\n",
    )]);
    let p = f.load();
    let d = p.compile(None).unwrap_err();
    assert_eq!(d[0].code, "E_INIT_CYCLE");
    assert_eq!(
        d[0].labels[0].span.file(),
        p.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "App".into()
        }]
            .source
            .file()
    );
}
#[test]
fn canonical_manifest_pair_checks_as_a_library() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/spec/v0.1/examples/modules-example.toml");
    let p = Package::load(&path).unwrap();
    assert!(p.compile(None).unwrap().entry().is_none());
}
#[test]
fn module_cycles_missing_imports_and_alias_collisions() {
    for (a, b, code) in [
        (
            "domain A\nimport B as B\n",
            "domain B\nimport A as A\n",
            "E_MODULE_CYCLE",
        ),
        ("domain A\nimport Missing as M\n", "domain B\n", "E_IMPORT"),
        (
            "domain A\nimport B as M\nimport B as M\n",
            "domain B\n",
            "E_IMPORT",
        ),
        ("domain A\nimport B as Core\n", "domain B\n", "E_IMPORT"),
    ] {
        let f = Fixture::new(&[("A", a), ("B", b)]);
        assert_eq!(
            Package::load(&f.0.join("rava.toml"))
                .unwrap_err()
                .diagnostics[0]
                .code,
            code
        );
    }
}
#[test]
fn all_qualified_reference_forms_enforce_privacy() {
    let model = "domain Model\ntype Item has\n  value of Int\ntype Choice is either\n  Yes with Int\n  or No\ndef secret(value of Int) ret Int =\n  return value\nrule hidden for Item =\n  true\n";
    for body in [
        "def main() ret Int =\n  return call M.secret(value: 1)\n",
        "def main() ret Int =\n  let f be function M.secret\n  return call f(value: 1)\n",
        "def inspect(value of M.Item) ret Int =\n  return value.value\n",
        "def main() ret Int =\n  let x be M.Item {value: 1}\n  return x.value\n",
        "def main() ret Int =\n  let x be M.Choice.Yes with 1\n  return 1\n",
        "alias Item to List of M.Item\n",
        "def main() ret Bool =\n  return 1 satisfies M.hidden\n",
        "noun item names M.Item\n",
    ] {
        let app = format!("domain App\nimport Model as M\n{body}");
        let f = Fixture::new(&[("Model", model), ("App", &app)]);
        assert_eq!(
            f.load().compile(None).unwrap_err()[0].code,
            "E_PRIVATE",
            "{body}"
        );
    }
}
#[test]
fn imported_cases_do_not_enter_unqualified_namespace() {
    let f = Fixture::new(&[
        (
            "M",
            "domain M\npublic type Choice is either\n  Yes\n  or No\n",
        ),
        (
            "A",
            "domain A\nimport M as M\ndef main() ret Int =\n  let value be Yes\n  return 0\n",
        ),
    ]);
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_SCOPE");
}
#[test]
fn imported_aliases_preserve_constructor_and_nominal_identity() {
    let f = Fixture::new(&[
        (
            "M",
            "domain M\npublic type Choice is either\n  Yes with Int\n  or No\npublic alias Answer to Choice\n",
        ),
        (
            "A",
            "domain A\nimport M as M\ndef main() ret Int =\n  let value as M.Choice be M.Answer.Yes with 42\n  return when value\n    is M.Answer.Yes with value then\n      yield value\n    is M.Answer.No then\n      yield 0\n",
        ),
    ]);
    assert_eq!(output(&f.load()), "42\n");
}
#[test]
fn same_spelled_nominal_types_are_distinct() {
    let f = Fixture::new(&[
        (
            "M",
            "domain M\npublic type Item has\n  value of Int\npublic def get() ret Item =\n  return Item {value: 42}\n",
        ),
        (
            "A",
            "domain A\nimport M as M\ntype Item has\n  value of Int\ndef main() ret Int =\n  let value as Item be call M.get()\n  return value.value\n",
        ),
    ]);
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_TYPE");
}
#[test]
fn interfaces_ignore_comments_order_and_private_bodies_but_dependencies_change() {
    let f = Fixture::new(&[
        (
            "M",
            "domain M\npublic def answer() ret Int =\n  return call helper()\ndef helper() ret Int =\n  return 42\n",
        ),
        (
            "A",
            "domain A\nimport M as M\ndef main() ret Int =\n  return call M.answer()\n",
        ),
    ]);
    let p = f.load();
    let first = p.lock_data(&p.compile(None).unwrap()).unwrap();
    fs::write(f.0.join("0.rava"),"domain M\n# reordered implementation\ndef helper() ret Int =\n  return 43\npublic def answer() ret Int =\n  return call helper()\n").unwrap();
    let p = f.load();
    let second = p.lock_data(&p.compile(None).unwrap()).unwrap();
    assert_eq!(
        first["modules"]["M"]["interface_hash"],
        second["modules"]["M"]["interface_hash"]
    );
    assert_ne!(
        first["modules"]["M"]["source_hash"],
        second["modules"]["M"]["source_hash"]
    );
    assert_ne!(
        first["modules"]["A"]["dependency_hash"],
        second["modules"]["A"]["dependency_hash"]
    );
}
#[test]
fn lock_lifecycle_detects_stale_tampered_and_concurrent_inputs() {
    let f = Fixture::new(&[("A", "domain A\ndef main() ret Int =\n  return 42\n")]);
    let p = f.load();
    let data = p.lock_data(&p.compile(None).unwrap()).unwrap();
    p.check_lock(&data, false).unwrap();
    assert_eq!(
        p.check_lock(&data, true).unwrap_err().code,
        "E_LOCK_MISSING"
    );
    p.write_lock(&data).unwrap();
    let first = fs::read(f.0.join("rava.lock")).unwrap();
    p.check_lock(&data, true).unwrap();
    p.write_lock(&data).unwrap();
    assert_eq!(first, fs::read(f.0.join("rava.lock")).unwrap());
    fs::write(f.0.join("rava.lock"), "{}").unwrap();
    assert_eq!(p.check_lock(&data, false).unwrap_err().code, "E_LOCK_STALE");
    fs::write(f.0.join("rava.lock"), "{").unwrap();
    assert_eq!(p.check_lock(&data, false).unwrap_err().code, "E_LOCK");
    p.write_lock(&data).unwrap();
    fs::write(f.0.join(".rava.lock.pending"), "reserved").unwrap();
    p.write_lock(&data).unwrap();
    assert_eq!(
        fs::read_to_string(f.0.join(".rava.lock.pending")).unwrap(),
        "reserved"
    );
    {
        let guard = fs::File::open(f.0.join(".rava.lock.guard")).unwrap();
        guard.try_lock().unwrap();
        assert_eq!(p.write_lock(&data).unwrap_err().code, "E_LOCK_CONFLICT");
    }
    fs::write(
        f.0.join("0.rava"),
        "domain A\ndef main() ret Int =\n  return 43\n",
    )
    .unwrap();
    assert_eq!(p.write_lock(&data).unwrap_err().code, "E_LOCK_CONFLICT");
    assert_eq!(first, fs::read(f.0.join("rava.lock")).unwrap());
    let current = f.load();
    let changed = current.lock_data(&current.compile(None).unwrap()).unwrap();
    assert_eq!(
        current.check_lock(&changed, false).unwrap_err().code,
        "E_LOCK_STALE"
    );
}
#[cfg(unix)]
#[test]
fn rejects_symlink_escapes_hardlinks_and_lock_symlinks() {
    use std::os::unix::fs::symlink;
    let outside = Fixture::new(&[("A", "domain A\n")]);
    let f = Fixture::new(&[("A", "domain A\n"), ("B", "domain B\n")]);
    fs::remove_file(f.0.join("0.rava")).unwrap();
    symlink(outside.0.join("0.rava"), f.0.join("0.rava")).unwrap();
    assert_eq!(
        Package::load(&f.0.join("rava.toml"))
            .unwrap_err()
            .diagnostics[0]
            .code,
        "E_MODULE_PATH"
    );
    fs::remove_file(f.0.join("0.rava")).unwrap();
    fs::write(f.0.join("0.rava"), "domain A\n").unwrap();
    fs::remove_file(f.0.join("1.rava")).unwrap();
    fs::hard_link(f.0.join("0.rava"), f.0.join("1.rava")).unwrap();
    assert_eq!(
        Package::load(&f.0.join("rava.toml"))
            .unwrap_err()
            .diagnostics[0]
            .code,
        "E_MODULE_PATH"
    );
    let p = outside.load();
    let data = p.lock_data(&p.compile(None).unwrap()).unwrap();
    symlink(f.0.join("external-lock"), outside.0.join("rava.lock")).unwrap();
    assert_eq!(p.write_lock(&data).unwrap_err().code, "E_LOCK");
}
#[test]
fn manifest_rejects_unknown_fields_types_profiles_and_bad_grants() {
    let f = Fixture::new(&[]);
    let base = fs::read_to_string(f.0.join("rava.toml")).unwrap();
    let cases = vec![
        base.replace("language = '0.0.1'", "language = '0.2'"),
        base.replace("unicode = '16.0.0'", "unicode = '17.0.0'"),
        base.replace("name = 'test'", "name = 7"),
        base.replace("name = 'test'", "name = ''"),
        base.replace("[grants]", "[grants]\nunknown = 1"),
        base.replace("[grants]", "[project.other]\nx = 1\n[grants]"),
        base.replace(
            "[grants]",
            "[grants.x]\nkind = 'file-read'\nroot = '.'\nmaximum_bytes = 0",
        ),
        base.replace(
            "[grants]",
            "[grants.x]\nkind = 'file-write'\nroot = '.'\nmaximum_bytes = 1\npersistence = 'maybe'",
        ),
        base.replace(
            "[grants]",
            "[grants]\n[adapters.x]\nimplementation='x'\nversion='1'\ngrant='missing'",
        ),
    ];
    for text in cases {
        fs::write(f.0.join("rava.toml"), text).unwrap();
        assert_eq!(
            Package::load(&f.0.join("rava.toml"))
                .unwrap_err()
                .diagnostics[0]
                .code,
            "E_MANIFEST"
        );
    }
    let provider = "[grants.x]\nkind='provider'\noperations=['transcribe']\nendpoints=['ENDPOINT']\ncredential_env='KEY'\nmaximum_bytes=1\ntimeout_nanoseconds=1";
    for endpoint in [
        "http://example.com",
        "https://example.com/path",
        "https://user:pass@example.com",
        "https://example.com?query",
        "https://example.com#fragment",
        "https://",
        "https://example.com\\\\path",
    ] {
        fs::write(
            f.0.join("rava.toml"),
            base.replace("[grants]", &provider.replace("ENDPOINT", endpoint)),
        )
        .unwrap();
        assert!(Package::load(&f.0.join("rava.toml")).is_err(), "{endpoint}");
    }
    fs::write(
        f.0.join("rava.toml"),
        base.replace(
            "[grants]",
            &provider.replace("ENDPOINT", "https://example.com:443"),
        ),
    )
    .unwrap();
    f.load();
}
#[test]
fn toml_multiline_quoted_keys_and_inline_tables_are_parsed_as_data() {
    let f = Fixture::new(&[]);
    fs::write(f.0.join("rava.toml"),"project = { name = '''line\nname''', language = '0.0.1', unicode = '16.0.0', markdown = 'commonmark-0.31.2-safe' }\ngrants = {}\nmodules = {}\n").unwrap();
    f.load();
}
#[test]
fn public_interfaces_include_reachable_private_layouts() {
    let f = Fixture::new(&[(
        "A",
        "domain A\ntype Private has\n  value of Int\npublic def get() ret Private =\n  return Private {value: 42}\n",
    )]);
    let p = f.load();
    let first = p.interfaces(&p.compile(None).unwrap()).unwrap();
    assert!(first[&rava_source::identity::ModuleIdentity::Project { domain: "A".into() }]["reachable_layouts"]["A.Private"].is_object());
    fs::write(f.0.join("0.rava"),"domain A\ntype Private has\n  value of Int\n  and other of Bool\npublic def get() ret Private =\n  return Private {value: 42, other: true}\n").unwrap();
    let p = f.load();
    let second = p.interfaces(&p.compile(None).unwrap()).unwrap();
    assert_ne!(first, second);
}
#[test]
fn snapshots_are_immutable_and_dependency_order_is_deterministic() {
    let f = Fixture::new(&[
        ("Z", "domain Z\ndef main() ret Int =\n  return 42\n"),
        ("A", "domain A\n"),
    ]);
    let p = f.load();
    assert_eq!(
        p.order,
        ["A", "Z"].map(|domain| rava_source::identity::ModuleIdentity::Project {
            domain: domain.into()
        })
    );
    fs::write(f.0.join("0.rava"), "invalid source now").unwrap();
    assert_eq!(output(&p), "42\n");
}
#[test]
fn entry_selection_checks_all_units_and_requires_unique_default() {
    let f = Fixture::new(&[
        ("A", "domain A\ndef main() ret Int =\n  return 1\n"),
        ("B", "domain B\ndef main() ret Int =\n  return 2\n"),
    ]);
    let p = f.load();
    assert!(p.compile(None).unwrap().entry().is_none());
    let explicit = p.compile(Some("B.main")).unwrap();
    assert_eq!(
        rava_reference::execute(&explicit, rava_reference::Config::default())
            .unwrap()
            .output,
        "2\n"
    );
    assert_eq!(
        p.compile(Some("Missing.main")).unwrap_err()[0].code,
        "E_ENTRY"
    );
}
#[test]
fn constants_are_initialized_once_and_lexical_shadowing_is_local() {
    let f = Fixture::new(&[(
        "A",
        "domain A\nlet value be 40 + 2\ndef get() ret Int =\n  return value\ndef local() ret Int =\n  let value be 7\n  return value\ndef main() ret Int =\n  return call get() + call get() + call local()\n",
    )]);
    let p = f.load();
    let program = p.compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&program, rava_reference::Config::default())
            .unwrap()
            .output,
        "91\n"
    );
    let initializer = program
        .functions()
        .iter()
        .position(|f| f.name == "$init:A.value")
        .unwrap();
    let calls=program.functions().iter().flat_map(|f|&f.blocks).flat_map(|b|&b.instructions).filter(|i|matches!(&i.operation,rava_core::Operation::Call{function,..} if function.0==initializer)).count();
    assert_eq!(calls, 1);
}
#[test]
fn local_narrative_vocabulary_on_imported_types_is_explicit() {
    let model = "domain M\npublic type Team has\n  people of List of Int\npublic def people(value of Team) ret List of Int =\n  return value.people\nnoun team names Team\nmembers people of Team use people\n";
    let app = "domain A\nimport M as M\nnoun team names M.Team\nmembers people of M.Team use M.people\nA valid team must have at least 2 people\ndef main() ret Bool =\n  return M.Team {people: [1,2]} satisfies valid team\n";
    let f = Fixture::new(&[("M", model), ("A", app)]);
    assert_eq!(output(&f.load()), "true\n");
    fs::write(
        f.0.join("1.rava"),
        app.replace("noun team names M.Team\n", ""),
    )
    .unwrap();
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_VOCABULARY");
}
#[test]
fn rule_fingerprints_include_imported_functions_and_constant_initializers() {
    let model = "domain M\nlet threshold be 40\npublic def enough(value of Int) ret Bool =\n  return value >= threshold\n";
    let app = "domain A\nimport M as M\npublic rule enough for Int =\n  call M.enough(value: it)\ndef main() ret Bool =\n  return 42 satisfies enough\n";
    let f = Fixture::new(&[("M", model), ("A", app)]);
    let p = f.load();
    let first = p.interfaces(&p.compile(None).unwrap()).unwrap();
    fs::write(f.0.join("0.rava"), model.replace("be 40", "be 43")).unwrap();
    let p = f.load();
    let second = p.interfaces(&p.compile(None).unwrap()).unwrap();
    assert_ne!(
        first[&rava_source::identity::ModuleIdentity::Project { domain: "A".into() }],
        second[&rava_source::identity::ModuleIdentity::Project { domain: "A".into() }]
    );
    assert_eq!(output(&p), "false\n");
}
#[test]
fn prelude_qualification_is_explicit_and_cannot_reach_the_entry_wrapper() {
    let f = Fixture::new(&[(
        "A",
        "domain A\ndef main() ret Core.Number =\n  return call Core.as number(value: 42)\n",
    )]);
    assert_eq!(output(&f.load()), "42\n");
    let f = Fixture::new(&[
        (
            "M",
            "domain M\npublic def helper() ret Int =\n  return call main()\n",
        ),
        (
            "A",
            "domain A\nimport M as M\ndef main() ret Int =\n  return call M.helper()\n",
        ),
    ]);
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_SCOPE");
    fs::write(
        f.0.join("0.rava"),
        "domain M\npublic def helper() ret Int =\n  return call Core.main()\n",
    )
    .unwrap();
    assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_SCOPE");
}
#[test]
fn standalone_constants_and_core_qualification_keep_native_core_semantics() {
    let source=rava_source::SourceStore::default().add("standalone",b"let value be 42\ndef main() ret Core.Number =\n  return call Core.as number(value: value)\n",rava_source::SourceLimit::default()).unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, rava_reference::Config::default())
            .unwrap()
            .output,
        "42\n"
    );
}
#[test]
fn constants_are_pure_and_monomorphic_even_when_unused() {
    for (body, code) in [
        (
            "let value be call effect()\ndef effect() ret Int requires [Console] =\n  return 42\n",
            "E_EFFECT",
        ),
        (
            "let value be []\ndef first() ret List of Int =\n  return value\ndef second() ret List of String =\n  return value\n",
            "E_TYPE",
        ),
        ("let value be []\n", "E_UNDETERMINED_TYPE"),
        ("let value be other\nlet other be value\n", "E_INIT_CYCLE"),
    ] {
        let f = Fixture::new(&[(
            "A",
            &format!("domain A\n{body}def main() ret Int =\n  return 0\n"),
        )]);
        assert_eq!(f.load().compile(None).unwrap_err()[0].code, code, "{body}");
    }
}
#[test]
fn path_rules_validate_resolved_containment_and_module_identity() {
    let f = Fixture::new(&[("A", "domain A\n")]);
    let path = f.0.join("rava.toml");
    let base = fs::read_to_string(&path).unwrap();
    fs::create_dir(f.0.join("nested")).unwrap();
    fs::write(&path, base.replace("0.rava", "nested/../0.rava")).unwrap();
    f.load();
    fs::write(&path, base.replace("0.rava", "/absolute.rava")).unwrap();
    assert_eq!(
        Package::load(&path).unwrap_err().diagnostics[0].code,
        "E_MODULE_PATH"
    );
    fs::write(&path, &base).unwrap();
    fs::write(f.0.join("0.rava"), "domain Different\n").unwrap();
    assert_eq!(
        Package::load(&path).unwrap_err().diagnostics[0].code,
        "E_MODULE_DOMAIN"
    );
    fs::write(f.0.join("0.rava"), b"\xff").unwrap();
    assert_eq!(
        Package::load(&path).unwrap_err().diagnostics[0].code,
        "E_ENCODING"
    );
    assert_eq!(
        Package::load(&f.0).unwrap_err().diagnostics[0].code,
        "E_MANIFEST"
    );
}

#[test]
fn forward_constant_closures_infer_before_calls_and_keep_shared_captures() {
    for declarations in [
        "let answer be call add(value: 40)\nlet add be function(value of Int) ret Int =\n  return value + offset\nlet offset be 2\n",
        "let answer be call add(value: 40)\nlet add be forward\nlet forward be function(value of Int) ret Int =\n  return value + offset\nlet offset be 2\n",
        "let answer be call apply(using: add, value: 40)\nlet add be function(value of Int) ret Int =\n  return value + offset\nlet offset be 2\ndef apply with any T(using f of Function(value of T) ret (T) requires [], value of T) ret T =\n  return call f(value: value)\n",
        "let answer be call outer(value: 40)\nlet outer be function(value of Int) ret Int =\n  let inner be function() ret Int =\n    return value + offset\n  return call inner()\nlet offset be 2\n",
        "let answer be when 42 satisfies enough then 42 otherwise 0\nrule enough for Int =\n  call test(value: it)\nlet test be function(value of Int) ret Bool =\n  return value >= offset\nlet offset be 40\n",
        "let answer be call identity(value: 42)\nlet identity be function generic\ndef generic with any T(value of T) ret T =\n  let read be function() ret Int =\n    return offset\n  let ignored be call read()\n  return value\nlet offset be 2\n",
    ] {
        let f = Fixture::new(&[(
            "App",
            &format!("domain App\n{declarations}def main() ret Int =\n  return answer\n"),
        )]);
        assert_eq!(output(&f.load()), "42\n", "{declarations}");
    }
}

#[test]
fn constant_closure_types_are_monomorphic_and_cycles_remain_rejected() {
    for (declarations, code) in [
        (
            "let cached be function identity\nlet number be call cached(value: 42)\nlet text be call cached(value: \"text\")\ndef identity with any T(value of T) ret T =\n  return value\n",
            "E_TYPE",
        ),
        (
            "let cached be function() ret Int =\n  return answer\nlet answer be call cached()\n",
            "E_INIT_CYCLE",
        ),
        (
            "let cached be function identity\ndef identity with any T(value of T) ret T =\n  return value\n",
            "E_UNDETERMINED_TYPE",
        ),
    ] {
        let f = Fixture::new(&[(
            "App",
            &format!("domain App\n{declarations}def main() ret Int =\n  return 42\n"),
        )]);
        assert_eq!(
            f.load().compile(None).unwrap_err()[0].code,
            code,
            "{declarations}"
        );
    }
}

#[test]
fn explicit_core_calls_bypass_local_bindings_in_both_compilation_modes() {
    let text = "def main() ret Nat =\n  let size be function(of items of List of Int) ret Nat =\n    return 42\n  return call Core.size(of: [1,2])\n";
    let f = Fixture::new(&[("App", &format!("domain App\n{text}"))]);
    assert_eq!(output(&f.load()), "2\n");
    let source = rava_source::SourceStore::default()
        .add(
            "standalone",
            text.as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, rava_reference::Config::default())
            .unwrap()
            .output,
        "2\n"
    );
}

#[test]
fn core_qualification_cannot_resolve_user_types_or_constructors() {
    for text in [
        "type Local has\n  value of Int\ndef main() ret Core.Local =\n  return Local {value: 42}\n",
        "type Local is either\n  Ready\ndef main() ret Local =\n  return Core.Local.Ready\n",
    ] {
        let f = Fixture::new(&[("App", &format!("domain App\n{text}"))]);
        assert_eq!(f.load().compile(None).unwrap_err()[0].code, "E_SCOPE");
        let source = rava_source::SourceStore::default()
            .add(
                "standalone",
                text.as_bytes(),
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        assert_eq!(
            rava_compiler::compile(&source).unwrap_err()[0].code,
            "E_SCOPE"
        );
    }
}

#[test]
fn json_package_holes_keep_local_constant_and_closure_origins() {
    let f = Fixture::new(&[
        (
            "Model",
            r#"domain Model
let label be "constant"
let doc be json"""{"value":${label}}"""
public def make(label of String) ret Json =
  let f be function () ret Json =
    return json"""[${label},${doc}]"""
  return call f()
"#,
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret String =\n  return call render json(value: call M.make(label: \"local\"))\n",
        ),
    ]);
    let p = f.load().compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&p, Default::default())
            .unwrap()
            .output,
        "[\"local\",{\"value\":\"constant\"}]\n"
    );
    let f = Fixture::new(&[
        (
            "Model",
            "domain Model\r\npublic def make() ret Json =\r\n  let text be \"🌿\"\r\n  return json\"\"\"[${missing}]\"\"\"\r\n",
        ),
        (
            "App",
            "domain App\nimport Model as M\ndef main() ret Json =\n  return call M.make()\n",
        ),
    ]);
    let p = f.load();
    let errors = p.compile(None).unwrap_err();
    assert_eq!(errors[0].code, "E_SCOPE");
    let span = errors[0].labels[0].span;
    assert_eq!(
        span.file(),
        p.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Model".into()
        }]
            .source
            .file()
    );
    assert_eq!(
        p.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Model".into()
        }]
            .source
            .slice(span)
            .unwrap(),
        "missing"
    );
}
#[test]
fn jsx_package_components_and_holes_keep_original_identity() {
    let component = "domain Cards\npublic type Properties with any T has\n  title of T\npublic def card with any T(properties of Properties of (T), children of List of Ui) ret Ui =\n  return call ui fragment(children: children)\n";
    let app = "domain App\nimport Cards as C\ndef main() ret String =\n  let title be 42\n  let card be \"local text\"\n  return call render ui(value: jsx\"\"\"<C.Card title=\"${title}\">${card}</C.Card>\"\"\")\n";
    let f = Fixture::new(&[("Cards", component), ("App", app)]);
    assert_eq!(output(&f.load()), "local text\n");
    let invalid = app.replace("${card}", "${missing}").replace('\n', "\r\n");
    let f = Fixture::new(&[("Cards", component), ("App", &invalid)]);
    let package = f.load();
    let errors = package.compile(None).unwrap_err();
    let at = invalid.find("missing}").unwrap();
    assert_eq!(errors[0].code, "E_SCOPE");
    assert_eq!(
        errors[0].labels[0].span.file(),
        package.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "App".into()
        }]
            .source
            .file()
    );
    assert_eq!(errors[0].labels[0].span.range(), at..at + 7);
}
#[test]
fn loader_exposes_mapped_module_syntax_diagnostics() {
    let model = "domain Model\npublic def item() ret Int =\n  return 42\n";
    let f = Fixture::new(&[("Model", model)]);
    assert!(f.load().syntax_diagnostics().is_empty());
    let f = Fixture::new(&[
        ("Model", model),
        (
            "Broken",
            "domain Broken\ndef main() ret Int =\n  return (1 +",
        ),
    ]);
    let p = f.load();
    let syntax = p.syntax_diagnostics();
    assert_eq!(syntax.len(), 1);
    assert_eq!(syntax[0].code, "E_PARSE");
    assert_eq!(
        syntax[0].labels[0].span.file(),
        p.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Broken".into()
        }]
            .source
            .file()
    );
    let errors = p.compile(None).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|d| d.code == "E_PARSE" && d.labels[0].span == syntax[0].labels[0].span)
    );
}
