//! Independent malformed-schema checks for the public resource verifier boundary.
use rava_core::resources::{Schema, validate_operation};
use std::collections::BTreeMap;

#[derive(Default, Clone)]
struct Model {
    names: BTreeMap<u32, String>,
    roles: BTreeMap<u32, u8>,
    fields: BTreeMap<u32, Vec<(String, u32)>>,
    cases: BTreeMap<u32, Vec<(String, Option<u32>)>>,
}
impl Schema for Model {
    fn name(&self, kind: u32) -> String {
        self.names.get(&kind).cloned().unwrap_or_else(|| {
            match kind {
                0 => "Int",
                1 => "Bool",
                2 => "Unit",
                3 => "Number",
                4 => "String",
                _ => "unknown",
            }
            .into()
        })
    }
    fn role(&self, kind: u32) -> u8 {
        self.roles.get(&kind).copied().unwrap_or(0)
    }
    fn fields(&self, kind: u32) -> Option<Vec<(String, u32)>> {
        self.fields.get(&kind).cloned()
    }
    fn cases(&self, kind: u32) -> Option<Vec<(String, Option<u32>)>> {
        self.cases.get(&kind).cloned()
    }
}
impl Model {
    fn record(&mut self, k: u32, name: &str, role: u8, fields: &[(&str, u32)]) {
        self.names.insert(k, name.into());
        self.roles.insert(k, role);
        self.fields
            .insert(k, fields.iter().map(|(n, k)| (n.to_string(), *k)).collect());
    }
    fn variant(&mut self, k: u32, name: &str, role: u8, cases: &[(&str, Option<u32>)]) {
        self.names.insert(k, name.into());
        self.roles.insert(k, role);
        self.cases
            .insert(k, cases.iter().map(|(n, k)| (n.to_string(), *k)).collect());
    }
}
fn checked(
    model: &Model,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), rava_core::VerificationError> {
    match std::panic::catch_unwind(|| validate_operation(model, code, args, out)) {
        Ok(result) => result,
        Err(_) => {
            panic!("resource schema validation panicked: code={code}, args={args:?}, result={out}")
        }
    }
}
fn bytes_model() -> Model {
    let mut m = Model::default();
    m.record(100, "Bytes", 33, &[("_storage", 2)]);
    m
}
#[test]
fn utf8_operation_checks_exact_input_and_result_shapes() {
    let m = bytes_model();
    assert!(checked(&m, 33, &[4], 100).is_ok());
    for kind in [0, 1, 2, 3, 99, 100] {
        assert!(checked(&m, 33, &[kind], 100).is_err());
    }
    for kind in [0, 1, 2, 3, 4, 99] {
        assert!(checked(&m, 33, &[4], kind).is_err());
    }
    for n in [0, 2, 3, 64] {
        assert!(checked(&m, 33, &vec![4; n], 100).is_err());
    }
    for role in [0, 1, 2, 32, 34, 35, 255] {
        let mut malformed = m.clone();
        malformed.roles.insert(100, role);
        assert!(checked(&malformed, 33, &[4], 100).is_err());
    }
    for fields in [
        vec![],
        vec![("_storage".into(), 0)],
        vec![("renamed".into(), 4)],
        vec![("_storage".into(), 4), ("extra".into(), 4)],
    ] {
        let mut malformed = m.clone();
        malformed.fields.insert(100, fields);
        assert!(checked(&malformed, 33, &[4], 100).is_err());
    }
}
#[test]
fn empty_list_link_metadata_returns_error_instead_of_panicking() {
    let mut m = Model::default();
    m.variant(
        100,
        "List of Outcome",
        3,
        &[("Empty", None), ("More", Some(101))],
    );
    m.record(101, "Link", 0, &[]);
    assert!(checked(&m, 50, &[100], 999).is_err());
}
#[test]
fn incomplete_outcomes_and_pairs_are_rejected() {
    let mut m = Model::default();
    m.variant(
        100,
        "List of Outcome",
        3,
        &[("Empty", None), ("More", Some(101))],
    );
    m.record(101, "Link", 0, &[("head", 102), ("tail", 100)]);
    m.variant(102, "Outcome of Int because Int", 2, &[]);
    assert!(checked(&m, 50, &[100], 999).is_err());
    for cases in [
        vec![("Perfect".into(), Some(0))],
        vec![("Perfect".into(), None), ("Imperfect".into(), Some(0))],
    ] {
        m.cases.insert(102, cases);
        assert!(checked(&m, 50, &[100], 999).is_err());
    }
}
#[test]
fn forged_cell_fields_cannot_satisfy_the_read_signature() {
    let mut m = Model::default();
    m.record(
        100,
        "Cell of Int",
        33,
        &[("_task", 0), ("_grant", 0), ("_value", 0)],
    );
    assert!(checked(&m, 53, &[100], 0).is_ok());
    for bad in [1, 2, 3, 4, 99] {
        assert!(checked(&m, 53, &[100], bad).is_err());
        for field in [0, 1] {
            let mut n = m.clone();
            n.fields.get_mut(&100).unwrap()[field].1 = bad;
            assert!(checked(&n, 53, &[100], 0).is_err());
        }
    }
    for role in [0, 32, 34, 35, 255] {
        let mut n = m.clone();
        n.roles.insert(100, role);
        assert!(checked(&n, 53, &[100], 0).is_err());
    }
}
#[test]
fn missing_metadata_and_unknown_operation_ids_are_bounded_errors() {
    let empty = Model::default();
    for code in 0..96 {
        for arity in 0..5 {
            assert!(checked(&empty, code, &vec![0; arity], 0).is_err());
        }
    }
}

#[test]
fn lossy_operations_reject_transitive_stream_payloads_before_execution() {
    let mut model = Model::default();
    model.record(100, "Stream of Int because String", 33, &[("_storage", 0)]);
    model.record(101, "Envelope", 0, &[("owner", 100)]);
    for (code, args) in [
        (45, vec![101]),
        (46, vec![101, 0, 0]),
        (47, vec![101, 0, 0]),
        (50, vec![101]),
    ] {
        let result = validate_operation(&model, code, &args, 0).unwrap_err();
        assert!(
            result.0.contains("cannot discard affine contents"),
            "{code}: {result}"
        );
    }
}

fn audio_model() -> Model {
    let mut m = bytes_model();
    m.record(101, "Audio", 33, &[("_bytes", 100)]);
    m.variant(
        200,
        "AudioIssue",
        35,
        &[
            ("UnsupportedContainer", None),
            ("UnsupportedCodec", None),
            ("MalformedMedia", None),
            ("LimitExceeded", None),
            ("AmbiguousTracks", None),
        ],
    );
    m.variant(
        201,
        "Outcome of (Audio) because (AudioIssue)",
        2,
        &[("Perfect", Some(101)), ("Imperfect", Some(200))],
    );
    m
}
#[test]
fn audio_operations_reject_forged_schema_identity() {
    let m = audio_model();
    assert!(checked(&m, 96, &[100], 201).is_ok());
    assert!(checked(&m, 98, &[101], 100).is_ok());
    for role in [0, 1, 2, 16, 32, 34, 35, 255] {
        let mut bad = m.clone();
        bad.roles.insert(101, role);
        assert!(checked(&bad, 96, &[100], 201).is_err());
        assert!(checked(&bad, 98, &[101], 100).is_err());
    }
    for fields in [
        vec![],
        vec![("_bytes".into(), 4)],
        vec![("renamed".into(), 100)],
        vec![("_bytes".into(), 100), ("extra".into(), 0)],
    ] {
        let mut bad = m.clone();
        bad.fields.insert(101, fields);
        assert!(checked(&bad, 96, &[100], 201).is_err());
    }
    for args in [vec![], vec![4], vec![101], vec![100, 100]] {
        assert!(checked(&m, 96, &args, 201).is_err());
    }
}
#[test]
fn audio_issue_payloads_and_cases_are_exact() {
    let m = audio_model();
    for index in 0..5 {
        let mut bad = m.clone();
        bad.cases.get_mut(&200).unwrap()[index].1 = Some(4);
        assert!(checked(&bad, 96, &[100], 201).is_err());
        let mut bad = m.clone();
        bad.cases.get_mut(&200).unwrap()[index].0 = "Other".into();
        assert!(checked(&bad, 96, &[100], 201).is_err());
    }
}

#[test]
fn provider_operations_require_exact_capability_and_outcome_layouts() {
    for (code, name) in [
        (101, "SpeechProvider"),
        (102, "TextProvider"),
        (103, "MailProvider"),
    ] {
        let mut model = Model::default();
        model.record(100, "ProviderGrant", 33, &[("_storage", 0)]);
        model.record(101, name, 33, &[("_grant", 100)]);
        model.variant(
            200,
            "InitializationIssue",
            35,
            &[
                ("AdapterUnavailable", None),
                ("MissingCredential", None),
                ("IncompatibleVersion", None),
                ("InvalidConfiguration", None),
                ("Denied", None),
                ("UnsupportedFeature", None),
            ],
        );
        model.variant(
            201,
            &format!("Outcome of ({name}) because (InitializationIssue)"),
            2,
            &[("Perfect", Some(101)), ("Imperfect", Some(200))],
        );
        assert!(checked(&model, code, &[100], 201).is_ok());
        for args in [vec![], vec![0], vec![101], vec![100, 100]] {
            assert!(checked(&model, code, &args, 201).is_err());
        }
        for out in [0, 100, 101, 200] {
            assert!(checked(&model, code, &[100], out).is_err());
        }
        let mut forged = model.clone();
        forged.roles.insert(100, 0);
        assert!(checked(&forged, code, &[100], 201).is_err());
        let mut forged = model.clone();
        forged.fields.insert(101, vec![("_grant".into(), 0)]);
        assert!(checked(&forged, code, &[100], 201).is_err());
        let mut forged = model.clone();
        forged.cases.get_mut(&200).unwrap().swap(0, 1);
        assert!(checked(&forged, code, &[100], 201).is_err());
    }
}
