//! Independent resource-operation schema checks, including malformed descriptors.
use rava_core::resources::{OPERATIONS, Schema, validate_operation, validate_shape};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Node {
    name: &'static str,
    role: u8,
    fields: Option<Vec<(String, u32)>>,
    cases: Option<Vec<(String, Option<u32>)>>,
}
#[derive(Clone)]
struct Fixture(BTreeMap<u32, Node>);
impl Schema for Fixture {
    fn name(&self, kind: u32) -> String {
        self.0.get(&kind).map_or("Unknown", |n| n.name).into()
    }
    fn role(&self, kind: u32) -> u8 {
        self.0.get(&kind).map_or(0, |n| n.role)
    }
    fn fields(&self, kind: u32) -> Option<Vec<(String, u32)>> {
        self.0.get(&kind).and_then(|n| n.fields.clone())
    }
    fn cases(&self, kind: u32) -> Option<Vec<(String, Option<u32>)>> {
        self.0.get(&kind).and_then(|n| n.cases.clone())
    }
}
impl Fixture {
    fn record(&mut self, k: u32, name: &'static str, role: u8, fields: &[(&str, u32)]) {
        self.0.insert(
            k,
            Node {
                name,
                role,
                fields: Some(fields.iter().map(|(n, k)| (n.to_string(), *k)).collect()),
                cases: None,
            },
        );
    }
    fn variant(&mut self, k: u32, name: &'static str, role: u8, cases: &[(&str, Option<u32>)]) {
        self.0.insert(
            k,
            Node {
                name,
                role,
                fields: None,
                cases: Some(cases.iter().map(|(n, k)| (n.to_string(), *k)).collect()),
            },
        );
    }
    fn new() -> Self {
        let mut s = Self(BTreeMap::new());
        for (k, name) in [
            (0, "Int"),
            (1, "Bool"),
            (2, "Unit"),
            (3, "Number"),
            (4, "String"),
        ] {
            s.0.insert(
                k,
                Node {
                    name,
                    role: 0,
                    fields: None,
                    cases: None,
                },
            );
        }
        s.record(5, "Duration", 33, &[("_storage", 0)]);
        s.record(6, "Instant", 33, &[("_storage", 0)]);
        s.record(7, "State", 33, &[("_storage", 0)]);
        s.record(
            8,
            "Cell of (Int)",
            33,
            &[("_task", 0), ("_grant", 0), ("_value", 0)],
        );
        s.record(
            9,
            "Cell of (String)",
            33,
            &[("_task", 0), ("_grant", 0), ("_value", 4)],
        );
        s.variant(
            10,
            "StreamIssue",
            35,
            &[("Closed", None), ("Interrupted", None), ("Denied", None)],
        );
        s.variant(
            11,
            "Option of StreamIssue",
            1,
            &[("Present", Some(10)), ("Absent", None)],
        );
        s.variant(12, "List of Int", 4, &[("Empty", None), ("Cons", Some(13))]);
        s.record(
            13,
            "Pair of (Int) and (List of Int)",
            3,
            &[("left", 0), ("right", 12)],
        );
        s.record(
            14,
            "Stream of (Int,StreamIssue)",
            33,
            &[
                ("_task", 0),
                ("_items", 12),
                ("_closed", 1),
                ("_grant", 0),
                ("_failure", 11),
            ],
        );
        s.variant(
            15,
            "Option of Int",
            1,
            &[("Present", Some(0)), ("Absent", None)],
        );
        s.variant(
            16,
            "Outcome of Option of Int",
            2,
            &[("Perfect", Some(15)), ("Imperfect", Some(10))],
        );
        s.variant(17, "CloseIssue", 35, &[("Failed", None)]);
        s.variant(
            18,
            "Outcome of Unit",
            2,
            &[("Perfect", Some(2)), ("Imperfect", Some(17))],
        );
        s
    }
}

#[test]
fn all_operation_arities_are_checked_before_operands() {
    let schema = Fixture::new();
    for op in OPERATIONS {
        assert!(
            validate_operation(&schema, op.code, &[], u32::MAX).is_err(),
            "{}",
            op.name
        );
        assert!(
            validate_operation(&schema, op.code, &vec![0; op.parameters.len() + 1], 0).is_err(),
            "{}",
            op.name
        );
    }
}

#[test]
fn unknown_codes_reject_without_dispatch() {
    let schema = Fixture::new();
    for code in [0, 1, 32, 63, 64, 127, 255, 65535, u32::MAX] {
        if OPERATIONS.iter().any(|op| op.code == code) {
            continue;
        }
        assert!(validate_operation(&schema, code, &[0, 0], 0).is_err());
    }
}

#[test]
fn private_storage_layouts_have_exact_names_types_and_roles() {
    let schema = Fixture::new();
    for kind in [5, 6, 7, 8, 9, 14] {
        assert!(validate_shape(&schema, kind).is_ok(), "kind {kind}");
    }
    for role in 0..=35 {
        if role == 33 {
            continue;
        }
        let mut changed = schema.clone();
        changed.0.get_mut(&6).unwrap().role = role;
        assert!(validate_shape(&changed, 6).is_err(), "role {role}");
    }
    let mut changed = schema.clone();
    changed.0.get_mut(&6).unwrap().fields.as_mut().unwrap()[0].0 = "storage".into();
    assert!(validate_shape(&changed, 6).is_err());
    for wrong in [1, 2, 3, 4, 5, 6, 7, u32::MAX] {
        let mut changed = schema.clone();
        changed.0.get_mut(&6).unwrap().fields.as_mut().unwrap()[0].1 = wrong;
        assert!(validate_shape(&changed, 6).is_err(), "storage kind {wrong}");
    }
}

#[test]
fn cell_generic_type_is_consistent_across_each_operation() {
    let s = Fixture::new();
    assert!(validate_operation(&s, 52, &[0, 7], 8).is_ok());
    assert!(validate_operation(&s, 52, &[4, 7], 9).is_ok());
    assert!(validate_operation(&s, 52, &[0, 7], 9).is_err());
    assert!(validate_operation(&s, 52, &[4, 7], 8).is_err());
    assert!(validate_operation(&s, 53, &[8], 0).is_ok());
    assert!(validate_operation(&s, 53, &[8], 4).is_err());
    assert!(validate_operation(&s, 54, &[8, 0], 2).is_ok());
    assert!(validate_operation(&s, 54, &[8, 4], 2).is_err());
}

#[test]
fn stream_pull_and_close_preserve_payload_and_reason() {
    let s = Fixture::new();
    assert!(validate_operation(&s, 60, &[14], 16).is_ok());
    assert!(validate_operation(&s, 61, &[14], 18).is_ok());
    assert!(validate_operation(&s, 60, &[14], 18).is_err());
    assert!(validate_operation(&s, 61, &[14], 16).is_err());
    let mut changed = s.clone();
    changed.0.get_mut(&16).unwrap().cases.as_mut().unwrap()[1].1 = Some(17);
    assert!(validate_operation(&changed, 60, &[14], 16).is_err());
}

#[test]
fn malformed_nested_list_shape_returns_error_without_panicking() {
    let mut s = Fixture::new();
    s.0.get_mut(&13).unwrap().fields = Some(vec![]);
    let result = std::panic::catch_unwind(|| validate_operation(&s, 60, &[14], 16));
    assert!(result.is_ok(), "malformed schema caused a panic");
    assert!(result.unwrap().is_err());
}

#[test]
fn missing_and_wrong_nested_schema_references_are_rejected() {
    for missing in [10, 11, 12, 13, 15] {
        let mut s = Fixture::new();
        s.0.remove(&missing);
        let result = std::panic::catch_unwind(|| validate_operation(&s, 60, &[14], 16));
        assert!(result.is_ok(), "missing kind {missing} caused a panic");
        assert!(result.unwrap().is_err(), "missing kind {missing}");
    }
}

#[test]
fn checked_pattern_parser_rejects_malformed_and_deep_input() {
    use rava_core::resources::Pattern;
    for text in [
        "",
        "List<",
        "List<>",
        "List<Int>>",
        "Pair<Int,>",
        "Int>",
        "Pair<Int,,String>",
    ] {
        assert!(Pattern::try_parse(text).is_err(), "{text}");
    }
    assert!(Pattern::try_parse(&format!("{}Int{}", "List<".repeat(130), ">".repeat(130))).is_err());
    assert!(Pattern::try_parse("Outcome<List<Int>,String>").is_ok());
}
#[test]
fn reusable_and_task_transfer_graph_checks_are_transitive() {
    let mut s = Fixture::new();
    s.record(20, "Boxed", 0, &[("owner", 14)]);
    assert!(rava_core::resources::contains_affine(&s, 20).unwrap());
    assert!(!rava_core::resources::transferable(&s, 20).unwrap());
    s.record(21, "BoxedCell", 0, &[("cell", 8)]);
    assert!(!rava_core::resources::transferable(&s, 21).unwrap());
    assert!(rava_core::resources::transferable(&s, 7).unwrap());
    s.record(
        22,
        "Cell of (Stream)",
        33,
        &[("_task", 0), ("_grant", 0), ("_value", 20)],
    );
    assert!(validate_shape(&s, 22).is_err());
    s.record(23, "PretendInt", 0, &[("value", 0)]);
    s.0.get_mut(&23).unwrap().name = "Int";
    s.0.get_mut(&8).unwrap().fields.as_mut().unwrap()[0].1 = 23;
    assert!(validate_shape(&s, 8).is_err());
}
