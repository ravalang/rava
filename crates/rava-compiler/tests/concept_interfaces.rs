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
        ordinary.replace("code of Int", "code of Int\n  private label of String"),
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
