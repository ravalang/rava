//! Pointer spelling, exact integers and resolved standard-module identity.
use rava_compiler::standard::StandardContext;
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-json-pointer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        rava_stdlib::write_payload(&root).unwrap();
        Self(root)
    }
    fn compile(
        &self,
        text: &str,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add("pointers.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.0).with_profile(rava_core::LanguageProfile::V0_3),
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn invalid_literal_pointers_name_the_original_argument() {
    let f = Fixture::new();
    for (operation, ty) in [
        ("node at", "DataNode"),
        ("string at", "String"),
        ("number at", "Number"),
        ("integer at", "Int"),
        ("boolean at", "Bool"),
    ] {
        for pointer in ["name", "#", "/~", "/~2", "/~~10", "/~0~x"] {
            let literal = format!("\"{pointer}\"");
            let source = format!(
                "import Rava.Json as Documents\r\ndef main() ret Option of {ty} =\r\n  return call Documents.{operation}(pointer: {literal}, in: json\"\"\"{{}}\"\"\")\r\n"
            );
            let error = f.compile(&source).unwrap_err();
            let diagnostic = error
                .diagnostics
                .iter()
                .find(|d| d.code == "E_FORMAT")
                .unwrap_or_else(|| panic!("{source}\n{:?}", error.diagnostics));
            let primary = diagnostic.labels.iter().find(|l| l.primary).unwrap();
            assert_eq!(&source[primary.span.range()], literal);
            assert!(diagnostic.message.contains("JSON Pointer"));
        }
    }
}

#[test]
fn similarly_named_user_function_keeps_its_string_contract() {
    let f = Fixture::new();
    let source = "def node at(pointer of String, in document of Json) ret String =\n  return pointer\ndef main() ret String =\n  return call node at(pointer: \"not a pointer\", in: json\"\"\"{}\"\"\")\n";
    let program = f.compile(source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "not a pointer\n"
    );
}

#[test]
fn a_user_module_aliased_as_jsons_keeps_its_string_contract() {
    let f = Fixture::new();
    fs::write(f.0.join("rava.toml"), "[project]\nname = 'pointer-alias'\nlanguage = '0.0.3'\nunicode = '16.0.0'\nmarkdown = 'commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp = 'app.rava'\nHelpers = 'helpers.rava'\n").unwrap();
    fs::write(f.0.join("helpers.rava"), "domain Helpers\npublic def node at(pointer of String, in document of Json) ret String =\n  return pointer\n").unwrap();
    fs::write(f.0.join("app.rava"), "domain App\nimport Helpers as Jsons\ndef main() ret String =\n  return call Jsons.node at(pointer: \"arbitrary~text\", in: json\"\"\"{}\"\"\")\n").unwrap();
    let program = rava_compiler::package::Package::load(&f.0.join("rava.toml"))
        .unwrap()
        .compile(None)
        .unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "arbitrary~text\n"
    );
}
