use rava_reference::{Config, execute};
use rava_source::{SourceLimit, SourceStore};
fn run(body: &str, result: &str) -> String {
    let text = format!(
        "def main() ret {result} =\n{}\n",
        body.lines()
            .map(|s| format!("  {s}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let source = SourceStore::default()
        .add("resources.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let p = rava_compiler::compile(&source).unwrap_or_else(|e| panic!("{text}\n{e:?}"));
    execute(&p, Config::default())
        .unwrap_or_else(|e| panic!("{text}\n{e:?}"))
        .output
}
#[test]
fn rounding_ties_and_sign() {
    for (n, mode, want) in [
        ("2.5", "NearestTiesEven", "2"),
        ("3.5", "NearestTiesEven", "4"),
        ("-2.5", "NearestTiesEven", "-2"),
        ("-1.1", "Floor", "-2"),
        ("-1.1", "Ceiling", "-1"),
        ("-1.9", "TowardZero", "-1"),
    ] {
        assert_eq!(
            run(
                &format!(
                    "return call round number(value: {n}, places: 0, mode: RoundingMode.{mode})"
                ),
                "Number"
            ),
            format!("{want}\n")
        );
    }
}
#[test]
fn utf8_roundtrip() {
    assert_eq!(
        run(
            "return call decode utf8(from: call encode utf8(from: \"ação 🙂\"))",
            "Outcome of String because DecodeIssue"
        ),
        "perfect(\"ação 🙂\")\n"
    );
}
#[test]
fn exact_elapsed() {
    assert_eq!(
        run(
            "return call elapsed(from: call instant(nanoseconds: 10), to: call instant(nanoseconds: 2))",
            "Outcome of Duration because TimeIssue"
        ),
        "imperfect(TimeIssue.NegativeDuration)\n"
    );
}
#[test]
fn receipt_is_exact() {
    assert_eq!(
        run(
            "let r be call round with receipt(value: 12.345, places: 2, mode: RoundingMode.NearestTiesEven)\nreturn r's rounded",
            "Number"
        ),
        "617/50\n"
    );
}
#[test]
fn opacity_is_transitive() {
    for text in [
        "def main() ret Int =\n  let x be call instant(nanoseconds: 42)\n  return x's _storage\n",
        "def main(state of State) ret Bool =\n  let x be (state, 2)\n  return x == x\n",
    ] {
        let s = SourceStore::default()
            .add("opaque.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let e = rava_compiler::compile(&s).unwrap_err();
        assert_eq!(e[0].code, "E_TYPE");
        assert!(!e[0].labels.is_empty());
    }
}
#[test]
fn duration_units() {
    assert_eq!(
        run(
            "return call elapsed(from: call instant(nanoseconds: 0), to: call add duration(to: call instant(nanoseconds: 0), duration: 2 weeks))",
            "Outcome of Duration because TimeIssue"
        ),
        "perfect(Duration)\n"
    );
}
#[test]
fn partition_preserves_indices() {
    assert_eq!(
        run(
            "let xs as List of (Outcome of Int because String) be [perfect with 7, imperfect with \"bad\", perfect with 9]\nlet p be call partition outcomes(in: xs)\nreturn when p's imperfect\n  has first as head and rest as tail then\n    yield head's index == call index(value: 1)\n  is empty then\n    yield false",
            "Bool"
        ),
        "true\n"
    );
}

fn state_run(source: &str, heap_bytes: usize) -> rava_reference::Execution {
    let snapshot = SourceStore::default()
        .add("state.rava", source.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&snapshot).unwrap_or_else(|e| panic!("{source}\n{e:?}"));
    let mut host = rava_host::Host::memory();
    let grant = host
        .grant(rava_host::Request {
            file_policy: None,
            provider: None,
            name: "state".into(),
            kind: rava_host::Kind::State,
            root: None,
            maximum: 64,
            persistence: rava_host::Persistence::Written,
        })
        .unwrap();
    rava_reference::execute_with_host(
        &program,
        Config {
            heap_bytes,
            instructions: 100_000_000,
            ..Config::default()
        },
        host,
        vec![grant],
    )
    .unwrap()
}
#[test]
fn hundred_thousand_cell_mutations_keep_closure_and_alias_roots_bounded() {
    let source =
        include_str!("../../../examples/runtime/cells.rava").replace("domain RuntimeCells\n", "");
    let result = state_run(&source, 256 * 1024);
    assert_eq!(result.output, "100000\n");
    assert!(result.statistics.maximum_heap_bytes < 256 * 1024);
}
#[test]
fn hundred_thousand_unreachable_cell_closure_cycles_are_reclaimed() {
    let source = r#"def main(using state of State) ret Int requires [State] =
  let initial be function() ret Int requires [State] =
    return 7
  let saved be call new cell(value: initial, using: state)
  let alias be call read cell(from: saved)
  let last be repeat with count be 0
    when count == 100000
      is true then
        finish with call read cell(from: saved)
      is false then
        let inner be call new cell(value: initial, using: state)
        let cyclic be function() ret Int requires [State] =
          let retained be call read cell(from: inner)
          return count
        perform call write cell(to: inner, value: cyclic)
        perform call write cell(to: saved, value: cyclic)
        next with count + 1
  return call last() + call alias()
"#;
    let result = state_run(source, 256 * 1024);
    assert_eq!(result.output, "100006\n");
    assert!(result.statistics.maximum_heap_bytes < 256 * 1024);
}
#[test]
fn civil_fraction_equivalence_and_leap_seconds() {
    assert_eq!(
        run(
            "return call civil time(value: \"2024-02-29T01:02:03.1000\") == call civil time(value: \"2024-02-29T01:02:03.1\")",
            "Bool"
        ),
        "true\n"
    );
    for input in [
        "2024-02-29T01:02:60",
        "2024-02-29T01:02:60.1",
        "20240229T010260",
        "2024-02-29 01:02:03",
        "2024-02-30T01:02:03",
    ] {
        assert_eq!(
            run(
                &format!("return call civil time(value: \"{input}\")"),
                "Outcome of CivilTime because CalendarIssue"
            ),
            "imperfect(CalendarIssue.InvalidCivilTime)\n"
        );
    }
}

#[test]
fn exact_numeric_calendar_series_and_batch_behavior_fixtures() {
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/resources");
    let mut errors = vec![];
    for name in include_str!("fixtures/resources/manifest.txt").lines() {
        let source = std::fs::read_to_string(directory.join(name)).unwrap();
        let snapshot = SourceStore::default()
            .add(name, source.as_bytes(), SourceLimit::default())
            .unwrap();
        match rava_compiler::compile(&snapshot) {
            Err(e) => errors.push(format!("{name}: {e:?}")),
            Ok(program) => match execute(&program, Config::default()) {
                Ok(result) if result.output == "true\n" => {}
                other => errors.push(format!("{name}: {other:?}")),
            },
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
