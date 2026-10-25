use super::*;
use rava_compiler::{
    metadata::{self as facts, View},
    standard::StandardContext,
};
use rava_source::{
    SourceLimit, SourceStore,
    identity::{InlineType, SymbolKind},
};
use serde_json::Value;
use std::sync::Arc;

type Mutation = Box<dyn Fn(&mut Value)>;

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("metadata.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn checked(source: Arc<SourceSnapshot>, view: View) -> facts::CheckedMetadata {
    facts::checked_source(
        source,
        &StandardContext::from_root("/absent/unused-standard"),
        view,
    )
    .unwrap()
}
fn symbol<'a>(document: &'a Value, name: &[&str]) -> &'a Value {
    document["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| {
            s["key"]["module"]["origin"] == "standalone"
                && s["key"]["name"] == serde_json::json!(name)
        })
        .unwrap()
}

#[test]
fn metadata_checked_library_without_entry_has_exact_generic_nested_and_alias_rows() {
    let input = source(
        "domain Library\n## @rava 1\n## A retained alias.\npublic alias Count to Int\npublic type PairBox with any Z, A has\n  second of A\n  and first of Z\npublic type Chain with any T is either\n  End\n  or Link with Pair of T and (Chain of (T))\npublic def keep with any Z, A(from item of PairBox of (Z, A)) ret PairBox of (Z, A) =\n  return item\n",
    );
    let facts = checked(input.clone(), View::Public);
    let export = export::assemble(&facts, View::Public).unwrap();
    let document = export.document();
    assert_eq!(
        symbol(document, &["Count"])["documentation"]["markdown"],
        "A retained alias.\n"
    );
    let pair = symbol(document, &["PairBox"]);
    let fields = pair["layout"]["fields"].as_array().unwrap();
    assert_eq!(fields[0]["name"], "second");
    assert_eq!(fields[1]["name"], "first");
    let types = document["types"].as_array().unwrap();
    assert_eq!(
        types[fields[0]["type"].as_u64().unwrap() as usize]["form"]["ordinal"],
        1
    );
    assert_eq!(
        types[fields[1]["type"].as_u64().unwrap() as usize]["form"]["ordinal"],
        0
    );
    assert_eq!(
        symbol(document, &["Chain"])["layout"]["cases"][0]["payload"],
        Value::Null
    );
    assert_eq!(
        symbol(document, &["PairBox", "first"])["key"]["kind"],
        "field"
    );
    let field_span = export
        .sources
        .resolve(&symbol(document, &["PairBox", "first"])["declaration"])
        .unwrap();
    assert!(input.slice(field_span).unwrap().contains("first"));
    let signature = document["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["symbol"]["key"]["name"] == serde_json::json!(["keep"]))
        .unwrap();
    assert_eq!(signature["signature"]["parameters"][0]["label"], "from");
    assert_eq!(signature["signature"]["parameters"][0]["binding"], "item");
    assert_eq!(signature["signature"]["generics"][0]["name"], "Z");
    assert_eq!(signature["signature"]["generics"][1]["name"], "A");
}

#[test]
fn metadata_public_view_opaque_private_closure_and_local_tests_share_snapshot() {
    let input = source(
        "domain Library\n## @rava 1\n## Secret prose.\ntype Hidden has\n  password of String\npublic def keep(value of Hidden) ret Hidden =\n  return value\n## @rava 1\n## @test\ndef works() ret Bool =\n  return true\n",
    );
    let local = export::assemble(&checked(input.clone(), View::Local), View::Local).unwrap();
    let public = export::assemble(&checked(input, View::Public), View::Public).unwrap();
    assert_eq!(local.snapshot(), public.snapshot());
    assert_ne!(local.digest(), public.digest());
    assert_eq!(local.tests().len(), 1);
    assert!(public.tests().is_empty());
    assert_eq!(public.document()["tests"], Value::Null);
    assert!(!String::from_utf8_lossy(public.canonical_bytes()).contains("password"));
    assert!(!String::from_utf8_lossy(public.canonical_bytes()).contains("Secret prose"));
    let hidden = public.document()["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["form"]["declaration"]["name"] == serde_json::json!(["Hidden"]))
        .unwrap();
    assert_eq!(hidden["form"]["opaque"], true);
}

#[test]
fn metadata_core_operations_and_type_reference_closure_use_checked_catalog_identity() {
    let facts = checked(
        source("public def answer() ret Int =\n  return 42\n"),
        View::Public,
    );
    let export = export::assemble(&facts, View::Public).unwrap();
    let document = export.document();
    let symbols = document["symbols"].as_array().unwrap();
    for ty in document["types"].as_array().unwrap() {
        let form = &ty["form"];
        if form["kind"] == "named" && form["declaration"]["module"]["origin"] == "core" {
            assert!(
                symbols.iter().any(|s| s["key"] == form["declaration"]),
                "missing {}",
                form["declaration"]
            );
        }
    }
    assert!(
        facts
            .declarations
            .iter()
            .any(|d| d.key.kind == SymbolKind::Record && d.key.name == ["TaskEvent"])
    );
    assert!(
        facts
            .declarations
            .iter()
            .any(|d| d.key.kind == SymbolKind::Builtin && d.key.name == ["List"])
    );
    for operation in rava_compiler::catalog::PRIMITIVES {
        let row = facts
            .declarations
            .iter()
            .find(|d| d.key.kind == SymbolKind::Function && d.key.name == [operation.name])
            .unwrap();
        assert!(row.signature.is_some());
        assert!(matches!(row.ty, InlineType::Function { .. }));
        assert_eq!(
            row.availability == facts::Availability::Available,
            operation.available
        );
    }
}

#[test]
fn metadata_canonical_export_is_independent_of_checked_discovery_order() {
    let mut facts = checked(
        source("public def answer() ret Int =\n  return 42\n"),
        View::Local,
    );
    let first = export::assemble(&facts, View::Local).unwrap();
    facts.declarations.reverse();
    facts.sources.reverse();
    facts.inputs.modules.reverse();
    let second = export::assemble(&facts, View::Local).unwrap();
    assert_eq!(first.canonical_bytes(), second.canonical_bytes());
    assert_eq!(first.digest(), second.digest());
}

#[test]
fn metadata_reader_rejects_unknown_duplicate_stale_and_broken_records() {
    let facts = checked(
        source("## @rava 1\n## A public operation.\npublic def answer() ret Int =\n  return 42\n"),
        View::Public,
    );
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    assert_eq!(
        reader::read(export.canonical_bytes(), &export.sources).unwrap(),
        *export.document()
    );
    let changes: Vec<Mutation> = vec![
        Box::new(|v| v["version"] = 2.into()),
        Box::new(|v| v["extra"] = true.into()),
        Box::new(|v| v["inputs"]["toolchain"]["extra"] = true.into()),
        Box::new(|v| v["symbols"][0]["extra"] = true.into()),
        Box::new(|v| v["symbols"][0]["visibility"] = "private".into()),
        Box::new(|v| v["symbols"][0]["type"] = 999999.into()),
        Box::new(|v| v["types"][0]["id"] = 1.into()),
        Box::new(|v| v["sources"][0]["digest"] = "a".repeat(64).into()),
        Box::new(|v| v["sources"][0]["byte_length"] = 1.into()),
        Box::new(|v| v["operations"][0]["symbol"]["snapshot"] = "a".repeat(64).into()),
    ];
    for mutate in changes {
        let mut value = export.document().clone();
        mutate(&mut value);
        assert!(reader::validate(&value, &export.sources).is_err());
    }
    let mut duplicate = String::from_utf8(export.canonical_bytes().to_vec()).unwrap();
    duplicate = duplicate.replacen(
        "\"schema\":\"rava.tooling\"",
        "\"schema\":\"rava.tooling\",\"schema\":\"rava.tooling\"",
        1,
    );
    assert_eq!(
        reader::read(duplicate.as_bytes(), &export.sources),
        Err(reader::ReadError::Encoding)
    );
    assert_eq!(
        reader::read(export.canonical_bytes(), &export::SourceMap::default()),
        Err(reader::ReadError::Source)
    );
}

#[test]
fn metadata_admitted_standard_arguments_alias_and_string_authorship_survive_public_export() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let root = std::env::temp_dir().join(format!(
        "rava-metadata-payload-{}-{}",
        std::process::id(),
        source("").file().number()
    ));
    let payload = Payload(root);
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let input = source(
        "domain App\nimport Rava.Arguments as Args\nimport Rava.String as Strings\nimport Rava.Codec as Codecs\nimport Rava.Json as Jsons\npublic def keep(arguments of Args.Arguments) ret Args.Arguments =\n  return arguments\n",
    );
    let package =
        rava_compiler::package::Package::standalone_with_context(input, &context).unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let encoded = String::from_utf8_lossy(export.canonical_bytes());
    assert!(!encoded.contains("KernelArguments"));
    let local = export::assemble(
        &facts::checked_package(&package, View::Local).unwrap(),
        View::Local,
    )
    .unwrap();
    assert!(!String::from_utf8_lossy(local.canonical_bytes()).contains("KernelArguments"));
    assert!(
        local.document()["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["key"]["module"]["origin"] != "standard" || s["visibility"] == "public")
    );
    let argument = export.document()["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["form"]["declaration"]["name"] == serde_json::json!(["Arguments"]))
        .unwrap();
    assert_eq!(argument["form"]["declaration"]["kind"], "alias");
    assert_eq!(argument["form"]["opaque"], true);
    let strings = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.String")
        .collect::<Vec<_>>();
    assert_eq!(strings.len(), 46);
    assert!(strings.iter().all(|o| o["completeness"] == "complete"));
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    // The four imported modules and Json's Mathematics dependency.
    assert_eq!(results.len(), 114);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
    assert_eq!(
        export
            .examples()
            .iter()
            .filter(|e| e.owner.module
                == rava_source::identity::ModuleIdentity::Standard {
                    bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                    domain: "Rava.String".into()
                })
            .count(),
        46
    );
}

#[test]
fn metadata_public_assembly_rejects_local_visibility_facts() {
    let facts = checked(
        source(
            "type Hidden has\n  password of String\npublic def keep(value of Hidden) ret Hidden =\n  return value\n",
        ),
        View::Local,
    );
    let diagnostic = export::assemble(&facts, View::Public)
        .unwrap_err()
        .remove(0);
    assert_eq!(
        diagnostic.explanation.unwrap().reason,
        Reason::MetadataReference
    );
}

#[test]
fn metadata_reader_binds_test_result_parameters_and_effects_to_the_operation() {
    let input =
        source("## @rava 1\n## @test\ndef works(clock of Clock) ret Bool =\n  return true\n");
    let exported = export::assemble(&checked(input, View::Local), View::Local).unwrap();
    let changes: Vec<Mutation> = vec![
        Box::new(|v| v["tests"][0]["result"] = "assessment".into()),
        Box::new(|v| v["tests"][0]["parameters"][0]["label"] = "other".into()),
        Box::new(|v| {
            v["tests"][0]["parameters"][0]["capability_type"] = v["symbols"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["key"]["name"] == serde_json::json!(["Bool"]))
                .unwrap()["type"]
                .clone()
        }),
        Box::new(|v| v["tests"][0]["effects"] = serde_json::json!(["Clock"])),
    ];
    for mutate in changes {
        let mut changed = exported.document().clone();
        mutate(&mut changed);
        assert_eq!(
            reader::validate(&changed, &exported.sources),
            Err(reader::ReadError::Reference)
        );
    }
}
#[test]
fn metadata_invalid_test_entry_uses_the_registered_test_reason() {
    let facts = checked(
        source("## @rava 1\n## @test\ndef value() ret Int =\n  return 42\n"),
        View::Local,
    );
    let diagnostic = export::assemble(&facts, View::Local).unwrap_err().remove(0);
    assert_eq!(diagnostic.code, "E_TEST");
    let explanation = diagnostic.explanation.unwrap();
    assert_eq!(explanation.reason, Reason::TestEntry);
    explanation.validate().unwrap();
}

#[test]
fn metadata_public_validated_private_rule_retains_only_checked_identity() {
    let facts = checked(
        source(
            "domain Rules\n## @rava 1\n## Private rule prose.\nrule positive for Int =\n  it > 0\npublic def verify(value of Int) ret Outcome of Validated of Int by positive because RuleViolation of (Int) =\n  return value must satisfy positive\n",
        ),
        View::Public,
    );
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let doc = export.document();
    assert!(!String::from_utf8_lossy(export.canonical_bytes()).contains("Private rule prose"));
    assert!(
        !doc["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["key"]["kind"] == "rule")
    );
    let form = &doc["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["form"]["kind"] == "validated")
        .unwrap()["form"];
    assert_eq!(form["rule"]["name"], serde_json::json!(["positive"]));
    assert!(rava_source::identity::valid_digest(
        form["fingerprint"].as_str().unwrap()
    ));
}

#[test]
fn metadata_reader_checks_graph_cycles_signature_layout_and_completeness() {
    let facts = checked(
        source(
            "public type Item has\n  value of Int\npublic def answer() ret Int =\n  return 42\n",
        ),
        View::Public,
    );
    let export = export::assemble(&facts, View::Public).unwrap();
    let mutations: Vec<Mutation> = vec![
        Box::new(|v| v["operations"][0]["completeness"] = "complete".into()),
        Box::new(|v| v["operations"][0]["signature"]["result"] = 999999.into()),
        Box::new(|v| {
            let rows = v["types"].as_array_mut().unwrap();
            let index = rows
                .iter()
                .position(|r| r["form"]["kind"] == "function")
                .unwrap();
            rows[index]["form"]["result"] = index.into();
        }),
        Box::new(|v| {
            let rows = v["symbols"].as_array_mut().unwrap();
            let item = rows
                .iter_mut()
                .find(|r| r["key"]["name"] == serde_json::json!(["Item"]))
                .unwrap();
            item["layout"]["fields"][0]["name"] = "forged".into();
        }),
        Box::new(|v| {
            let rows = v["operations"].as_array_mut().unwrap();
            let op = rows
                .iter_mut()
                .find(|r| !r["signature"]["parameters"].as_array().unwrap().is_empty())
                .unwrap();
            op["signature"]["parameters"][0]["label"] = "forged".into();
        }),
        Box::new(|v| {
            v["sources"] = serde_json::json!([]);
        }),
    ];
    for mutate in mutations {
        let mut doc = export.document().clone();
        mutate(&mut doc);
        assert!(reader::validate(&doc, &export.sources).is_err());
    }
    // Preserve the complete graph while permuting every TypeId. Only the
    // canonical normalized-expression ordering becomes invalid.
    fn reverse_ids(value: &mut Value, count: u64) {
        match value {
            Value::Array(values) => values.iter_mut().for_each(|v| reverse_ids(v, count)),
            Value::Object(fields) => {
                for (name, value) in fields.iter_mut() {
                    if matches!(name.as_str(), "id" | "type" | "result" | "value")
                        && let Some(id) = value.as_u64()
                    {
                        *value = (count - 1 - id).into();
                    } else if name == "arguments"
                        && value
                            .as_array()
                            .is_some_and(|values| values.iter().all(Value::is_u64))
                    {
                        for id in value.as_array_mut().unwrap() {
                            *id = (count - 1 - id.as_u64().unwrap()).into();
                        }
                    } else {
                        reverse_ids(value, count);
                    }
                }
            }
            _ => {}
        }
    }
    let mut permuted = export.document().clone();
    let count = permuted["types"].as_array().unwrap().len() as u64;
    reverse_ids(&mut permuted, count);
    permuted["types"].as_array_mut().unwrap().reverse();
    assert_eq!(
        reader::validate(&permuted, &export.sources),
        Err(reader::ReadError::Reference)
    );
}

#[test]
fn metadata_examples_check_immutable_public_graph_and_map_multiline_diagnostics() {
    use rava_compiler::package::Package;
    use std::{collections::BTreeMap, fs};
    struct Project(std::path::PathBuf);
    impl Drop for Project {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let root = Project(std::env::temp_dir().join(format!(
        "rava-metadata-examples-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    fs::create_dir(&root.0).unwrap();
    let input = "domain Library\n## @rava 1\n## Public number.\n## @example public-import check\n## ```rava\n## domain PublicExample\n## import Library as L\n## def main() ret Int =\n##   return call L.answer()\n## ```\n## @example private-import check\n## ```rava\n## domain PrivateExample\n## import Library as L\n## def main() ret Int =\n##   return call L.hidden()\n## ```\n## @example never-executed check\n## ```rava\n## domain DivergingExample\n## def main() ret Int =\n##   return call main()\n## ```\n## @example assertion test\n## ```rava\n## domain AssertionExample\n## def main() ret Bool =\n##   return true\n## ```\n## @example wrong-result test\n## ```rava\n## domain WrongExample\n## def main() ret Int =\n##   return 1\n## ```\n## @example illustrative illustrative\n## ```rava\n## this is illustrative prose\n## ```\npublic def answer() ret Int =\n  return 42\ndef hidden() ret Int =\n  return 7\n";
    fs::write(root.0.join("rava.toml"), "[project]\nname = \"examples\"\nlanguage = \"0.0.1\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n[grants]\n[modules]\nLibrary = \"Library.rava\"\n").unwrap();
    fs::write(root.0.join("Library.rava"), input).unwrap();
    let package = Package::load_with_context(
        &root.0.join("rava.toml"),
        &StandardContext::from_root("/unused-standard"),
    )
    .unwrap();
    let before = serde_json::to_vec(&package.capture()).unwrap();
    let export = export::assemble(
        &facts::checked_package(&package, View::Public).unwrap(),
        View::Public,
    )
    .unwrap();
    // Later pathname changes cannot replace the already captured graph.
    fs::write(root.0.join("Library.rava"), "broken source").unwrap();
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    let statuses: BTreeMap<_, _> = results.iter().map(|r| (r.id.as_str(), r.status)).collect();
    assert_eq!(statuses["public-import"], export::ExampleStatus::Checked);
    assert_eq!(statuses["private-import"], export::ExampleStatus::Failed);
    assert_eq!(statuses["never-executed"], export::ExampleStatus::Checked);
    assert_eq!(statuses["assertion"], export::ExampleStatus::Checked);
    assert_eq!(statuses["wrong-result"], export::ExampleStatus::Failed);
    assert_eq!(
        statuses["illustrative"],
        export::ExampleStatus::Illustrative
    );
    let private = results.iter().find(|r| r.id == "private-import").unwrap();
    assert!(
        private
            .diagnostics
            .iter()
            .flat_map(|d| &d.labels)
            .any(|label| {
                export.sources.sources().any(|s| {
                    s.snapshot
                        .slice(label.span)
                        .is_ok_and(|text| text.contains("hidden"))
                })
            })
    );
    let example = export
        .examples()
        .iter()
        .find(|e| e.example.id == "public-import")
        .unwrap();
    let at = example
        .generated
        .span(0..example.generated.text().len())
        .unwrap();
    let mapped = export.map_example_diagnostic(
        example,
        Diagnostic::at("E_TEST", "Example", "multiline", at),
    );
    assert_eq!(mapped.labels.len(), example.example.segments.len());
    assert!(
        mapped
            .labels
            .iter()
            .all(|l| l.span.file() == example.original.file())
    );
    assert_eq!(serde_json::to_vec(&package.capture()).unwrap(), before);
    assert_eq!(
        fs::read_to_string(root.0.join("Library.rava")).unwrap(),
        "broken source"
    );
    assert!(!root.0.join("rava.lock").exists());
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
}

fn named_contract<'a>(document: &'a Value, name: &str) -> &'a Value {
    &document["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["form"]["declaration"]["module"]["origin"] == "standalone"
                && row["form"]["declaration"]["name"] == serde_json::json!([name])
        })
        .unwrap()["contract"]
}

#[test]
fn metadata_concepts_public_and_owner_views_preserve_identity_and_filter_layout_closure() {
    let input = source(
        "domain Models\ntype HiddenDetail has\n  password of String\npublic type Account has\n  name of String\n  and private secret of HiddenDetail\npublic closed type Day has\n  ordinal of Int\n  supports order using function day key\ndef day key(from day of Day) ret Int =\n  return day.ordinal\npublic alias Date to Day\n",
    );
    let local_facts = checked(input.clone(), View::Local);
    assert_eq!(local_facts.key_associations.len(), 1);
    let association = &local_facts.key_associations[0];
    assert_eq!(association.function.name, ["day key"]);
    assert!(
        input
            .slice(association.association_span)
            .unwrap()
            .contains("supports order")
    );
    let local = export::assemble(&local_facts, View::Local).unwrap();
    let public_facts = checked(input, View::Public);
    assert!(public_facts.key_associations.is_empty());
    let public = export::assemble(&public_facts, View::Public).unwrap();
    assert_eq!(local.snapshot(), public.snapshot());
    assert_eq!(public.document()["version"], 3);
    assert_eq!(
        public.document()["inputs"]["identity_profile"],
        "project-v1"
    );
    assert_eq!(public.document()["inputs"]["package_graph"], Value::Null);
    let text = String::from_utf8_lossy(public.canonical_bytes());
    for hidden in ["HiddenDetail", "password", "secret", "day key"] {
        assert!(!text.contains(&format!("\"{hidden}\"")), "{hidden}");
    }
    assert_eq!(
        symbol(public.document(), &["Account"])["layout"]["fields"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        named_contract(public.document(), "Account")["layout_visibility"],
        "partial"
    );
    assert_eq!(
        named_contract(public.document(), "Account")["construction"],
        "owner"
    );
    assert_eq!(
        named_contract(public.document(), "Day")["comparison"]["mode"],
        "ordered_key"
    );
    assert_eq!(
        named_contract(public.document(), "Day")["comparison"]["order"]["state"],
        "yes"
    );
    assert_eq!(
        named_contract(public.document(), "Day")["layout_visibility"],
        "hidden"
    );
    assert_eq!(
        symbol(public.document(), &["Date"])["type"],
        symbol(public.document(), &["Day"])["type"]
    );
    assert_eq!(
        symbol(local.document(), &["Day"])["layout"]["fields"][0]["access"],
        "owner"
    );
    assert_eq!(
        symbol(local.document(), &["Day", "ordinal"])["visibility"],
        "private"
    );
    assert_eq!(
        named_contract(local.document(), "Day")["layout_visibility"],
        "complete"
    );
    reader::validate(local.document(), &local.sources).unwrap();
    reader::validate(public.document(), &public.sources).unwrap();
}

#[test]
fn metadata_concepts_generic_prerequisites_keep_exact_nested_argument_and_hidden_storage() {
    let input = source(
        "public closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int =\n  return 0\npublic def nested with any T(value of Box of (List of T)) ret Box of (List of T) =\n  return value\npublic type Callback has\n  private body of Function () ret (Int) requires []\npublic closed type Plain has\n  value of Int\npublic alias Concrete to Box of (Int)\n",
    );
    let metadata = checked(input, View::Public);
    let export = export::assemble(&metadata, View::Public).unwrap();
    let document = export.document();
    let types = document["types"].as_array().unwrap();
    let nested = types
        .iter()
        .find(|row| {
            row["form"]["declaration"]["name"] == serde_json::json!(["Box"])
                && row["form"]["arguments"].as_array().is_some_and(|a| {
                    a.first().is_some_and(|id| {
                        types[id.as_u64().unwrap() as usize]["form"]["declaration"]["name"]
                            == serde_json::json!(["List"])
                    })
                })
        })
        .unwrap();
    assert_eq!(
        nested["contract"]["comparison"]["equality"],
        serde_json::json!({"state":"dependent","arguments":[{"ordinal":0,"property":"comparison_safe"}],"value_dependent":false})
    );
    assert_eq!(
        named_contract(document, "Callback")["comparison"]["equality"]["state"],
        "no"
    );
    assert_eq!(
        named_contract(document, "Callback")["safety"]["comparison_safe"]["state"],
        "no"
    );
    assert_eq!(
        named_contract(document, "Callback")["safety"]["transferable"],
        serde_json::json!({"state":"dependent","arguments":[],"value_dependent":true})
    );
    assert_eq!(
        named_contract(document, "Plain")["comparison"]["equality"]["state"],
        "no"
    );
    assert_eq!(
        named_contract(document, "Plain")["safety"]["comparison_safe"]["state"],
        "yes"
    );
    let concrete = &types[symbol(document, &["Concrete"])["type"].as_u64().unwrap() as usize];
    assert_eq!(
        concrete["contract"]["comparison"]["equality"]["state"],
        "yes"
    );
    reader::validate(document, &export.sources).unwrap();
}

#[test]
fn metadata_concepts_schema_one_is_explicit_and_rejects_extended_models() {
    let plain = checked(
        source("public type Item has\n  value of Int\n"),
        View::Public,
    );
    let old = export::assemble_version(&plain, View::Public, 1).unwrap();
    assert_eq!(old.document()["version"], 1);
    assert!(old.document()["inputs"].get("identity_profile").is_none());
    assert!(
        old.document()["types"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("contract").is_none())
    );
    assert!(
        symbol(old.document(), &["Item"])["layout"]["fields"][0]
            .get("access")
            .is_none()
    );
    reader::validate(old.document(), &old.sources).unwrap();
    for text in [
        "public closed type Item has\n  value of Int\n",
        "public type Item has\n  private value of Int\n",
    ] {
        let facts = checked(source(text), View::Public);
        for version in [1, 2] {
            let errors = export::assemble_version(&facts, View::Public, version).unwrap_err();
            let explanation = errors[0].explanation.as_ref().unwrap();
            assert_eq!(explanation.reason, Reason::MetadataVersion);
            explanation.validate().unwrap();
            assert!(errors[0].labels.iter().all(|label| {
                facts.sources.iter().any(|source| {
                    source.snapshot.file() == label.span.file()
                        && source.snapshot.revision() == label.span.revision()
                })
            }));
        }
        export::assemble(&facts, View::Public).unwrap();
    }
}

#[test]
fn metadata_concepts_reader_checks_contract_shape_eligibility_and_profile() {
    let facts = checked(
        source("public type Box with any T has\n  value of T\n"),
        View::Public,
    );
    let export = export::assemble(&facts, View::Public).unwrap();
    let id = symbol(export.document(), &["Box"])["type"]
        .as_u64()
        .unwrap() as usize;
    let changes: Vec<Mutation> = vec![
        Box::new(|v| v["inputs"]["identity_profile"] = "resolved-v2".into()),
        Box::new(|v| v["inputs"]["package_graph"] = serde_json::json!({})),
        Box::new(move |v| {
            v["types"][id].as_object_mut().unwrap().remove("contract");
        }),
        Box::new(move |v| v["types"][id]["contract"]["extra"] = true.into()),
        Box::new(move |v| v["types"][id]["contract"]["layout_visibility"] = "hidden".into()),
        Box::new(move |v| {
            v["types"][id]["contract"]["safety"]["copyable"] =
                serde_json::json!({"state":"dependent","arguments":[],"value_dependent":false})
        }),
        Box::new(move |v| {
            v["types"][id]["contract"]["safety"]["copyable"] =
                serde_json::json!({"state":"dependent","arguments":[],"value_dependent":true})
        }),
        Box::new(
            move |v| v["types"][id]["contract"]["comparison"]["equality"] = serde_json::json!({"state":"dependent","arguments":[{"ordinal":1,"property":"equality"}],"value_dependent":false}),
        ),
        Box::new(
            move |v| v["types"][id]["contract"]["comparison"]["equality"] = serde_json::json!({"state":"dependent","arguments":[{"ordinal":0,"property":"equality"},{"ordinal":0,"property":"equality"}],"value_dependent":false}),
        ),
    ];
    for mutate in changes {
        let mut document = export.document().clone();
        mutate(&mut document);
        assert!(reader::validate(&document, &export.sources).is_err());
    }
}

#[test]
fn metadata_concepts_explicit_key_bounds_and_phantom_arguments_use_owner_ordinals() {
    let input = source(
        "public closed type Keyed with any A, B has\n  stored of A\n  supports equality using function key\ndef key with any Y, X(from value of Keyed of (X, Y)) ret Int where Y supports equality =\n  return 0\npublic closed type Hidden has\n  value of Int\npublic alias Unavailable to Keyed of (Int, Hidden)\npublic alias CallbackStorage to Keyed of (Function () ret (Int) requires [], Int)\n",
    );
    let facts = checked(input, View::Public);
    let export = export::assemble(&facts, View::Public).unwrap();
    let document = export.document();
    let types = document["types"].as_array().unwrap();
    let template =
        &types[symbol(document, &["Keyed"])["type"].as_u64().unwrap() as usize]["contract"];
    assert_eq!(
        template["comparison"]["equality"],
        serde_json::json!({"state":"dependent","arguments":[{"ordinal":0,"property":"comparison_safe"},{"ordinal":1,"property":"equality"}],"value_dependent":false})
    );
    assert_eq!(
        template["safety"]["copyable"],
        serde_json::json!({"state":"dependent","arguments":[{"ordinal":0,"property":"copyable"}],"value_dependent":false})
    );
    for alias in ["Unavailable", "CallbackStorage"] {
        let contract =
            &types[symbol(document, &[alias])["type"].as_u64().unwrap() as usize]["contract"];
        assert_eq!(contract["comparison"]["equality"]["state"], "no");
    }
    reader::validate(document, &export.sources).unwrap();
    let local = checked(
        source(
            "public closed type Keyed with any A, B has\n  stored of A\n  supports equality using function key\ndef key with any Y, X(from value of Keyed of (X, Y)) ret Int where Y supports equality =\n  return 0\n",
        ),
        View::Local,
    );
    assert_eq!(local.key_associations[0].substitution, [1, 0]);
}

#[test]
fn metadata_concepts_hidden_nominal_alias_retains_canonical_guarantees_only() {
    let facts = checked(
        source(
            "type Secret has\n  password of Int\npublic alias Token to Secret\npublic def same(left of Secret, right of Secret) ret Bool =\n  return left is right\n",
        ),
        View::Public,
    );
    let export = export::assemble(&facts, View::Public).unwrap();
    let doc = export.document();
    assert!(!String::from_utf8_lossy(export.canonical_bytes()).contains("password"));
    assert!(
        !doc["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["key"]["name"] == serde_json::json!(["Secret"]))
    );
    let contract = named_contract(doc, "Secret");
    assert_eq!(contract["representation"], "ordinary");
    assert_eq!(contract["construction"], "owner");
    assert_eq!(contract["layout_visibility"], "hidden");
    assert_eq!(contract["comparison"]["equality"]["state"], "yes");
    reader::validate(doc, &export.sources).unwrap();
}

#[test]
fn metadata_assembly_missing_named_contract_preserves_structured_reference_failure() {
    let mut facts = checked(
        source("public type Item has\n  value of Int\n"),
        View::Public,
    );
    facts.named_contracts.clear();
    let errors = export::assemble(&facts, View::Public).unwrap_err();
    assert_eq!(errors.len(), 1);
    let error = &errors[0];
    assert_eq!(
        &*error.message,
        "A named type is missing its checked contract."
    );
    let explanation = error.explanation.as_ref().unwrap();
    assert_eq!(explanation.reason, Reason::MetadataReference);
    explanation.validate().unwrap();
    assert_eq!(
        error.labels[0].span.file(),
        facts.sources[0].snapshot.file()
    );
    assert_eq!(
        error.labels[0].span.revision(),
        facts.sources[0].snapshot.revision()
    );
}

#[test]
fn metadata_equivalent_sources_keep_explicit_physical_navigation() {
    let input = source("domain Library\r\n## 🌱\r\npublic alias Count to Int\r\n");
    let facts = checked(input.clone(), View::Public);
    let mut export = export::assemble(&facts, View::Public).unwrap();
    let canonical = export.canonical_bytes().to_vec();
    let declaration = symbol(export.document(), &["Count"])["declaration"].clone();
    let key = declaration["source"].as_str().unwrap().to_owned();
    let mut store = SourceStore::default();
    let other = store
        .add(
            "copies/library.rava",
            input.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    export.sources.bind_equivalent(&key, other.clone()).unwrap();
    let span = export
        .sources
        .resolve_at(&declaration, (other.file(), other.revision()))
        .unwrap();
    assert_eq!(span.file(), other.file());
    assert_eq!(
        input
            .slice(export.sources.resolve(&declaration).unwrap())
            .unwrap(),
        other.slice(span).unwrap()
    );
    assert_eq!(export.sources.span(span), Some(declaration.clone()));
    assert_eq!(export.sources.sources().count(), facts.sources.len());
    assert_eq!(
        export.sources.physical_sources().count(),
        facts.sources.len() + 1
    );
    assert_eq!(export.canonical_bytes(), canonical);
    let changed = store
        .revise(other.file(), b"domain Changed\n", SourceLimit::default())
        .unwrap();
    assert!(
        export
            .sources
            .bind_equivalent(&key, changed.clone())
            .is_err()
    );
    assert!(
        export
            .sources
            .resolve_at(&declaration, (changed.file(), changed.revision()))
            .is_none()
    );
    let mut bad_range = declaration;
    bad_range["start"] = (input.text().find('🌱').unwrap() + 1).into();
    assert!(
        export
            .sources
            .resolve_at(&bad_range, (other.file(), other.revision()))
            .is_none()
    );
}

#[test]
fn resolved_standalone_export_uses_explicit_profile_and_null_graph() {
    let input = source(
        "domain Profile\npublic type Box with any T has\n  item of T\npublic def keep with any T(from box of Box of (T)) ret Box of (T) =\n  return box\n",
    );
    let mut facts = checked(input, View::Public);
    let legacy = export::assemble(&facts, View::Public).unwrap();
    facts.identity = facts::MetadataIdentity::ResolvedV2(None);
    let resolved = export::assemble(&facts, View::Public).unwrap();
    assert_eq!(
        resolved.document()["inputs"]["identity_profile"],
        "resolved-v2"
    );
    assert!(resolved.document()["inputs"]["package_graph"].is_null());
    assert_eq!(
        reader::read(resolved.canonical_bytes(), &resolved.sources).unwrap(),
        *resolved.document()
    );
    assert_ne!(resolved.snapshot(), legacy.snapshot());
    for field in ["sources", "types", "symbols"] {
        assert_eq!(resolved.document()[field], legacy.document()[field]);
    }
    assert!(export::assemble_version(&facts, View::Public, 1).is_err());
    facts.identity = facts::MetadataIdentity::ProjectV1;
    assert_eq!(
        export::assemble(&facts, View::Public)
            .unwrap()
            .canonical_bytes(),
        legacy.canonical_bytes()
    );
}

#[test]
fn resolved_standalone_export_rejects_unbound_local_owners() {
    let mut facts = checked(
        source("public def main() ret Int =\n  return 1\n"),
        View::Public,
    );
    facts.identity = facts::MetadataIdentity::ResolvedV2(None);
    facts.inputs.modules[0].module = rava_source::identity::ModuleIdentity::Local {
        instance: "a".repeat(64),
        domain: "Application".into(),
    };
    assert!(export::assemble(&facts, View::Public).is_err());
}

#[test]
fn tooling_exports_share_the_compiler_canonical_inputs_and_snapshot() {
    let mut facts = checked(
        source("domain Library\npublic def answer() ret Int =\n  return 42\n"),
        View::Local,
    );
    for version in [1, 3] {
        let shared = facts::canonical_inputs(&facts, version).unwrap();
        let export = export::assemble_version(&facts, View::Local, version).unwrap();
        assert_eq!(&export.document()["inputs"], shared.document());
        assert_eq!(export.snapshot(), shared.snapshot());
    }
    facts.identity = facts::MetadataIdentity::ResolvedV2(None);
    let shared = facts::canonical_inputs(&facts, 3).unwrap();
    let export = export::assemble_version(&facts, View::Local, 3).unwrap();
    assert_eq!(&export.document()["inputs"], shared.document());
    assert_eq!(export.snapshot(), shared.snapshot());
}

#[test]
fn admitted_export_preserves_bytes_and_receipts_across_exact_shared_peaks() {
    let input = source(
        "domain Library\n## @rava 1\n## A name with Unicode: café 😀.\n## @test\ndef works() ret Bool =\n  return true\n",
    );
    let facts = checked(input.clone(), View::Local);
    let ordinary = export::assemble(&facts, View::Local).unwrap();
    let bounded = export::assemble_with_retained(&facts, View::Local, 0).unwrap();
    assert_eq!(
        bounded.export().canonical_bytes(),
        ordinary.canonical_bytes()
    );
    let receipt = bounded.metadata_bytes();
    assert!(receipt > ordinary.canonical_bytes().len());
    let mut low = 0;
    let mut high = retention::MAXIMUM;
    while low < high {
        let middle = low + (high - low) / 2;
        if export::assemble_with_retained(&facts, View::Local, retention::MAXIMUM - middle).is_ok()
        {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(receipt < low);
    let exact =
        export::assemble_with_retained(&facts, View::Local, retention::MAXIMUM - low).unwrap();
    assert_eq!(exact.metadata_bytes(), receipt);
    assert_eq!(exact.export().canonical_bytes(), ordinary.canonical_bytes());
    let failure = export::assemble_with_retained(&facts, View::Local, retention::MAXIMUM - low + 1)
        .err()
        .unwrap();
    assert_eq!(failure[0].code, "E_LIMIT");
    assert_eq!(
        failure[0].labels.first().map(|label| label.span),
        Some(input.span(0..0).unwrap())
    );
    let (retained, retained_bytes) = exact.into_parts();
    assert_eq!(retained_bytes, receipt);
    assert_eq!(retained.tests().len(), 1);
}

#[test]
fn admitted_export_rejects_retained_expansion_and_counts_caller_spare_capacity() {
    let input = source("public def label(from text of String) ret String =\n  return text\n");
    let facts = checked(input, View::Public);
    assert!(export::assemble_with_retained(&facts, View::Public, retention::MAXIMUM).is_err());
    let admitted = export::assemble_with_retained(&facts, View::Public, 0).unwrap();
    reader::validate(admitted.export().document(), &admitted.export().sources).unwrap();
    let mut spare = facts;
    spare.sources[0].comments.reserve_exact(100);
    // Checked record spare capacities are part of the caller's retained receipt;
    // the assembler borrows those vectors and does not duplicate them.
    let again =
        export::assemble_with_retained(&spare, View::Public, 100 * std::mem::size_of::<Span>())
            .unwrap();
    assert_eq!(
        admitted.export().canonical_bytes(),
        again.export().canonical_bytes()
    );
}

#[test]
fn retained_export_preserves_pre_change_schema_one_and_three_canonical_bytes() {
    // Captured from the committed exporter; a change to the Core declaration
    // inventory, which the export lists in full, needs a new capture. Freeze
    // build identity separately so source-registration updates leave the wire
    // fixture stable.
    fn current_catalog_fixture(bytes: &[u8]) -> Vec<u8> {
        fn replace_catalog(value: &mut Value, old: &str) {
            match value {
                Value::Object(fields) => {
                    if let Some(catalog) = fields.get_mut("catalog_digest") {
                        assert_eq!(catalog.as_str(), Some(old));
                        *catalog = rava_stdlib::CORE_CATALOG_DIGEST.into();
                    }
                    for value in fields.values_mut() {
                        replace_catalog(value, old);
                    }
                }
                Value::Array(values) => {
                    for value in values {
                        replace_catalog(value, old);
                    }
                }
                _ => {}
            }
        }
        fn replace_snapshot(value: &mut Value, old: &str, current: &str) {
            match value {
                Value::Object(fields) => {
                    if let Some(snapshot) = fields.get_mut("snapshot") {
                        assert_eq!(snapshot.as_str(), Some(old));
                        *snapshot = current.into();
                    }
                    for value in fields.values_mut() {
                        replace_snapshot(value, old, current);
                    }
                }
                Value::Array(values) => {
                    for value in values {
                        replace_snapshot(value, old, current);
                    }
                }
                _ => {}
            }
        }
        let mut fixture: Value = serde_json::from_slice(bytes).unwrap();
        let old_catalog = fixture["inputs"]["toolchain"]["catalog_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        let old_snapshot = fixture["snapshot"].as_str().unwrap().to_owned();
        assert_eq!(
            facts::digest(&canonical_json(&fixture["inputs"], MAX_EXPORT_BYTES).unwrap()),
            old_snapshot
        );
        // Core source edits change the build catalog's identity. Retain every
        // historical wire field, adapting only that identity and its input hash.
        replace_catalog(&mut fixture, &old_catalog);
        let snapshot =
            facts::digest(&canonical_json(&fixture["inputs"], MAX_EXPORT_BYTES).unwrap());
        replace_snapshot(&mut fixture, &old_snapshot, &snapshot);
        canonical_json(&fixture, MAX_EXPORT_BYTES).unwrap()
    }
    let mut facts = checked(
        source(include_str!(
            "../../../../fixtures/package-metadata/retained-export.rava"
        )),
        View::Local,
    );
    facts.inputs.toolchain.version = "retention-fixture".into();
    facts.inputs.toolchain.compiler_digest = "c".repeat(64);
    // The configuration digest covers the release version, which the fixture
    // predates; it is frozen with the rest of the build identity.
    let historical: Value = serde_json::from_slice(include_bytes!(
        "../../../../fixtures/package-metadata/retained-export-v1.json"
    ))
    .unwrap();
    facts.inputs.configuration_digest = historical["inputs"]["configuration_digest"]
        .as_str()
        .unwrap()
        .into();
    let one = current_catalog_fixture(include_bytes!(
        "../../../../fixtures/package-metadata/retained-export-v1.json"
    ));
    let three = current_catalog_fixture(include_bytes!(
        "../../../../fixtures/package-metadata/retained-export-v3.json"
    ));
    assert_eq!(
        export::assemble_version(&facts, View::Local, 1)
            .unwrap()
            .canonical_bytes(),
        one
    );
    assert_eq!(
        export::assemble_version(&facts, View::Local, 3)
            .unwrap()
            .canonical_bytes(),
        three
    );
    assert_eq!(
        export::assemble_with_retained(&facts, View::Local, 0)
            .unwrap()
            .export()
            .canonical_bytes(),
        three
    );
}

#[test]
fn list_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-list-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.List as Lists\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.List")
        .collect();
    assert_eq!(operations.len(), 15);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert_eq!(results.len(), 15);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn numeric_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-numeric-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Mathematics as Math\nimport Rava.Statistics as Stats\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| {
            o["symbol"]["key"]["module"]["domain"] == "Rava.Mathematics"
                || o["symbol"]["key"]["module"]["domain"] == "Rava.Statistics"
        })
        .collect();
    assert_eq!(operations.len(), 54);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert_eq!(results.len(), 69);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn binary_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-binary-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Binary as Binary\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Binary")
        .collect();
    assert_eq!(operations.len(), 8);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert_eq!(results.len(), 8);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn pattern_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-pattern-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Pattern as Patterns\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Pattern")
        .collect();
    assert_eq!(operations.len(), 14);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert_eq!(results.len(), 60); // Fourteen Pattern and forty-six String examples.
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn protocol_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-protocol-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Url as Urls\nimport Rava.Http as Http\nimport Rava.Bytes as Bytes\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| {
            o["symbol"]["key"]["module"]["domain"] == "Rava.Url"
                || o["symbol"]["key"]["module"]["domain"] == "Rava.Http"
        })
        .collect();
    assert_eq!(operations.len(), 35);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert_eq!(results.len(), 92); // URL, HTTP, String and Bytes examples.
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn csv_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-csv-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Csv as Csv\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Csv")
        .collect();
    assert_eq!(operations.len(), 3);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert!(results.len() >= 3);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn toml_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-toml-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context = StandardContext::from_root(&payload.0);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Toml as Tomls\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Toml")
        .collect();
    assert_eq!(operations.len(), 3);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert!(results.len() >= 3);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn files_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-files-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context =
        StandardContext::from_root(&payload.0).with_profile(rava_core::LanguageProfile::V0_2);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Files as Files\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Files")
        .collect();
    assert_eq!(operations.len(), 35);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert!(results.len() >= 30);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn console_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-console-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context =
        StandardContext::from_root(&payload.0).with_profile(rava_core::LanguageProfile::V0_2);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Console as Terminal\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Console")
        .collect();
    assert_eq!(operations.len(), 20);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert!(results.len() >= 10);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}

#[test]
fn time_documentation_preserves_public_contracts_and_checks_every_example() {
    struct Payload(std::path::PathBuf);
    impl Drop for Payload {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let payload = Payload(std::env::temp_dir().join(format!(
        "rava-time-docs-{}-{}",
        std::process::id(),
        source("").file().number()
    )));
    rava_stdlib::write_payload(&payload.0).unwrap();
    let context =
        StandardContext::from_root(&payload.0).with_profile(rava_core::LanguageProfile::V0_2);
    let package = rava_compiler::package::Package::standalone_with_context(
        source("import Rava.Time as Times\ndef main() ret Int =\n  return 0\n"),
        &context,
    )
    .unwrap();
    let facts = facts::checked_package(&package, View::Public).unwrap();
    let export = export::assemble(&facts, View::Public).unwrap();
    reader::validate(export.document(), &export.sources).unwrap();
    let operations: Vec<_> = export.document()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["symbol"]["key"]["module"]["domain"] == "Rava.Time")
        .collect();
    assert_eq!(operations.len(), 24);
    assert!(
        operations.iter().all(|o| o["completeness"] == "complete"),
        "{operations:?}"
    );
    for row in export.document()["symbols"].as_array().unwrap() {
        assert!(
            ![
                serde_json::json!(["Chunking"]),
                serde_json::json!(["Pairing"])
            ]
            .contains(&row["key"]["name"])
        );
    }
    let results = export.check_examples(&mut examples::PackageExamples::new(&package));
    assert!(results.len() >= 24);
    for result in results {
        assert_eq!(
            result.status,
            export::ExampleStatus::Checked,
            "{}: {:?}",
            result.id,
            result.diagnostics
        );
    }
}
