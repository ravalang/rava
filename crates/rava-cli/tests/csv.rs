//! Eager CSV values and ValueCodec composition on both engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
#[test]
fn csv_public_values_positions_and_codec_agree_between_engines() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-csv.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}
#[test]
fn csv_output_and_each_collection_keep_exact_boundaries() {
    let fixture = strings::Fixture::new();
    let source = "import Rava.Csv as Csv\ndef main() ret Bool =\n  return (call Csv.render csv(rows: [[\"\",\"\"]])) == (perfect with \"\\\"\\\",\\\"\\\"\\r\\n\")\n";
    for maximum in [6, 7] {
        let mut config = rava_reference::Config::default();
        config.budgets.string_bytes = maximum;
        for result in fixture.both(
            source,
            config,
            &[("RAVA_MAX_STRING_BYTES", &maximum.to_string())],
        ) {
            if maximum == 7 {
                assert_eq!(result.unwrap(), "true\n");
            } else {
                assert!(result.unwrap_err().contains("String bytes"));
            }
        }
    }
    let source = "import Rava.Csv as Csv\ndef main() ret Bool =\n  return (call Csv.parse csv(from: \",\\n,\")) == (perfect with [[\"\",\"\"],[\"\",\"\"]])\n";
    let mut config = rava_reference::Config::default();
    config.budgets.collection_entries = 2;
    for result in fixture.both(source, config, &[("RAVA_MAX_COLLECTION_ENTRIES", "2")]) {
        assert_eq!(result.unwrap(), "true\n");
    }
}
