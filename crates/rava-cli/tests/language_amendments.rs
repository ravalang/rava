//! Language 0.0.3 amendments, through the CLI on both engines: whole-number literals as exact
//! Numbers, Numbers shown as decimals, comparison phrases, condition blocks, `? because Case`,
//! and diagnostics that name an operator as written.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const PROGRAM: &str = "type Expense has
  amount of Number
  and receipt of Bool

type Approval is either
  Automatic
  or Manager
  or Director

type Inner is either
  Bad

type Problem is either
  Input with Inner
  or Other

rule usable floor for Int =
  it is greater than 0 and is not 13

rule plausible age for Int =
  it is at least 0 and is less than 130

def approval(for expense of Expense) ret Approval =
  return when
    not expense.receipt then
      yield Approval.Manager
    expense.amount < 500 then
      yield Approval.Automatic
    expense.amount <= 5000 then
      yield Approval.Manager
    otherwise
      yield Approval.Director

def sign(of value of Number) ret String =
  return when value
    is 0 then
      yield \"zero\"
    is -1 then
      yield \"minus one\"
    otherwise
      yield \"other\"

def inner(fail of Bool) ret Outcome of Int because Inner =
  return when fail
    is true then
      yield imperfect with Inner.Bad
    is false then
      yield perfect with 41

def outer(fail of Bool) ret Outcome of Int because Problem =
  let value be (call inner(fail: fail))? because Input
  return perfect with value + 1

type Report has
  floors of List of Bool
  and approvals of List of Approval
  and signs of List of String
  and total of Number
  and third of Outcome of Number because ArithmeticIssue
  and passed of List of (Outcome of Int because Problem)
  and checks of List of Bool

def main() ret Report =
  let expense be Expense { amount: 2400, receipt: true }
  return Report { floors: [12 satisfies usable floor, 13 satisfies usable floor, 0 satisfies usable floor, 129 satisfies plausible age, 130 satisfies plausible age], approvals: [call approval(for: Expense { amount: 120.50, receipt: true }), call approval(for: expense), call approval(for: Expense { amount: 80, receipt: false }), call approval(for: Expense { amount: 9000, receipt: true })], signs: [call sign(of: 0), call sign(of: -1), call sign(of: 0.5)], total: 0.1 + 0.2 + expense.amount * 2, third: 1 / 3.0, passed: [call outer(fail: false), call outer(fail: true)], checks: [0 < expense.amount, expense.amount * 2 == 4800, -5 < expense.amount] }
";

const EXPECTED: &str = "Report { floors: [true, false, false, true, false], approvals: [Approval.Automatic, Approval.Manager, Approval.Manager, Approval.Director], signs: [\"zero\", \"minus one\", \"other\"], total: 4800.3, third: perfect(1/3), passed: [perfect(42), imperfect(Problem.Input(Inner.Bad))], checks: [true, true, true] }\n";

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-amendments-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        // The library this test build bundles, not whatever lies beside the executable.
        rava_stdlib::write_payload(&path.join("standard")).unwrap();
        Self(path)
    }
    fn run(&self, command: &str, source: &str) -> Output {
        let file = self.0.join("program.rava");
        fs::write(&file, source).unwrap();
        let mut process = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                process.env_remove(key);
            }
        }
        process
            .arg(command)
            .arg(&file)
            .current_dir(&self.0)
            .env("RAVA_STANDARD_LIBRARY", self.0.join("standard"))
            .output()
            .unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn refused(source: &str) -> String {
    let output = Folder::new().run("check", source);
    assert!(!output.status.success(), "{source} was accepted");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn amended_forms_run_alike_on_both_engines() {
    let folder = Folder::new();
    for command in ["reference", "run"] {
        let output = folder.run(command, PROGRAM);
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            EXPECTED,
            "{command}"
        );
    }
}

#[test]
fn a_number_shows_its_decimal_or_its_exact_fraction() {
    let folder = Folder::new();
    for (expression, shown) in [
        ("0.1 + 0.2", "0.3\n"),
        ("2400.0", "2400\n"),
        ("-2.25", "-2.25\n"),
        ("0.000001", "0.000001\n"),
    ] {
        let source = format!("def main() ret Number =\n  return {expression}\n");
        let output = folder.run("reference", &source);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            shown,
            "{expression}"
        );
    }
}

#[test]
fn negated_order_phrases_and_count_words_offer_the_phrase_rava_uses() {
    for (phrase, offer) in [
        (
            "is not greater than",
            "Write `is at most` here instead of `is not greater than`.",
        ),
        (
            "is not less than",
            "Write `is at least` here instead of `is not less than`.",
        ),
        (
            "is not at least",
            "Write `is less than` here instead of `is not at least`.",
        ),
        (
            "is not at most",
            "Write `is greater than` here instead of `is not at most`.",
        ),
        (
            "is more than",
            "Write `is greater than` to compare two values.",
        ),
        (
            "is fewer than",
            "Write `is less than` to compare two values.",
        ),
    ] {
        let message = refused(&format!("def main() ret Bool =\n  return 4 {phrase} 3\n"));
        assert!(message.contains(offer), "{phrase}: {message}");
    }
}

#[test]
fn a_binding_named_greater_still_compares() {
    let output = Folder::new().run(
        "reference",
        "def main() ret Bool =\n  let greater be 3\n  return 3 is greater\n",
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "true\n");
}

#[test]
fn a_condition_list_needs_otherwise_and_a_top_level_underscore_is_explained() {
    let message = refused("def main() ret Int =\n  return when\n    1 < 2 then\n      yield 1\n");
    assert!(message.contains("This list of conditions needs an `otherwise` arm at the end."));
    let message = refused(
        "def main() ret Int =\n  return when 3\n    is _ where true then\n      yield 1\n    otherwise\n      yield 2\n",
    );
    assert!(
        message.contains("Write `is anything` here, or drop the subject and list the conditions.")
    );
}

#[test]
fn the_first_true_condition_wins() {
    let output = Folder::new().run(
        "reference",
        "def main() ret Int =\n  return when\n    1 < 2 then\n      yield 1\n    2 < 3 then\n      yield 2\n    otherwise\n      yield 3\n",
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1\n");
}

#[test]
fn a_reason_from_another_type_is_refused() {
    let message = refused(
        "type Inner is either\n  Bad\n\ntype Problem is either\n  Input with Int\n\ndef inner() ret Outcome of Int because Inner =\n  return imperfect with Inner.Bad\n\ndef outer() ret Outcome of Int because Problem =\n  let value be (call inner())? because Input\n  return perfect with value\n",
    );
    assert!(message.contains("Inner"), "{message}");
}

#[test]
fn an_operator_is_named_as_written() {
    for (expression, named) in [
        ("true == 1", "`==` cannot combine Bool with Int."),
        ("true is 1", "`is` cannot combine Bool with Int."),
        (
            "true is equal to 1",
            "`is equal to` cannot combine Bool with Int.",
        ),
    ] {
        let message = refused(&format!("def main() ret Bool =\n  return {expression}\n"));
        assert!(message.contains(named), "{expression}: {message}");
    }
    let message = refused("def main() ret Int =\n  return \"a\" plus 1\n");
    assert!(
        message.contains("`plus` cannot combine String with Int."),
        "{message}"
    );
    let message = refused("def main() ret Int =\n  return \"a\" + 1\n");
    assert!(
        message.contains("`+` cannot combine String with Int."),
        "{message}"
    );
}

#[test]
fn an_int_binding_still_needs_conversion() {
    let message = refused("def main() ret Number =\n  let count be 5\n  return count\n");
    assert!(message.contains("Number"), "{message}");
}

const SENTENCES: &str = "type Member has
  name of String
  and administrator of Bool
  and verified of Bool

type Team has
  members of List of Member

def team members(of team of Team) ret List of Member =
  return team.members

noun team names Team
members members of Team use team members

rule administrator for Member =
  it.administrator

rule unverified for Member =
  not it.verified

A fully administered team must have only administrator members
A trusted team must have no unverified members
An empty team must have no members
A well run team must have at least 2 administrator members
A mostly administered team must have at least 60% administrator members

def judged(team of Team) ret List of Bool =
  return [team satisfies fully administered team, team satisfies trusted team, team satisfies empty team, team satisfies well run team, team satisfies mostly administered team]

def main() ret List of (List of Bool) =
  let lina be Member { name: \"Lina\", administrator: true, verified: true }
  let ada be Member { name: \"Ada\", administrator: false, verified: true }
  let omar be Member { name: \"Omar\", administrator: true, verified: false }
  return [call judged(team: Team { members: [lina, omar] }), call judged(team: Team { members: [lina, ada, omar] }), call judged(team: Team { members: [] })]
";

#[test]
fn sentences_say_only_no_and_percentages_with_a_qualifying_rule() {
    let folder = Folder::new();
    for command in ["reference", "run"] {
        let output = folder.run(command, SENTENCES);
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "[[true, false, false, true, true], [false, false, false, true, true], [true, true, true, false, false]]\n",
            "{command}"
        );
    }
}

#[test]
fn sentence_forms_that_need_a_qualifier_say_so() {
    for (sentence, form) in [
        (
            "A crowded team must have only members",
            "`only` needs a rule before the members phrase",
        ),
        (
            "A crowded team must have at least 50% members",
            "`50%` needs a rule before the members phrase",
        ),
    ] {
        let source = SENTENCES.replace("An empty team must have no members", sentence);
        let message = refused(&source);
        assert!(message.contains(form), "{sentence}: {message}");
    }
}

#[test]
fn a_definition_header_continues_until_its_equals_sign() {
    let output = Folder::new().run(
        "reference",
        "def scaled total(\n    of amounts of List of Number,\n    by factor of Number\n)\n    ret Number\n    requires [] =\n  return call total(in: amounts) * factor\n\ndef main() ret Number =\n  return call scaled total(of: [1.5, 2.5], by: 2)\n",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "8\n");
    let message = refused("def main()\nret Int =\n  return 1\n");
    assert!(
        message.contains("The header above needs its `=` before this line"),
        "{message}"
    );
}

const EVIDENCE: &str = "type Expense has
  amount of Number
  and receipt of Bool

type Report has
  expenses of List of Expense

rule complete for Report =
  at least 90% of it.expenses as expense satisfy expense.receipt

rule usable floor for Int =
  it is greater than 0 and is not 13

type Seen has
  said of String
  and part of String
  and checked of Nat
  and held of Nat
  and needed of String
  and positions of List of Position

def seen(violation of RuleViolation of (Report)) ret Seen =
  return Seen { said: call plain text(from: violation.explanation), part: violation.evidence.part, checked: violation.evidence.checked, held: violation.evidence.held, needed: violation.evidence.needed, positions: violation.evidence.positions }

def floor(value of Int) ret String =
  return when value must satisfy usable floor
    is perfect with _ then
      yield \"usable\"
    is imperfect with violation then
      yield call plain text(from: violation.explanation)

def main() ret Pair of (Option of Seen) and String =
  let report be Report { expenses: [Expense { amount: 10, receipt: true }, Expense { amount: 20, receipt: true }, Expense { amount: 30, receipt: false }, Expense { amount: 40, receipt: false }, Expense { amount: 50, receipt: true }] }
  let checked be when report must satisfy complete
    is perfect with _ then
      yield absent
    is imperfect with violation then
      yield present with call seen(violation: violation)
  return (checked, call floor(value: 13))
";

#[test]
fn a_failed_rule_says_what_failed_and_gives_its_evidence() {
    let folder = Folder::new();
    for command in ["reference", "run"] {
        let output = folder.run(command, EVIDENCE);
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "(present(Seen { said: \"complete: at least 90% of `it.expenses` must satisfy `expense.receipt`; 3 of 5 do (60%). Positions 3 and 4 do not.\", part: \"at least 90% of it.expenses as expense satisfy expense.receipt\", checked: 5, held: 3, needed: \"at least 90%\", positions: [position(3), position(4)] }), \"usable floor: `it is not 13` is false.\")\n",
            "{command}"
        );
    }
}

#[test]
fn one_mistake_gets_one_message() {
    let message = refused(
        "type Report has\n  total of Number\n\nrule complete for Report =\n  it.total > 0\n\ndef payment(for checked of Validated of Report by complete) ret Number =\n  return checked.value.total\n\ndef money(amount of Number) ret String =\n  return \"paid\"\n\ndef line(report of Report) ret String =\n  return call concatenate(left: \"paid \", right: call money(amount: call payment(for: report)))\n\ndef main() ret String =\n  return call line(report: Report { total: 5 })\n",
    );
    assert!(
        message
            .contains("`for:` needs Validated of (Report) by complete. This argument is Report."),
        "{message}"
    );
    assert!(!message.contains("argument of `money`"), "{message}");
    assert!(!message.contains("concatenate"), "{message}");
}

#[test]
fn an_ignored_result_says_what_can_happen() {
    let passing = refused(
        "import Rava.Console as Terminal\n\ndef greet(using console of Console) ret Outcome of Unit because Terminal.PrintFailure requires [Console] =\n  perform call Terminal.print line(value: \"hello\", using: console)\n  return perfect with ()\n\ndef main(using console of Console) ret Bool requires [Console] =\n  return true\n",
    );
    assert!(
        passing.contains("`print line` can fail, so its result has to be used."),
        "{passing}"
    );
    assert!(
        passing.contains("Write `perform (call Terminal.print line(…))?` to pass the failure on"),
        "{passing}"
    );
    let deciding = refused(
        "import Rava.Console as Terminal\n\ndef main(using console of Console) ret Int requires [Console] =\n  perform call Terminal.print line(value: \"hello\", using: console)\n  return 0\n",
    );
    assert!(
        deciding.contains("Decide what happens with `when … is perfect with value then"),
        "{deciding}"
    );
}

/// F18: a syntax error in a module that imports others is the only message; the imported names
/// are still found.
#[test]
fn a_syntax_error_leaves_imported_names_found() {
    let message = refused(
        "import Rava.String as Strings\n\ndef main() ret String =\n  let joined be call Strings.join strings(in: [\"a\"], separator: \",\")\n  let twice be call concatenate(joined, joined)\n  return twice\n",
    );
    assert!(
        message.contains("This part needs `:` before `,`."),
        "{message}"
    );
    assert!(!message.contains("There is no function named"), "{message}");
    assert!(!message.contains("can reach its end"), "{message}");
}

const SENTENCE_REASONS: &str = "type Member has
  administrator of Bool
  and verified of Bool

type Team has
  members of List of Member

def team members(of team of Team) ret List of Member =
  return team.members

noun team names Team
members members of Team use team members

rule administrator for Member =
  it.administrator

rule unverified for Member =
  not it.verified

A fully administered team must have only administrator members
A trusted team must have no unverified members
A mostly administered team must have at least 70% administrator members
A well run team must have at least 3 administrator members

def main() ret List of String =
  let team be Team { members: [Member { administrator: true, verified: true }, Member { administrator: false, verified: true }, Member { administrator: true, verified: false }] }
  let fully be when team must satisfy fully administered team
    is perfect with _ then
      yield \"held\"
    is imperfect with violation then
      yield call plain text(from: violation.explanation)
  let trusted be when team must satisfy trusted team
    is perfect with _ then
      yield \"held\"
    is imperfect with violation then
      yield call plain text(from: violation.explanation)
  let mostly be when team must satisfy mostly administered team
    is perfect with _ then
      yield \"held\"
    is imperfect with violation then
      yield call plain text(from: violation.explanation)
  let counted be when team must satisfy well run team
    is perfect with _ then
      yield \"held\"
    is imperfect with violation then
      yield call plain text(from: violation.explanation)
  return [fully, trusted, mostly, counted]
";

/// A failed requirement sentence: `only`, `no` and a share say how many of how many and which
/// members decided; a count says what the sentence counted.
#[test]
fn a_failed_sentence_says_how_many_of_how_many() {
    let folder = Folder::new();
    for command in ["reference", "run"] {
        let output = folder.run(command, SENTENCE_REASONS);
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "[\"fully administered team: a fully administered team must have only administrator members; 2 of 3 do. Position 2 does not.\", \"trusted team: a trusted team must have no unverified members; 1 of 3 does. Position 3 does.\", \"mostly administered team: a mostly administered team must have at least 70% administrator members; 2 of 3 do. Position 2 does not.\", \"well run team: a well run team must have at least 3 administrator members; it has 2.\"]\n",
            "{command}"
        );
    }
}

/// The text view shows a rule and a sentence in the writer's words, with no
/// names the compiler made.
#[test]
fn explain_lists_a_rule_and_a_sentence_without_generated_names() {
    let output = Folder::new().run(
        "explain",
        "type Team has\n  ids of List of Int\n\ndef administrators(for team of Team) ret List of Int =\n  return team.ids\n\nnoun team names Team\nmembers administrators of Team use administrators\n\nrule positive for Int =\n  it > 0\n\nA valid team must have at least 2 positive administrators\n\ndef main() ret Bool =\n  return Team { ids: [1, 2] } satisfies valid team\n",
    );
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("subject it : Int"), "{text}");
    assert!(text.contains("subject it : Team"), "{text}");
    assert!(text.contains("rule valid team : Team"), "{text}");
    for generated in ["_member", "_rule_subject"] {
        assert!(!text.contains(generated), "{text}");
    }
}
