//! Independent full-package scenarios for canonical ownership and interfaces.
use crate::{
    package::{Package, local},
    standard::StandardContext,
};
use rava_source::{identity::ModuleIdentity, package_identity::Digest};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const PROJECT: &str = "[project]\nname='resolved scenarios'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-resolved-scenarios-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn put(&self, name: &str, source: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    fn library(&self, directory: &str, domain: &str, source: &str) {
        self.put(&format!("{directory}/rava.toml"), &format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['{domain}']\n[modules]\n'{domain}'='main.rava'\n"));
        self.put(&format!("{directory}/main.rava"), source);
    }
    fn app(&self, dependencies: &[(&str, &str)], source: &str) {
        let mut manifest = format!("{PROJECT}[modules]\nApp='main.rava'\n");
        for (alias, directory) in dependencies {
            manifest.push_str(&format!(
                "[dependencies.{alias}]\npath='../{directory}/rava.toml'\n"
            ));
        }
        self.put("app/rava.toml", &manifest);
        self.put("app/main.rava", source);
    }
    fn load(&self) -> Package {
        let discovery = Arc::new(local::capture(&self.0.join("app/rava.toml")).unwrap());
        let context = local::LocalIdentityContext::new(
            rava_stdlib::LANGUAGE_PROFILE,
            Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap();
        let identities = local::identify_local(&discovery, &context).unwrap();
        Package::from_local_capture(
            discovery,
            identities,
            &StandardContext::from_root("/absent-resolved-scenarios-standard"),
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run(package: &Package) -> String {
    let program = package
        .compile(None)
        .unwrap_or_else(|errors| panic!("{errors:?}"));
    rava_reference::execute(&program, Default::default())
        .unwrap()
        .output
}
fn owner(package: &Package, directory: &str) -> ModuleIdentity {
    package
        .resolved_sources()
        .unwrap()
        .sources()
        .iter()
        .find(|s| {
            s.snapshot()
                .name()
                .ends_with(&format!("/{directory}/main.rava"))
        })
        .unwrap()
        .module()
        .clone()
}
fn interface(package: &Package, directory: &str) -> Value {
    let program = package
        .compile(None)
        .unwrap_or_else(|errors| panic!("{errors:?}"));
    package.interfaces(&program).unwrap()[&owner(package, directory)].clone()
}
fn declaration<'a>(interface: &'a Value, name: &str) -> &'a Value {
    &interface["declarations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["identity"]["name"] == json!([name]))
        .unwrap()["shape"]
}
fn concept<'a>(interface: &'a Value, name: &str) -> &'a Value {
    interface["concepts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["declaration"]["name"] == json!([name]))
        .unwrap()
}

#[test]
fn same_domain_instances_keep_nominal_identity_and_original_error_source() {
    let fixture = Fixture::new();
    let library = |value| {
        format!(
            "domain Library\npublic type Token has\n  value of Int\npublic def make() ret Token =\n  return Token {{value: {value}}}\npublic def read(value of Token) ret Int =\n  return value.value\n"
        )
    };
    fixture.library("left", "Library", &library(13));
    fixture.library("right", "Library", &library(29));
    let good = "domain App\nimport Left.Library as L\nimport Right.Library as R\ndef main() ret Int =\n  return call L.read(value: call L.make()) plus call R.read(value: call R.make())\n";
    fixture.app(&[("Left", "left"), ("Right", "right")], good);
    let package = fixture.load();
    assert_eq!(run(&package), "42\n");
    assert_ne!(owner(&package, "left"), owner(&package, "right"));
    let program = package.compile(None).unwrap();
    let interfaces = package.interfaces(&program).unwrap();
    assert!(interfaces.contains_key(&owner(&package, "left")));
    assert!(interfaces.contains_key(&owner(&package, "right")));

    fixture.app(&[("Left", "left"), ("Right", "right")], "# café\r\ndomain App\r\nimport Left.Library as L\r\nimport Right.Library as R\r\ndef main() ret Int =\r\n  return call R.read(value: call L.make())\r\n");
    let rejected = fixture.load();
    let errors = rejected.compile(None).unwrap_err();
    assert!(errors.iter().any(|e| e.code == "E_TYPE"), "{errors:?}");
    let sources = rejected.resolved_sources().unwrap();
    assert!(errors.iter().flat_map(|e| &e.labels).any(|label| {
        sources.sources().iter().any(|s| {
            s.snapshot().name().ends_with("/app/main.rava")
                && s.snapshot().slice(label.span).is_ok()
        })
    }));
}

#[test]
fn equal_library_copies_share_one_semantic_instance_and_two_physical_sources() {
    let fixture = Fixture::new();
    let library = "domain Library\npublic def answer() ret Int =\n  return 21\n";
    fixture.library("left", "Library", library);
    fixture.library("right", "Library", library);
    fixture.app(&[("Left", "left"), ("Right", "right")], "domain App\nimport Left.Library as L\nimport Right.Library as R\ndef main() ret Int =\n  return call L.answer() plus call R.answer()\n");
    let package = fixture.load();
    assert_eq!(run(&package), "42\n");
    assert_eq!(owner(&package, "left"), owner(&package, "right"));
    let graph = package.resolved_sources().unwrap();
    assert_eq!(graph.sources().len(), 3);
    assert_eq!(graph.instances().instances().len(), 2);
    assert_eq!(package.modules.len(), 2);
    let program = package.compile(None).unwrap();
    assert_eq!(program.sources().len(), 3);
    for source in graph.sources() {
        assert!(program.sources().iter().any(|retained| {
            retained.file() == source.snapshot().file()
                && retained.revision() == source.snapshot().revision()
                && retained.text() == source.snapshot().text()
        }));
    }
    assert_eq!(package.interfaces(&program).unwrap().len(), 2);
}

#[test]
fn generic_parameters_shadow_nominals_in_reference_positions() {
    let fixture = Fixture::new();
    fixture.library("library", "Library", "domain Library\npublic type Item has\n  code of Int\npublic type Box with any Item has\n  value of Item\npublic def identity with any Item(value of Item) ret Item =\n  return value\n");
    fixture.app(&[("Lib", "library")], "domain App\nimport Lib.Library as L\ndef main() ret Int =\n  let box as L.Box of (Int) be L.Box {value: 42}\n  return call L.identity(value: box.value)\n");
    let package = fixture.load();
    assert_eq!(run(&package), "42\n");
    let interface = interface(&package, "library");
    assert_eq!(
        declaration(&interface, "Box")["fields"][0]["type"]["name"],
        "Item"
    );
    assert_eq!(
        declaration(&interface, "identity")["parameters"][0]["type"]["name"],
        "Item"
    );
    assert_eq!(
        declaration(&interface, "identity")["result"]["name"],
        "Item"
    );
    assert!(declaration(&interface, "Item")["identity"]["module"]["instance"].is_string());
}

#[test]
fn dependency_aliases_share_one_dependency_first_constant_initialization() {
    let fixture = Fixture::new();
    fixture.library(
        "library",
        "Library",
        "domain Library\nlet base be 40\nlet amount be base plus 2\npublic def answer() ret Int =\n  return amount\n",
    );
    fixture.app(
        &[("Left", "library"), ("Right", "library")],
        "domain App\nimport Left.Library as Left\nimport Right.Library as Right\nlet total be call Left.answer() plus call Right.answer()\ndef main() ret Int =\n  return total\n",
    );
    let package = fixture.load();
    let program = package.compile(None).unwrap();
    let initializers = program
        .functions()
        .iter()
        .enumerate()
        .filter(|(_, function)| function.name.starts_with("$init:"))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    assert_eq!(initializers.len(), 3);
    for initializer in initializers {
        let calls = program
            .functions()
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .filter(|instruction| {
                matches!(&instruction.operation, rava_core::Operation::Call { function, .. }
                    if function.0 == initializer)
            })
            .count();
        assert_eq!(calls, 1);
    }
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "84\n"
    );
}

#[test]
fn private_comparison_layout_is_reachable_and_closed_fields_remain_owned() {
    let fixture = Fixture::new();
    fixture.library("library", "Library", "domain Library\ntype HiddenKey has\n  ordinal of Int\npublic closed type Token has\n  code of Int\n  supports equality using function key\ndef key(from token of Token) ret HiddenKey =\n  return HiddenKey {ordinal: token.code}\npublic def make() ret Token =\n  return Token {code: 42}\n");
    fixture.app(&[("Lib", "library")], "domain App\nimport Lib.Library as L\ndef main() ret Bool =\n  return call L.make() is call L.make()\n");
    let package = fixture.load();
    assert_eq!(run(&package), "true\n");
    let interface = interface(&package, "library");
    assert!(
        interface["reachable_layouts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["identity"]["name"] == json!(["HiddenKey"]))
    );
    assert_eq!(concept(&interface, "HiddenKey")["construction"], "owner");
    assert_eq!(
        concept(&interface, "Token")["members"]["fields"][0]["access"],
        "owner"
    );
    assert_eq!(
        concept(&interface, "Token")["comparison"]["function"]["name"],
        json!(["key"])
    );
    fixture.app(&[("Lib", "library")], "domain App\nimport Lib.Library as L\ndef main() ret Int =\n  let token be call L.make()\n  return token.code\n");
    assert!(fixture.load().compile(None).is_err());
}

#[test]
fn unrelated_dependency_ordinals_preserve_rule_fingerprint_and_interface() {
    let fixture = Fixture::new();
    fixture.library("library", "Library", "domain Library\npublic type Token has\n  value of Int\ndef value positive(value of Token) ret Bool =\n  return value.value > 0\npublic rule valid token for Token =\n  call value positive(value: it)\npublic def sample() ret Bool =\n  return Token {value: 1} satisfies valid token\n");
    let app =
        "domain App\nimport Lib.Library as L\ndef main() ret Bool =\n  return call L.sample()\n";
    fixture.app(&[("Lib", "library")], app);
    let first = fixture.load();
    let first_program = first.compile(None).unwrap();
    let library_owner = owner(&first, "library");
    // A predicate-only rule has no runtime validation-evidence instance. Its
    // published fingerprint still belongs to the complete checked interface.
    assert!(first_program.rules().is_empty());
    let rule_key = rava_source::identity::SymbolKey {
        module: library_owner.clone(),
        kind: rava_source::identity::SymbolKind::Rule,
        name: vec!["valid token".into()],
    };
    let first_interface = first.interfaces(&first_program).unwrap()[&library_owner].clone();
    let first_fingerprint = declaration(&first_interface, "valid token")["fingerprint"]
        .as_str()
        .unwrap();
    assert_eq!(first_fingerprint.len(), 64);
    let (_, first_calls) = first.linked_with_standard(true, None).unwrap();
    let first_spelling = first_calls
        .linked_symbols
        .as_ref()
        .unwrap()
        .spelling(&rule_key)
        .unwrap();

    fixture.library("noise", "Aardvark", "domain Aardvark\npublic rule positive for Int =\n  it > 0\npublic def zero() ret Int =\n  return 0\n");
    fixture.app(&[("Lib", "library"), ("Noise", "noise")], app);
    let second = fixture.load();
    assert_eq!(owner(&second, "library"), library_owner);
    let second_program = second.compile(None).unwrap();
    let second_interface = second.interfaces(&second_program).unwrap()[&library_owner].clone();
    let second_fingerprint = declaration(&second_interface, "valid token")["fingerprint"]
        .as_str()
        .unwrap();
    let (_, second_calls) = second.linked_with_standard(true, None).unwrap();
    let second_spelling = second_calls
        .linked_symbols
        .as_ref()
        .unwrap()
        .spelling(&rule_key)
        .unwrap();
    assert_ne!(
        first_spelling, second_spelling,
        "fixture must move private linker ordinals"
    );
    assert_eq!(first_fingerprint, second_fingerprint);
    assert_eq!(first_interface, second_interface);
    assert!(!first_interface.to_string().contains("$rava_link$"));
    assert_eq!(run(&second), "true\n");
}

#[test]
fn narrative_sentence_rule_uses_the_original_noun_inside_a_dependency() {
    let fixture = Fixture::new();
    let library = format!(
        "domain Library\n{}\npublic def answer() ret Bool =\n  return call main()\n",
        include_str!("../../../../../../examples/native/narrative-team.rava")
    );
    fixture.library("library", "Library", &library);
    fixture.app(
        &[("Lib", "library")],
        "domain App\nimport Lib.Library as L\ndef main() ret Bool =\n  return call L.answer()\n",
    );
    assert_eq!(run(&fixture.load()), "true\n");
}

#[test]
fn local_callable_shadowing_and_authored_link_like_bindings_remain_distinct() {
    let fixture = Fixture::new();
    fixture.app(&[], "domain App\ndef answer() ret Int =\n  return 1\ndef global() ret Int =\n  return 2\ndef main() ret Int =\n  let answer be function() ret Int =\n    return 40\n  let __rava_link_0000000000000000 be 99\n  return call answer() plus call global()\n");
    assert_eq!(run(&fixture.load()), "42\n");
}

#[path = "presentation_scenarios.rs"]
mod presentation_scenarios;

#[test]
fn linked_variants_retain_nominal_identity_after_core_name_normalization() {
    let fixture = Fixture::new();
    fixture.library("library", "Library", "domain Library\npublic type Choice is either\n  Selected with Int\n  or Missing\npublic def make() ret Choice =\n  return Choice.Selected with 42\n");
    fixture.app(&[("Lib", "library")], "domain App\nimport Lib.Library as L\ndef main() ret Int =\n  return when call L.make()\n    is L.Choice.Selected with number then\n      yield number\n    is L.Choice.Missing then\n      yield 0\n");
    let package = fixture.load();
    assert_eq!(run(&package), "42\n");
    let program = package.compile(None).unwrap();
    assert!(
        program
            .variants()
            .iter()
            .all(|variant| rava_core::valid_qualified_type_name(&variant.name))
    );
}

#[test]
fn exported_dotted_dependency_domain_resolves_and_executes_as_one_direct_export() {
    let fixture = Fixture::new();
    fixture.library(
        "library",
        "Commerce.Money",
        "domain Commerce.Money\npublic def answer() ret Int =\n  return 42\n",
    );
    fixture.app(
        &[("Prices", "library")],
        "domain App\nimport Prices.Commerce.Money as Money\ndef main() ret Int =\n  return call Money.answer()\n",
    );
    let package = fixture.load();
    let graph = package.resolved_sources().unwrap();
    let library = owner(&package, "library");
    assert!(matches!(&library, ModuleIdentity::Local { domain, .. } if domain == "Commerce.Money"));
    assert_eq!(graph.imports().len(), 1);
    assert_eq!(graph.imports()[0].target(), &library);
    assert_eq!(
        graph.discovery().nodes()[1]
            .manifest()
            .package
            .as_ref()
            .unwrap()
            .exports,
        ["Commerce.Money"]
    );
    assert_eq!(run(&package), "42\n");
}

#[test]
fn unused_dependency_effect_error_fails_the_complete_graph_at_its_original_source() {
    let fixture = Fixture::new();
    let pure = "# café 🌱\r\ndomain Library\r\nlet value be call effect()\r\ndef effect() ret Int =\r\n  return 42\r\npublic def answer() ret Int =\r\n  return value\r\n";
    fixture.library("library", "Library", pure);
    fixture.app(
        &[("Lib", "library")],
        "domain App\ndef main() ret Int =\n  return 0\n",
    );
    assert_eq!(run(&fixture.load()), "0\n");
    let effectful = pure.replace(
        "def effect() ret Int =",
        "def effect() ret Int requires [Console] =",
    );
    fixture.library("library", "Library", &effectful);
    let package = fixture.load();
    let graph = package.resolved_sources().unwrap();
    assert!(graph.imports().is_empty());
    let original = graph
        .sources()
        .iter()
        .find(|source| source.snapshot().name().ends_with("/library/main.rava"))
        .unwrap();
    assert_eq!(original.module(), &owner(&package, "library"));
    assert_eq!(original.snapshot().text(), effectful);
    let errors = package.compile(None).unwrap_err();
    let error = errors
        .iter()
        .find(|error| error.code == "E_EFFECT")
        .unwrap_or_else(|| panic!("{errors:#?}"));
    let primary = error.labels.iter().find(|label| label.primary).unwrap();
    assert_eq!(primary.span.file(), original.snapshot().file());
    assert_eq!(primary.span.revision(), original.snapshot().revision());
    assert_eq!(
        original.snapshot().slice(primary.span).unwrap(),
        "call effect()"
    );
    assert!(error.labels.iter().any(|label| {
        !label.primary
            && original
                .snapshot()
                .slice(label.span)
                .is_ok_and(|text| text.contains("Console"))
    }));
    for label in &error.labels {
        assert!(
            graph
                .sources()
                .iter()
                .any(|source| source.snapshot().slice(label.span).is_ok())
        );
    }
}
