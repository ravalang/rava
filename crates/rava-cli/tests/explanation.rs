use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-explain-semantic-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rava"))
        .args(args)
        .output()
        .unwrap()
}
fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}
fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
fn repo(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

#[test]
fn explain_preserves_existing_fields_and_maps_argument_labels_semantically() {
    let fixture = Fixture::new();
    let source = fixture.file(
        "calls.rava",
        "def add(first a of Int, second b of Int) ret Int =\n  return a + b\ndef main() ret Int =\n  let value be call add(second: 2, first: 1)\n  return value\n",
    );
    let data: serde_json::Value =
        serde_json::from_slice(&success(run(&["explain", path(&source), "--json"]))).unwrap();

    for field in [
        "types",
        "variants",
        "records",
        "functions",
        "narrative",
        "sources",
        "facts",
        "calls",
        "queries",
        "exits",
    ] {
        assert!(data.get(field).is_some(), "missing explain field {field}");
    }
    assert_eq!(data["schema_version"], 1);

    let call = data["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fact| fact["identity"] == "add")
        .unwrap();
    let arguments = call["details"]["arguments"].as_array().unwrap();
    assert_eq!(arguments[0]["label"], "second");
    assert_eq!(arguments[0]["parameter"], "second");
    assert_eq!(arguments[0]["type"], "Int");
    let argument_start = arguments[0]["source_start"].as_u64().unwrap() as usize;
    let argument_end = arguments[0]["source_end"].as_u64().unwrap() as usize;
    let text = fs::read_to_string(&source).unwrap();
    assert_eq!(&text[argument_start..argument_end], "second: 2");
    assert_eq!(arguments[1]["label"], "first");
    assert_eq!(arguments[1]["parameter"], "first");
    let definition = &call["definition"];
    assert_eq!(definition["source"], source.to_string_lossy().as_ref());
    let start = definition["source_start"].as_u64().unwrap() as usize;
    let end = definition["source_end"].as_u64().unwrap() as usize;
    assert!(text[start..end].starts_with("add("));
}

#[test]
fn explain_publishes_query_vocabulary_and_non_local_exit_facts() {
    let query_path = repo("examples/native/narrative-report.rava");
    let query: serde_json::Value =
        serde_json::from_slice(&success(run(&["explain", path(&query_path), "--json"]))).unwrap();
    let stages = query["queries"].as_array().unwrap();
    assert!(stages.iter().any(|stage| {
        stage["identity"] == "group"
            && stage["details"]["row_binding"] == "sale"
            && stage["details"]["input_type"] == "List of Sale"
            && stage["details"]["output_type"] == "List of (Group of (String, Sale))"
    }));

    let rule_path = repo("examples/native/narrative-validation.rava");
    let rule: serde_json::Value =
        serde_json::from_slice(&success(run(&["explain", path(&rule_path), "--json"]))).unwrap();
    assert!(rule["facts"].as_array().unwrap().iter().any(|fact| {
        fact["kind"] == "vocabulary"
            && fact["identity"] == "positive"
            && fact["type"] == "Int"
            && fact["details"]["fingerprint"].is_string()
    }));

    let exits_path = repo("examples/native/functional-iteration.rava");
    let exits: serde_json::Value =
        serde_json::from_slice(&success(run(&["explain", path(&exits_path), "--json"]))).unwrap();
    let facts = exits["exits"].as_array().unwrap();
    assert!(
        facts.iter().any(|fact| {
            fact["identity"] == "next" && fact["details"]["target_kind"] == "repeat"
        })
    );
    assert!(facts.iter().any(|fact| {
        fact["identity"] == "finish" && fact["details"]["target_kind"] == "repeat"
    }));
    assert!(facts.iter().any(|fact| {
        fact["identity"] == "return" && fact["details"]["target_kind"] == "function"
    }));
}

#[test]
fn package_explain_links_call_definition_to_original_module_source() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rava.toml"),
        "[project]\nname='semantic'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n",
    )
    .unwrap();
    let model = fixture.file(
        "model.rava",
        "domain Model\npublic def item(value n of Int) ret Int =\n  return n + 1\n",
    );
    let app = fixture.file(
        "app.rava",
        "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.item(value: 41)\n",
    );
    let manifest = fixture.0.join("rava.toml");
    success(run(&["lock", "--manifest", path(&manifest), "--json"]));
    let data: serde_json::Value = serde_json::from_slice(&success(run(&[
        "explain",
        "--manifest",
        path(&manifest),
        "--json",
    ])))
    .unwrap();

    let call = data["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fact| fact["identity"] == "Model.item")
        .unwrap();
    let app = fs::canonicalize(app).unwrap();
    let model = fs::canonicalize(model).unwrap();
    assert_eq!(call["source"], app.to_string_lossy().as_ref());
    assert_eq!(
        call["definition"]["source"],
        model.to_string_lossy().as_ref()
    );
    let sources = data["sources"].as_array().unwrap();
    assert!(
        sources
            .iter()
            .any(|source| source["source"] == app.to_string_lossy().as_ref())
    );
    assert!(
        sources
            .iter()
            .any(|source| source["source"] == model.to_string_lossy().as_ref())
    );
}

#[test]
fn malformed_explain_reports_diagnostics_without_semantic_payload() {
    let fixture = Fixture::new();
    let source = fixture.file("broken.rava", "def main( ret Int =\n  return 42\n");
    let output = run(&["explain", path(&source), "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let data: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(data["diagnostics"][0]["code"], "E_PARSE");
    assert!(data.get("facts").is_none());
    assert!(data.get("calls").is_none());
}
#[test]
fn human_explain_is_concise_source_grouped_and_rava_oriented() {
    let fixture = Fixture::new();
    let source = fixture.file(
        "human.rava",
        "type Sale has\n  amount of Int\ndef add(first a of Int, second b of Int) ret Int =\n  return a + b\ndef main() ret Int =\n  let sale be Sale {amount: 40}\n  return call add(second: sale.amount, first: 2)\n",
    );
    let output = String::from_utf8(success(run(&["explain", path(&source)]))).unwrap();

    assert!(output.starts_with("Rava semantic explanation\n"));
    assert!(output.contains(source.to_string_lossy().as_ref()));
    assert!(output.contains("function add"));
    assert!(output.contains("call add(second: Int, first: Int) -> Int"));
    assert!(output.contains("field Sale.amount : Int"));
    assert!(output.contains("defined at"));
    for internal in [
        "Record layouts:",
        "Variant layouts:",
        "RegisterInfo",
        "Instruction {",
        "BasicBlock",
        "_query_",
        "_collection_",
        "collection callback",
    ] {
        assert!(
            !output.contains(internal),
            "leaked compiler detail: {internal}"
        );
    }
}

#[test]
fn semantic_projection_and_effect_facts_are_typed_and_stable() {
    let fixture = Fixture::new();
    let source = fixture.file(
        "projection.rava",
        "type Sale has\n  amount of Int\ndef bump(value n of Int) ret Int requires [State] =\n  return n + 1\ndef main() ret Int requires [State] =\n  let sale be Sale {amount: 41}\n  return call bump(value: sale.amount)\n",
    );

    let first = success(run(&["explain", path(&source), "--json"]));
    let second = success(run(&["explain", path(&source), "--json"]));
    assert_eq!(first, second, "semantic explain JSON must be deterministic");
    let data: serde_json::Value = serde_json::from_slice(&first).unwrap();
    let text = fs::read_to_string(&source).unwrap();

    let projection = data["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fact| fact["kind"] == "projection" && fact["identity"] == "amount")
        .unwrap();
    assert_eq!(projection["type"], "Int");
    assert_eq!(projection["details"]["owner_type"], "Sale");
    let definition = &projection["definition"];
    let start = definition["source_start"].as_u64().unwrap() as usize;
    let end = definition["source_end"].as_u64().unwrap() as usize;
    assert_eq!(&text[start..end], "amount");

    let call = data["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fact| fact["identity"] == "bump")
        .unwrap();
    assert_eq!(call["effects"], serde_json::json!(["State"]));
    assert_eq!(call["type"], "Int");
}

#[test]
fn query_schedules_preserve_each_source_request_and_stage_span() {
    let fixture = Fixture::new();
    let text = "def ordered(in values of List of Int) ret List of Int =\n  return from values as item in parallel\n    then sort by item ascending\n    then take first 2\ndef main() ret List of Int =\n  return from call ordered(in: [3,1,2]) as value\n    then transform each to value + 1 as result\n";
    let source = fixture.file("schedules.rava", text);
    let data: serde_json::Value =
        serde_json::from_slice(&success(run(&["explain", path(&source), "--json"]))).unwrap();
    let stages = data["queries"].as_array().unwrap();
    assert_eq!(stages.len(), 3);
    for stage in stages {
        let parallel = stage["details"]["row_binding"] == "item";
        assert_eq!(stage["details"]["parallel_requested"], parallel);
        assert_eq!(stage["details"]["execution_schedule"], "sequential");
        assert_eq!(
            stage["details"]["schedule_reason"],
            if parallel {
                "termination-preserving-parallel-schedule-not-established"
            } else {
                "reference-stage-order"
            }
        );
        let start = stage["source_start"].as_u64().unwrap() as usize;
        let end = stage["source_end"].as_u64().unwrap() as usize;
        let expected = match stage["identity"].as_str().unwrap() {
            "stable ascending sort" => "item",
            "take first" => "2",
            "map" => "value + 1",
            other => panic!("unexpected stage {other}"),
        };
        assert_eq!(&text[start..end], expected);
    }
    let human = String::from_utf8(success(run(&["explain", path(&source)]))).unwrap();
    assert!(human.contains("parallel requested, using reference order to preserve termination"));
    assert!(human.contains("; sequential"));
    let sequential = fixture.file("sequential.rava", &text.replace(" in parallel", ""));
    let data: serde_json::Value =
        serde_json::from_slice(&success(run(&["explain", path(&sequential), "--json"]))).unwrap();
    assert!(
        data["queries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|stage| stage["details"]["parallel_requested"] == false)
    );
}
