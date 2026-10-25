use rava_compiler::package::Package;
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new(model: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-concept-interfaces-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("rava.toml"), "[project]\nname='concepts'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n").unwrap();
        fs::write(
            root.join("app.rava"),
            "domain App\nimport Model as M\ndef main() ret Int =\n  return 42\n",
        )
        .unwrap();
        let fixture = Self(root);
        fixture.model(model);
        fixture
    }
    fn model(&self, source: &str) {
        fs::write(self.0.join("model.rava"), source).unwrap();
    }
    fn load(&self) -> Package {
        Package::load(&self.0.join("rava.toml")).unwrap()
    }
    fn interface(&self) -> Value {
        let p = self.load();
        p.interfaces(&p.compile(None).unwrap()).unwrap()
            [&rava_source::identity::ModuleIdentity::Project {
                domain: "Model".into(),
            }]
            .clone()
    }
    fn lock(&self) -> Value {
        let p = self.load();
        p.lock_data(&p.compile(None).unwrap()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn concept<'a>(interface: &'a Value, name: &str) -> &'a Value {
    interface["concepts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["declaration"]["name"] == json!([name]))
        .unwrap()
}
const TOKEN: &str = "domain Model\npublic closed type Token has\n  code of Int\n  supports order using function key\ndef key(from token of Token) ret Int =\n  return token.code\ndef other key(from token of Token) ret Int =\n  return token.code\n";

#[test]
fn default_arguments_change_public_identity_and_work_across_imports() {
    let model = "domain Model\npublic type Choice is either\n  First\n  or Last\npublic def chosen(value of Choice default Choice.First) ret Choice =\n  return value\npublic def answer(value of Int default 42) ret Int =\n  return value\n";
    let f = Fixture::new(model);
    fs::write(f.0.join("app.rava"), "domain App\nimport Model as M\ndef main() ret Bool =\n  return call M.answer() is 42 and call M.chosen() is M.Choice.First\n").unwrap();
    let p = f.load();
    assert_eq!(
        rava_reference::execute(&p.compile(None).unwrap(), Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    let first = f.lock();
    f.model(&format!(
        "# moved down\n{}",
        model.replace("return value", "let result be value\n  return result")
    ));
    assert_eq!(
        first["modules"]["Model"]["interface_hash"],
        f.lock()["modules"]["Model"]["interface_hash"]
    );
    for changed in [
        model.replace("default 42", "default 43"),
        model.replace("default Choice.First", "default Choice.Last"),
    ] {
        f.model(&changed);
        let next = f.lock();
        assert_ne!(
            first["modules"]["Model"]["interface_hash"],
            next["modules"]["Model"]["interface_hash"]
        );
        assert_ne!(
            first["modules"]["App"]["dependency_hash"],
            next["modules"]["App"]["dependency_hash"]
        );
    }
}

#[test]
fn complete_private_key_result_layouts_are_reachable_by_canonical_identity() {
    let source = "domain Model\ntype HiddenKey has\n  ordinal of Int\npublic closed type Token has\n  code of Int\n  supports equality using function key\ndef key(from token of Token) ret HiddenKey =\n  return HiddenKey {ordinal: token.code}\n";
    let f = Fixture::new(source);
    let interface = f.interface();
    assert_eq!(interface["version"], 2);
    assert!(interface["reachable_layouts"]["Model.HiddenKey"].is_object());
    let token = concept(&interface, "Token");
    assert_eq!(token["representation"], "closed");
    assert_eq!(token["construction"], "owner");
    assert_eq!(token["members"]["fields"][0]["access"], "owner");
    assert_eq!(
        token["comparison"]["function"]["module"],
        json!({"origin":"project","domain":"Model"})
    );
    assert_eq!(token["comparison"]["function"]["name"], json!(["key"]));
    assert_eq!(
        token["comparison"]["signature"]["result"]["declaration"],
        concept(&interface, "HiddenKey")["declaration"]
    );
    assert_eq!(interface["concepts"].as_array().unwrap().len(), 2);
    assert_eq!(concept(&interface, "HiddenKey")["construction"], "owner");
    let encoded = interface["concepts"].to_string();
    for transient in [
        "file_id",
        "revision",
        "source_span",
        "function_id",
        "type_id",
    ] {
        assert!(!encoded.contains(transient));
    }
}

#[test]
fn private_nominals_exposed_by_alias_and_function_retain_owner_construction() {
    let source = "domain Model\ntype Hidden has\n  code of Int\npublic alias Visible to Hidden\npublic def make() ret Hidden =\n  return Hidden {code: 42}\n";
    let f = Fixture::new(source);
    let interface = f.interface();
    let hidden = concept(&interface, "Hidden");
    assert_eq!(hidden["representation"], "ordinary");
    assert_eq!(hidden["construction"], "owner");
    assert_eq!(hidden["members"]["fields"][0]["access"], "public");
    assert_eq!(hidden["comparison"]["kind"], "structural");
    assert!(interface["reachable_layouts"]["Model.Hidden"].is_object());
}

#[test]
fn key_bodies_comments_and_local_bindings_preserve_interface_but_invalidate_dependencies() {
    let f = Fixture::new(TOKEN);
    let first = f.lock();
    for source in [
        TOKEN.replace("return token.code", "return token.code plus 1"),
        format!("# documentation\n{TOKEN}"),
        TOKEN.replace("token", "item"),
    ] {
        f.model(&source);
        let next = f.lock();
        assert_eq!(
            first["modules"]["Model"]["interface_hash"],
            next["modules"]["Model"]["interface_hash"]
        );
        assert_ne!(
            first["modules"]["Model"]["source_hash"],
            next["modules"]["Model"]["source_hash"]
        );
        assert_ne!(
            first["modules"]["App"]["dependency_hash"],
            next["modules"]["App"]["dependency_hash"]
        );
    }
}

#[test]
fn key_selection_signature_and_capability_change_the_interface() {
    let f = Fixture::new(TOKEN);
    let first = f.interface();
    for source in [
        TOKEN.replace("using function key", "using function other key"),
        TOKEN.replace("def key(from", "def key(of"),
        TOKEN.replace("supports order", "supports equality"),
    ] {
        f.model(&source);
        assert_ne!(first, f.interface());
    }
}

#[test]
fn ordinary_access_closedness_and_hidden_storage_change_internal_identity() {
    let ordinary = "domain Model\npublic type Token has\n  code of Int\n";
    let f = Fixture::new(ordinary);
    let first = f.interface();
    assert_eq!(concept(&first, "Token")["construction"], "public");
    for source in [
        ordinary.replace("  code", "  private code"),
        ordinary.replace("public type", "public closed type"),
        ordinary.replace("code of Int", "code of Int\n  and private label of String"),
    ] {
        f.model(&source);
        let changed = f.interface();
        assert_ne!(first, changed);
        assert_eq!(concept(&changed, "Token")["construction"], "owner");
    }
}

#[test]
fn generic_key_signature_uses_canonical_function_and_owner_ordinals() {
    let source = "domain Model\npublic closed type Box with any A, B has\n  value of A\n  supports equality using function box key\ndef box key with any Y, X(from box of Box of (X, Y)) ret X where X supports equality =\n  return box.value\n";
    let f = Fixture::new(source);
    let interface = f.interface();
    let row = concept(&interface, "Box");
    assert_eq!(row["comparison"]["substitution"], json!([1, 0]));
    assert_eq!(row["members"]["fields"][0]["type"]["ordinal"], 0);
    assert_eq!(row["comparison"]["signature"]["result"]["ordinal"], 1);
    assert_eq!(
        row["comparison"]["signature"]["generics"][1]["constraints"],
        json!(["equality"])
    );
    let renamed = source
        .replace("any Y, X", "any Q, P")
        .replace("(X, Y)", "(P, Q)")
        .replace("ret X where X", "ret P where P");
    f.model(&renamed);
    assert_eq!(interface, f.interface());
    let safety = &row["safety"]["comparison_safe"];
    assert_eq!(safety["state"], "dependent");
    assert_eq!(
        safety["arguments"],
        json!([{"ordinal":0,"property":"comparison_safe"}])
    );
}

#[test]
fn aliases_resolve_to_canonical_member_types_and_variants_keep_case_order() {
    let source = "domain Model\nalias Scalar to Int\npublic type Record has\n  value of Scalar\npublic closed type Choice is either\n  First with Record\n  or Second\n";
    let f = Fixture::new(source);
    let first = f.interface();
    f.model(&source.replace("value of Scalar", "value of Int"));
    let second = f.interface();
    assert_eq!(concept(&first, "Record"), concept(&second, "Record"));
    assert_eq!(
        concept(&first, "Choice")["members"]["cases"][0]["name"],
        "First"
    );
    assert_eq!(
        concept(&first, "Choice")["members"]["cases"][1]["name"],
        "Second"
    );
    assert_eq!(concept(&first, "Choice")["comparison"]["kind"], "none");
}

#[test]
fn stale_interface_locks_require_explicit_refresh_and_keep_the_envelope() {
    let f = Fixture::new(TOKEN);
    let first = f.lock();
    assert_eq!(first["lock_version"], 1);
    assert_eq!(first["profiles"]["concepts"], "rava.concepts/1");
    f.load().write_lock(&first).unwrap();
    let prior = fs::read(f.0.join("rava.lock")).unwrap();
    f.model(&TOKEN.replace("supports order", "supports equality"));
    let current = f.load();
    let next = current.lock_data(&current.compile(None).unwrap()).unwrap();
    assert_eq!(
        current.check_lock(&next, false).unwrap_err().code,
        "E_LOCK_STALE"
    );
    assert_eq!(prior, fs::read(f.0.join("rava.lock")).unwrap());
    current.write_lock(&next).unwrap();
    current.check_lock(&next, true).unwrap();
}

#[test]
fn members_fields_preserve_exported_identity_and_imported_rule_behavior() {
    let model = "domain Model\npublic type Team has\n  people of List of Int\n  and backup of List of Int\npublic noun team names Team\npublic members people of Team use its people\npublic A small team must have at most 3 people\n";
    let f = Fixture::new(model);
    fs::write(f.0.join("app.rava"), "domain App\nimport Model as M\ndef main() ret Bool =\n  return M.Team { people: [1, 2, 3], backup: [1, 2, 3, 4] } satisfies M.small team\n").unwrap();
    let program = f.load().compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    let interface = f.interface();
    assert!(
        interface.to_string().contains("\"field\":\"people\""),
        "{interface}"
    );
    let before = f.lock();
    f.model(&model.replace("use its people", "use its backup"));
    assert_ne!(
        before["modules"]["Model"]["interface_hash"],
        f.lock()["modules"]["Model"]["interface_hash"]
    );
    let changed = f.load().compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&changed, Default::default())
            .unwrap()
            .output,
        "false\n"
    );
}

#[test]
fn members_fields_on_imported_records_keep_access_and_closedness_checks() {
    let model = "domain Model\npublic type Team with any Item has\n  people of List of Item\n";
    let f = Fixture::new(model);
    fs::write(f.0.join("app.rava"), "domain App\nimport Model as M\nnoun team names M.Team of (Int)\nmembers people of M.Team of (Int) use its people\nA small team must have at most 3 people\ndef main() ret Int =\n  return 0\n").unwrap();
    f.load().compile(None).unwrap();
    f.model(&model.replace("  people", "  private people"));
    assert!(
        f.load()
            .compile(None)
            .unwrap_err()
            .iter()
            .any(|d| d.code == "E_PRIVATE")
    );
    f.model(&model.replace("public type", "public closed type"));
    assert!(
        f.load()
            .compile(None)
            .unwrap_err()
            .iter()
            .any(|d| d.code == "E_TYPE" && d.rule == Some("R033"))
    );
}

#[test]
fn qualified_members_fields_change_imported_rule_fingerprints() {
    let model = "domain Model\npublic type Team has\n  people of List of Int\n  and backup of List of Int\npublic noun team names Team\npublic members people of Team use its people\nrule positive for Int =\n  it > 0\npublic A small team must have at most 3 positive people\n";
    let f = Fixture::new(model);
    let fingerprint = || {
        f.load()
            .compile(None)
            .unwrap()
            .explanations()
            .iter()
            .find(|rule| rule.name.ends_with("small team"))
            .unwrap()
            .fingerprint
            .clone()
            .unwrap()
    };
    let first = fingerprint();
    f.model(&model.replace("use its people", "use its backup"));
    assert_ne!(first, fingerprint());
}
