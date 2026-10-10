//! Nat arithmetic on both engines (Design 117, decisions 1 and 2): `as integer`
//! converts a Nat to its Int, and `+` and `*` on two Nats give a Nat.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use strings::*;

/// 2^70, beyond every machine width.
const LARGE: &str = "1180591620717411303424";

/// `nat` reads an Int literal as a Nat, so no case depends on literal
/// coercion unless it says so; `round trip` goes through both conversions.
const DEFINITIONS: &str = "def nat(of value of Int) ret Nat =
  return when call as natural(value: value)
    is perfect with n then
      yield n
    is imperfect with _ then
      yield 0
def round trip(of value of Nat) ret Int =
  return when call as natural(value: call as integer(value: value))
    is perfect with n then
      yield call as integer(value: n)
    is imperfect with _ then
      yield -1
def next(of count of Nat) ret Nat =
  return count + 1
def square(of count of Nat) ret Nat =
  return count * count
def words(of left of Nat, and right of Nat) ret Nat =
  return left plus right times 2
";

fn nat(value: &str) -> String {
    format!("call nat(of: {value})")
}
fn int(nat: String) -> String {
    format!("call as integer(value: {nat})")
}

#[test]
fn as_integer_returns_the_value_of_every_nat_on_both_engines() {
    let fixture = Fixture::new();
    let mut cases = Vec::new();
    for value in ["0", "1", "2", LARGE] {
        cases.push((
            format!("as integer of {value}"),
            format!("{} == {value}", int(nat(value))),
        ));
        cases.push((
            format!("round trip of {value}"),
            format!("call round trip(of: {}) == {value}", nat(value)),
        ));
    }
    cases.push((
        "a literal argument is a Nat".into(),
        "call as integer(value: 7) == 7".into(),
    ));
    cases.push((
        "the Int subtracts".into(),
        format!("{} - 1 == -1", int(nat("0"))),
    ));
    checks(&fixture, DEFINITIONS, &cases);
}

#[test]
fn nat_sums_and_products_are_nats_on_both_engines() {
    let fixture = Fixture::new();
    let large = nat(LARGE);
    let cases = [
        (
            "zero plus zero",
            format!("{} == 0", int(format!("{} + {}", nat("0"), nat("0")))),
        ),
        (
            "a literal operand",
            format!("{} == 42", int(format!("call next(of: {})", nat("41")))),
        ),
        (
            "zero times anything",
            format!("{} == 0", int(format!("{} * {large}", nat("0")))),
        ),
        (
            "precedence and word forms",
            format!(
                "{} == 7",
                int(format!("call words(of: {}, and: {})", nat("1"), nat("3")))
            ),
        ),
        (
            "a square",
            format!("{} == 144", int(format!("call square(of: {})", nat("12")))),
        ),
        (
            "sums beyond machine widths",
            format!(
                "{} == 2361183241434822606848",
                int(format!("{large} + {large}"))
            ),
        ),
        (
            "products beyond machine widths",
            format!(
                "{} == 1393796574908163946345982392040522594123776",
                int(format!("call square(of: {large})"))
            ),
        ),
        ("sums order as Nats", format!("{large} + 1 > {large}")),
        ("sums equal Nats", format!("{} + 2 == 4", nat("2"))),
    ]
    .map(|(label, expression)| (label.to_owned(), expression));
    checks(&fixture, DEFINITIONS, &cases);
}
