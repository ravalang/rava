use super::*;
use crate::package_identity::document::Document;
use serde_json::{Value, json};

fn data() -> Value {
    json!({"schema":"rava.tool-data-inventory","version":1,"target":"aarch64-apple-darwin","role":"sysroot",
        "files":[{"path":"lib/libA.1.tbd","length":1,"digest":"a".repeat(64),"executable":false},
                 {"path":"lib/libAB.tbd","length":1,"digest":"b".repeat(64),"executable":false}],
        "aliases":[{"path":"lib/libA.tbd","target":"lib/libA.1.tbd","kind":"file"},
                   {"path":"oldlib","target":"lib","kind":"directory"}],
        "searches":[{"directory":"lib","query":{"library":"A"},"candidates":["lib/libA.1.tbd","lib/libA.tbd"]}]})
}
fn parse(value: &Value, maximum: usize) -> Result<ToolData, ConfigurationError> {
    let bytes = crate::canonical::encode(value, MAX_INVENTORY_BYTES).unwrap();
    let mut ledger = admission::Ledger::new("fixture metadata", maximum, MAX_INVENTORY_BYTES);
    let document = Document::parse_with_depth_limit(&bytes, &mut ledger, 64);
    let document = ledger.input(document, "document")?;
    parser::Parser {
        ledger: &mut ledger,
        file_count: &mut 0,
    }
    .tool_data(document.root())
}
#[test]
fn aliases_queries_and_exact_library_prefix_round_trip() {
    let input = data();
    let admitted = parse(&input, MAX_INVENTORY_BYTES).unwrap();
    assert_eq!(
        admitted.canonical_bytes(MAX_INVENTORY_BYTES).unwrap(),
        crate::canonical::encode(&input, MAX_INVENTORY_BYTES).unwrap()
    );
    assert!(super::super::namespace::input_file(
        &admitted,
        "lib/libA.tbd"
    ));
    assert!(super::super::namespace::directory(&admitted, "oldlib"));
    assert!(!super::super::namespace::directory(&admitted, "li"));
    assert!(!super::super::namespace::input_file(
        &admitted,
        "oldlib/libA.tbd"
    ));
}
#[test]
fn alias_canonical_membership_and_component_boundaries_are_checked() {
    for case in 0..7 {
        let mut value = data();
        match case {
            0 => value["aliases"][0]["target"] = "lib/libA.tbd".into(),
            1 => value["aliases"][0]["target"] = "lib/missing".into(),
            2 => value["aliases"][1]["target"] = "li".into(),
            3 => value["aliases"][1]["kind"] = "file".into(),
            4 => value["aliases"][0]["path"] = "lib/libA.1.tbd".into(),
            5 => value["aliases"][1]["target"] = "oldlib".into(),
            6 => value["aliases"][0]["target"] = "../libA.tbd".into(),
            _ => unreachable!(),
        }
        assert!(parse(&value, MAX_INVENTORY_BYTES).is_err(), "case {case}");
    }
}
#[test]
fn search_candidates_are_complete_direct_entries_of_the_declared_kind() {
    for case in 0..7 {
        let mut value = data();
        match case {
            0 => value["searches"][0]["candidates"] = json!([]),
            1 => value["searches"][0]["candidates"] = json!(["lib/libA.1.tbd", "lib/libAB.tbd"]),
            2 => {
                value["searches"][0]["candidates"] =
                    json!(["lib/libA.1.tbd", "lib/libA.tbd", "lib/libA.zz"])
            }
            3 => value["searches"][0]["query"] = json!({"file":"oldlib"}),
            4 => value["searches"][0]["directory"] = "li".into(),
            5 => value["searches"][0]["query"] = json!({"library":"../A"}),
            6 => value["searches"][0]["query"] = json!({"library":"A".repeat(256)}),
            _ => unreachable!(),
        }
        assert!(parse(&value, MAX_INVENTORY_BYTES).is_err(), "case {case}");
    }
}
#[test]
fn empty_search_namespace_and_framework_alias_have_explicit_records() {
    let mut value = data();
    value["role"] = "library".into();
    value["files"] = json!([]);
    value["aliases"] = json!([]);
    value["searches"][0]["candidates"] = json!([]);
    assert!(parse(&value, MAX_INVENTORY_BYTES).is_ok());
    value["searches"] = json!([]);
    assert!(parse(&value, MAX_INVENTORY_BYTES).is_err());
    let mut value = data();
    value["role"] = "framework".into();
    value["files"] = json!([{"path":"Canonical.framework/Versions/A/Canonical","length":1,"digest":"a".repeat(64),"executable":false}]);
    value["aliases"] =
        json!([{"path":"Alias.framework","target":"Canonical.framework","kind":"directory"}]);
    value["searches"] =
        json!([{"directory":"","query":{"framework":"Alias"},"candidates":["Alias.framework"]}]);
    assert!(parse(&value, MAX_INVENTORY_BYTES).is_ok());
}
#[test]
fn query_order_uses_canonical_escaping_and_admission_includes_records() {
    let mut value = data();
    value["searches"] = json!([
        {"directory":"lib","query":{"file":"é"},"candidates":[]},
        {"directory":"lib","query":{"file":"z"},"candidates":[]},
        {"directory":"lib","query":{"library":"A"},"candidates":["lib/libA.1.tbd","lib/libA.tbd"]}
    ]);
    assert!(parse(&value, MAX_INVENTORY_BYTES).is_ok());
    let (mut low, mut high) = (0, MAX_INVENTORY_BYTES);
    while low < high {
        let middle = low + (high - low) / 2;
        if parse(&value, middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(parse(&value, low).is_ok());
    assert!(parse(&value, low - 1).is_err());
    value["searches"].as_array_mut().unwrap().swap(0, 1);
    assert!(parse(&value, MAX_INVENTORY_BYTES).is_err());
}

#[test]
fn a_file_alias_cannot_be_an_ancestor_of_another_alias() {
    let mut value = data();
    value["aliases"] = json!([
        {"path":"a","target":"lib/libA.1.tbd","kind":"file"},
        {"path":"a/child","target":"lib/libAB.tbd","kind":"file"}
    ]);
    value["searches"] = json!([]);
    let error = parse(&value, MAX_INVENTORY_BYTES).unwrap_err();
    assert_eq!(error.field, "alias path");
}
