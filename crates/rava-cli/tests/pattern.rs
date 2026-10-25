//! Bounded patterns exercised through both execution engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;

#[test]
fn literal_replacement_templates_preserve_named_captures_and_dollars() {
    let fixture = strings::Fixture::new();
    let source = r#"import Rava.Pattern as Patterns
def main() ret String =
  when call Patterns.compile pattern(from: "(?<given>[A-Za-z]+) (?<surname>[A-Za-z]+)")
    is imperfect with reason then
      return "invalid pattern"
    is perfect with pattern then
      when call Patterns.replacement(for: pattern, template: literal"${surname}, ${given} $$")
        is imperfect with reason then
          return "invalid template"
        is perfect with rewrite then
          return call Patterns.replace all matches(in: "Ada Lovelace", using: rewrite)
"#;
    for result in fixture.both(source, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "Lovelace, Ada $\n");
    }
}

#[test]
fn bounded_patterns_preserve_unicode_captures_progression_and_replacements() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-pattern.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}

#[test]
fn pattern_work_and_dense_match_storage_have_distinct_faults() {
    let fixture = strings::Fixture::new();
    for (pattern, count, values, work, resource) in [
        ("z", 4096, 1_000_000, 1024, "Pattern work"),
        ("", 4096, 100, 16_777_216, "live managed values"),
    ] {
        let source = format!(
            "import Rava.Pattern as Patterns\nimport Rava.String as Strings\ndef main() ret Bool =\n  when call Patterns.compile pattern(from: \"{pattern}\")\n    is imperfect with reason then\n      return false\n    is perfect with pattern then\n      let input be call Strings.repeat string(value: \"a\", times: {count})\n      let found be call Patterns.all matches(in: input, using: pattern)\n      return (call size(of: found)) == 0\n"
        );
        let mut config = rava_reference::Config::default();
        config.budgets.pattern_work = work;
        config.runtime.values = values;
        for result in fixture.both(
            &source,
            config,
            &[
                ("RAVA_MAX_PATTERN_WORK", &work.to_string()),
                ("RAVA_MAX_VALUES", &values.to_string()),
            ],
        ) {
            assert!(result.unwrap_err().contains(resource), "{resource}");
        }
    }
}

#[test]
fn rewritten_string_checks_the_exact_output_boundary() {
    let fixture = strings::Fixture::new();
    let source = "import Rava.Pattern as Patterns\ndef main() ret String =\n  when call Patterns.compile pattern(from: \"a\")\n    is imperfect with reason then\n      return \"bad\"\n    is perfect with pattern then\n      when call Patterns.replacement(for: pattern, template: \"xxxx\")\n        is imperfect with reason then\n          return \"bad\"\n        is perfect with rewrite then\n          return call Patterns.replace all matches(in: \"aa\", using: rewrite)\n";
    for limit in [7, 8] {
        let mut config = rava_reference::Config::default();
        config.budgets.string_bytes = limit;
        for result in fixture.both(
            source,
            config,
            &[("RAVA_MAX_STRING_BYTES", &limit.to_string())],
        ) {
            if limit == 8 {
                assert_eq!(result.unwrap(), "xxxxxxxx\n");
            } else {
                assert!(result.unwrap_err().contains("String bytes"));
            }
        }
    }
}

#[test]
fn absent_template_groups_still_consume_work_for_every_part() {
    let fixture = strings::Fixture::new();
    let source = "import Rava.Pattern as Patterns\nimport Rava.String as Strings\ndef main() ret String =\n  when call Patterns.compile pattern(from: \"(a)?b\")\n    is imperfect with reason then\n      return \"bad\"\n    is perfect with pattern then\n      let template be call Strings.repeat string(value: \"$${1}\", times: 256)\n      when call Patterns.replacement(for: pattern, template: template)\n        is imperfect with reason then\n          return \"bad\"\n        is perfect with rewrite then\n          let input be call Strings.repeat string(value: \"b\", times: 1024)\n          return call Patterns.replace all matches(in: input, using: rewrite)\n";
    let mut config = rava_reference::Config::default();
    config.budgets.pattern_work = 32768;
    for result in fixture.both(source, config, &[("RAVA_MAX_PATTERN_WORK", "32768")]) {
        assert!(result.unwrap_err().contains("Pattern work"));
    }
}

#[test]
fn pattern_search_work_scales_linearly_and_refuses_one_tick_below_the_boundary() {
    let fixture = strings::Fixture::new();
    let mut previous = None;
    for length in [128, 256, 512, 1024] {
        let source = format!(
            "import Rava.Pattern as Patterns\nimport Rava.String as Strings\ndef main() ret Bool =\n  when call Patterns.compile pattern(from: \"a+\")\n    is imperfect with reason then\n      return false\n    is perfect with pattern then\n      let input be call Strings.repeat string(value: \"a\", times: {length})\n      return (call size(of: call Patterns.all matches(in: input, using: pattern))) == 1\n"
        );
        let program = fixture.program(&source);
        let mut low = 1;
        let mut high = 16_777_216;
        while low < high {
            let mid = low + (high - low) / 2;
            let mut config = rava_reference::Config::default();
            config.budgets.pattern_work = mid;
            match rava_reference::execute(&program, config) {
                Ok(result) => {
                    assert_eq!(result.output, "true\n");
                    high = mid;
                }
                Err(error) => {
                    assert!(format!("{error:?}").contains("Pattern work"));
                    low = mid + 1;
                }
            }
        }
        if let Some(before) = previous {
            assert!(
                low <= 2 * before,
                "work growth at {length}: {before} -> {low}"
            );
            assert!(low > before);
        }
        previous = Some(low);
        for limit in [low - 1, low] {
            let mut config = rava_reference::Config::default();
            config.budgets.pattern_work = limit;
            for result in fixture.both(
                &source,
                config,
                &[("RAVA_MAX_PATTERN_WORK", &limit.to_string())],
            ) {
                if limit == low {
                    assert_eq!(result.unwrap(), "true\n");
                } else {
                    assert!(result.unwrap_err().contains("Pattern work"));
                }
            }
        }
        println!("pattern_work input_scalars={length} exact_maximum={low}");
    }
}
