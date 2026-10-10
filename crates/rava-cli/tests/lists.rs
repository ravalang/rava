//! List composition uses one program on both engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;

#[test]
fn large_immutable_lists_grow_reverse_and_shrink_on_both_engines() {
    let fixture = strings::Fixture::new();
    let source = r#"import Rava.List as Lists

def sum(items of List of Int) ret Int =
  return repeat with state be (items, 0)
    when state.left
      is empty then
        finish with state.right
      has first as head and rest as tail then
        next with (tail, state.right + head)

def check(length of Int) ret Bool =
  let items be call Lists.integers(starting: 0, until: length)
  let reversed be call Lists.reverse(in: items)
  let total be call sum(items: reversed)
  return total * 2 == length * (length - 1)

def main() ret List of Bool =
  return [call check(length: 64), call check(length: 128), call check(length: 256), call check(length: 512), call check(length: 1024), call check(length: 10000)]
"#;
    for result in fixture.both(source, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "[true, true, true, true, true, true]\n");
    }
}

#[test]
fn all_list_operations_compose_on_reference_and_native() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-list.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}

#[test]
fn list_composition_executes_and_closes_each_affine_owner_on_both_engines() {
    let fixture = strings::Fixture::new();
    let source = r#"import Rava.List as Lists

def step(state of List of (Pair of (Stream of (Int, StreamIssue)) and Int), item of Stream of (Int, StreamIssue)) ret List of (Pair of (Stream of (Int, StreamIssue)) and Int) =
  return call Lists.prepend(value: (item, 7), to: state)

def consume(items of List of (Stream of (Int, StreamIssue))) ret Int requires [State, FileRead] =
  return repeat with state be (items, 0)
    when state.left
      is empty then
        finish with state.right
      has first as head and rest as tail then
        let pulled be call next item(from: head)
        let closed be call close stream(stream: head)
        let value be when pulled
          is perfect with item then
            yield when item
              is present with number then
                yield number
              is absent then
                yield 0
          is imperfect with reason then
            yield -1
        let accepted be when closed
          is perfect with acknowledgement then
            yield value
          is imperfect with reason then
            yield -100
        next with (tail, state.right + accepted)

def main() ret Outcome of Bool because String requires [State, FileRead] =
  return when call open stream(using: SourceAdapter {items: [42]})
    is imperfect with reason then
      yield imperfect with "open failed"
    is perfect with stream then
      let first be call Lists.prepend(value: stream, to: [])
      let reversed be call Lists.reverse(in: first)
      let flattened be call Lists.flatten(in: [[], reversed, []])
      let pairs be call Lists.accumulate(over: flattened, initial: [], using: function step)
      let split be call Lists.separated pairs(in: pairs)
      let sum be call consume(items: split.left)
      yield perfect with (sum is 42 and split.right is [7])
"#;
    for result in fixture.both(source, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "perfect(true)\n");
    }
}
