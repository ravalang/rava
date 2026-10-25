use rava_source::{SourceLimit, SourceStore};
#[test]
fn branch_exit_and_generic_owner_matrix() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/resource-ownership.json")).unwrap();
    let mut failures = vec![];
    for case in cases.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let snapshot = SourceStore::default()
            .add(name, source.as_bytes(), SourceLimit::default())
            .unwrap();
        let result = rava_compiler::compile(&snapshot);
        if case["valid"].as_bool().unwrap() {
            if let Err(e) = result {
                failures.push(format!("{name}: expected valid, {e:?}"));
            }
        } else {
            match result {
                Ok(_) => failures.push(format!("{name}: invalid owner program accepted")),
                Err(e) => {
                    if !e.iter().any(|d| d.code == "E_RESOURCE") {
                        failures.push(format!("{name}: wrong diagnostic {e:?}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn aggregate_views_list_iteration_and_loop_owner_forwarding_are_valid() {
    let common = r#"def consume(stream of Stream of (Int, StreamIssue)) ret Unit requires [State, FileRead] =
  return when call close stream(stream: stream)
    is perfect with acknowledgement then
      yield acknowledgement
    is imperfect with reason then
      yield ()

def main() ret Int =
  return 0
"#;
    let cases = [
        r#"def all(items of List of (Stream of (Int, StreamIssue))) ret Unit requires [State, FileRead] =
  for each stream in items
    perform call consume(stream: stream)
  return ()
"#,
        r#"type Owners has
  left of Stream of (Int, StreamIssue)
  and right of Stream of (Int, StreamIssue)
type Wrapped has
  owners of Owners
def all(value of Wrapped) ret Unit requires [State, FileRead] =
  perform call consume(stream: value.owners.left)
  perform call consume(stream: value.owners.right)
  return ()
"#,
        r#"def forward(stream of Stream of (Int, StreamIssue)) ret Stream of (Int, StreamIssue) =
  return repeat with owner be stream
    finish with owner
"#,
    ];
    for body in cases {
        let text = format!("{common}\n{body}");
        let source = SourceStore::default()
            .add("owners.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(
            rava_compiler::compile(&source).is_ok(),
            "{text}\n{:?}",
            rava_compiler::compile(&source)
        );
    }
}

#[test]
fn generic_pull_wrappers_borrow_the_owner_until_close() {
    let helper = r#"def pull with any T, E(from stream of Stream of (T, E)) ret Outcome of (Option of T) because E requires [State, FileRead] =
  return call next item(from: stream)

def pull again with any T, E(from stream of Stream of (T, E)) ret Outcome of (Option of T) because E requires [State, FileRead] =
  return call pull(from: stream)

"#;
    let text = format!(
        "{helper}{}",
        include_str!("../../../examples/runtime/stream.rava").replace(
            "call next item(from: stream)",
            "call pull again(from: stream)"
        )
    );
    let source = SourceStore::default()
        .add(
            "borrow-wrapper.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    assert!(
        rava_compiler::compile(&source).is_ok(),
        "{:?}",
        rava_compiler::compile(&source)
    );
}

#[test]
fn collect_perfect_cannot_discard_successful_stream_owners() {
    let text = r#"def collect(items of List of (Outcome of (Stream of (Int, StreamIssue)) because String)) ret Outcome of (List of (Stream of (Int, StreamIssue))) because (BatchIssues of (String)) =
  return call collect perfect(in: items)
def main() ret Int =
  return 0
"#;
    let source = SourceStore::default()
        .add("lossy-owner.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    assert_eq!(errors[0].code, "E_RESOURCE", "{errors:?}");
    assert!(errors[0].labels[0].span.range().start > 0);
}

#[test]
fn collection_borrows_preserve_owners_and_lossy_operations_reject_them() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/resource-collections.json")).unwrap();
    for case in cases.as_array().unwrap() {
        let source = SourceStore::default()
            .add(
                case["name"].as_str().unwrap(),
                case["source"].as_str().unwrap().as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let result = rava_compiler::compile(&source);
        if case["valid"].as_bool().unwrap() {
            assert!(result.is_ok(), "{}: {result:?}", case["name"]);
        } else {
            let errors = result.unwrap_err();
            assert!(
                errors.iter().any(|d| d.code == "E_RESOURCE"),
                "{}: {errors:?}",
                case["name"]
            );
        }
    }
}
