//! TOML values and normalization through both execution engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
#[test]
fn toml_public_values_paths_and_codec_agree_between_engines() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-toml.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}
#[test]
fn toml_parser_stack_and_output_boundary_work_on_both_engines() {
    let fixture = strings::Fixture::new();
    let wire = format!("x={}0{}", "[".repeat(127), "]".repeat(127));
    let source = format!(
        "import Rava.Toml as T\ndef main() ret Bool =\n  return when call T.parse toml(from: \"{wire}\")\n    is perfect with doc then\n      yield when call T.render toml(value: doc)\n        is perfect with text then\n          yield true\n        is anything then\n          yield false\n    is anything then\n      yield false\n"
    );
    for result in fixture.both(&source, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "true\n");
    }
    let source = r#"import Rava.Toml as T
def main() ret Bool =
  let doc be T.TomlDocument {fields: a dictionary of String to T.TomlValue with {"x": T.TomlValue.BoolValue with true}}
  return when call T.render toml(value: doc)
    is perfect with text then
      yield true
    is anything then
      yield false
"#;
    for maximum in [10, 11] {
        let mut config = rava_reference::Config::default();
        config.budgets.string_bytes = maximum;
        for result in fixture.both(
            source,
            config,
            &[("RAVA_MAX_STRING_BYTES", &maximum.to_string())],
        ) {
            if maximum == 11 {
                assert_eq!(result.unwrap(), "true\n");
            } else {
                assert!(result.unwrap_err().contains("String bytes"));
            }
        }
    }
}
