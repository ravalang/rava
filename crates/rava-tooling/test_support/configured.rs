//! Genuine configured host inputs shared by tooling and LSP qualification.
#![allow(dead_code)]
use rava_compiler::{
    package::{HostSession, hash},
    standard::StandardContext,
};
use rava_source::configuration::{BuildProfile, ObjectKind};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "../../rava-source/test_support/configuration.rs"]
mod catalog;

pub const APP: &str = "domain App\ndef main() ret Int =\n  return 42\n";
pub const HEADER: &str = "[project]\nname='editor'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";

pub struct Fixture {
    pub root: PathBuf,
    pub selection: PathBuf,
    pub standard: StandardContext,
}
impl Fixture {
    pub fn new(standard: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-configured-editor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o700)).unwrap();
        let catalog = catalog::catalog(hash);
        let catalog_file = root.join("catalog.json");
        fs::write(&catalog_file, catalog.canonical_bytes()).unwrap();
        let mut objects = Vec::new();
        let mut inventories = Vec::new();
        for object in &catalog.record().objects {
            let file = root.join(object.digest.as_str());
            fs::write(&file, catalog.object_bytes(&object.digest).unwrap()).unwrap();
            objects.push(json!({"digest":object.digest.as_str(),"file":file}));
            if matches!(
                object.kind,
                ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
            ) {
                inventories.push(json!({"inventory":object.digest.as_str(),"root":root.join(format!("native-{}",object.digest.as_str()))}));
            }
        }
        write_json(
            &root.join("bindings.json"),
            &json!({"schema":"rava.local-catalog-bindings","version":1,"catalog":catalog.digest().as_str(),"objects":objects,"inventories":inventories,"reports":[root.join("qualification.json")]}),
        );
        let row = catalog
            .record()
            .rows
            .iter()
            .find(|row| {
                row.target == rava_stdlib::TARGET && row.profile == BuildProfile::Development
            })
            .unwrap();
        let selection = root.join("selection.json");
        write_json(
            &selection,
            &json!({"schema":"rava.host-selection","version":1,"catalog":catalog.digest().as_str(),"catalog_file":catalog_file,"bindings_file":root.join("bindings.json"),"input_store":cache,"target":row.target,"profile":"development","approved":[{"target":row.target,"profile":"development","qualification":row.qualification.as_str()}]}),
        );
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        let fixture = Self {
            root,
            selection,
            standard: StandardContext::from_root(bundle),
        };
        fixture.put(
            "rava.toml",
            &format!(
                "{HEADER}[modules]\nApp='app.rava'\n{}",
                if standard {
                    "[standard]\nmodules=['Rava.String']\n"
                } else {
                    ""
                }
            ),
        );
        fixture.put("app.rava", APP);
        fixture
    }
    pub fn put(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }
    pub fn manifest(&self) -> PathBuf {
        self.root.join("rava.toml")
    }
    pub fn uri(&self, name: &str) -> String {
        rava_tooling_uri(&self.root.join(name))
    }
    pub fn session(&self) -> HostSession {
        HostSession::open(&self.selection, 0).unwrap()
    }
    pub fn lock(&self, row: Option<&str>) -> String {
        let package = self
            .session()
            .update_lock(&self.manifest(), row, &self.standard, false, 0)
            .unwrap();
        package
            .configuration()
            .unwrap()
            .digest()
            .as_str()
            .to_owned()
    }
    pub fn named_rows(&self) {
        let manifest = fs::read_to_string(self.manifest()).unwrap();
        self.put("rava.toml", &format!("{manifest}[build]\nschema=1\nfeatures=['compact']\n[[build.configurations]]\nname='plain'\ntarget='{}'\nprofile='development'\nfeatures=[]\n[[build.configurations]]\nname='compact'\ntarget='{}'\nprofile='development'\nfeatures=['compact']\n", rava_stdlib::TARGET, rava_stdlib::TARGET));
    }
    pub fn dependency(&self) {
        fs::create_dir(self.root.join("child")).unwrap();
        self.put("child/rava.toml", &format!("{HEADER}[package]\nname='child'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n"));
        self.put(
            "child/library.rava",
            "domain Library\npublic def answer() ret Int =\n  return 7\n",
        );
        let manifest = fs::read_to_string(self.manifest()).unwrap();
        self.put(
            "rava.toml",
            &format!("{manifest}[dependencies.Child]\npath='child/rava.toml'\n"),
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn rava_tooling_uri(path: &Path) -> String {
    url::Url::from_file_path(path).unwrap().to_string()
}
fn write_json(path: &Path, value: &Value) {
    fs::write(
        path,
        rava_source::canonical::encode(value, 16 * 1024 * 1024).unwrap(),
    )
    .unwrap();
}
