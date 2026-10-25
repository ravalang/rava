use rava_source::{SourceLimit, SourceStore};

const TOKEN: &str = "closed type Token has\n  rank of Int\n  and serial of Int\n  supports order using function token key\ndef token key(from token of Token) ret Int =\n  return token.rank\n";
fn run(body: &str) -> String {
    let text = format!("{TOKEN}{body}");
    let source = SourceStore::default()
        .add(
            "concept-execution.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let program =
        rava_compiler::compile(&source).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    assert!(program.concepts().is_some());
    rava_reference::execute(&program, Default::default())
        .unwrap()
        .output
}

#[test]
fn selected_key_controls_all_comparison_operators() {
    assert_eq!(
        run(
            "def main() ret Bool =\n  let a be Token {rank: 1, serial: 10}\n  let b be Token {rank: 1, serial: 20}\n  let c be Token {rank: 2, serial: 0}\n  return a is b and a is not c and a < c and a <= b and c > b and b >= a\n"
        ),
        "true\n"
    );
}

#[test]
fn selected_equality_composes_through_records_variants_and_lists() {
    assert_eq!(
        run(
            "type Box has\n  token of Token\ntype Choice is either\n  Some with Box\n  or Empty\ndef main() ret Bool =\n  let a be Choice.Some with Box {token: Token {rank: 1, serial: 10}}\n  let b be Choice.Some with Box {token: Token {rank: 1, serial: 20}}\n  return [a, a] is [b, b]\n"
        ),
        "true\n"
    );
}

#[test]
fn selected_sort_is_stable_and_preserves_original_values() {
    assert_eq!(
        run(
            "def main() ret List of Int =\n  let values be [Token {rank: 2, serial: 1}, Token {rank: 1, serial: 2}, Token {rank: 2, serial: 3}, Token {rank: 1, serial: 4}]\n  return from values as token\n    then sort by token ascending\n    then transform each to token.serial as serial\n"
        ),
        "[2, 4, 1, 3]\n"
    );
}

#[test]
fn selected_set_identity_keeps_first_representatives() {
    assert_eq!(
        run(
            "def main() ret List of Int =\n  let a be Token {rank: 2, serial: 1}\n  let b be Token {rank: 1, serial: 2}\n  let c be Token {rank: 2, serial: 3}\n  let unique be call unique values(in: [a, b, c])\n  return from call ordered values(in: unique) as token\n    then transform each to token.serial as serial\n"
        ),
        "[2, 1]\n"
    );
}
